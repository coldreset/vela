//! Just enough binder to talk to a HIDL service.
//!
//! The recovery has no `libbinder` for us to link against and no Binder client
//! runtime to initialise, so this speaks the ioctl protocol itself: open the
//! device node, hand the driver one write/read pair, and read the reply out of
//! the buffer it points at.
//!
//! Three things the driver will not forgive, learned the hard way:
//!
//! * A transaction that carries addresses must use `BC_TRANSACTION_SG`, and the
//!   64-byte transaction struct must be followed by a `u64` holding the total
//!   bytes those addresses point at.
//! * The reply payload lives in the driver's mapping, not in the read buffer:
//!   the read buffer only receives notifications. Pointing it into our own
//!   mapping makes the ioctl fail with `EFAULT`.
//! * `BR_*` codes carry direction bits, so compare only the low 16 bits.

use std::fs::File;
use std::io;
use std::os::unix::io::AsRawFd;

const BINDER_WRITE_READ: libc::c_int = 0xC030_6201u32 as i32;
const BC_TRANSACTION: u32 = 0x4040_6361; // _IOW('c', 0, struct binder_transaction_data)
const BC_TRANSACTION_SG: u32 = 0x4048_6311;
const BC_FREE_BUFFER: u32 = 0x4008_6303;
/// `_IOW('c', 5, __u32)`：给句柄加一份强引用。注意不是 1（那是 `BC_INCREFS`）。
const BC_ACQUIRE: u32 = 0x4004_6305;
/// 回复里可能出现的两种句柄对象类型。
const BINDER_TYPE_HANDLE: u32 = 0x7368_2a85;
const BINDER_TYPE_WEAK_HANDLE: u32 = 0x7377_2a85;

const BR_REPLY: u16 = 0x7203;
const BR_TRANSACTION: u16 = 0x7202;
const BR_TRANSACTION_COMPLETE: u16 = 0x7206;
const BR_NOOP: u16 = 0x720c;
const BR_OK: u16 = 0x7201;
const BR_SPAWN_LOOPER: u16 = 0x720d;
const BR_DEAD_REPLY: u16 = 0x7205;
const BR_FAILED_REPLY: u16 = 0x7211;
const BR_ERROR: u16 = 0x7200;

const TF_ACCEPT_FDS: u32 = 0x10;

const ADDRESS: u32 = u32::from_be_bytes([b'p', b't', b'*', 0x85]);
const ADDRESS_BYTES: usize = 40;
const FRAME_BYTES: usize = 16;
const WORD: usize = 8;

/// Where the driver's reply buffer and our addresses meet.
#[repr(C)]
#[derive(Default)]
struct WriteRead {
    write_size: u64,
    write_consumed: u64,
    write_buffer: u64,
    read_size: u64,
    read_consumed: u64,
    read_buffer: u64,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct TransactionData {
    target: u64,
    cookie: u64,
    code: u32,
    flags: u32,
    sender_pid: i32,
    sender_euid: u32,
    data_size: u64,
    offsets_size: u64,
    buffer: u64,
    offsets: u64,
}

fn as_bytes<T>(value: &T) -> &[u8] {
    unsafe {
        std::slice::from_raw_parts((value as *const T).cast::<u8>(), std::mem::size_of::<T>())
    }
}

/// Why a transaction did not produce a reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// The ioctl itself failed.
    Io(i32),
    /// The peer process is gone.
    Dead,
    /// The driver refused the transaction.
    Refused,
    /// The driver reported an error.
    Error,
    /// A notification we do not handle arrived instead of the reply.
    Unhandled(u16),
    /// No reply arrived before the driver stopped answering.
    Silent,
}

impl Failure {
    /// One line for the console.
    pub fn zh(self) -> String {
        match self {
            Failure::Io(code) => format!("系统调用失败（错误码 {code}）"),
            Failure::Dead => "对面进程没了".to_string(),
            Failure::Refused => "驱动拒绝了这件事".to_string(),
            Failure::Error => "驱动报错".to_string(),
            Failure::Unhandled(code) => format!("收到不认识的回报 {code:#06x}"),
            Failure::Silent => "没有等到回执".to_string(),
        }
    }
}

/// A parcel under construction.
///
/// HIDL lays a call out as plain words followed by a table of pointers to the
/// out-of-line parts; `address` writes both at once and keeps the pointed-at
/// bytes alive until the ioctl has copied them.
#[derive(Default)]
pub struct Message {
    data: Vec<u8>,
    offsets: Vec<u64>,
    held: Vec<Box<[u8]>>,
    pointed: u64,
}

impl Message {
    /// Start a call with the interface name, the first thing every HIDL call
    /// carries.
    pub fn call(interface: &str) -> Message {
        let mut message = Message::default();
        message.data.extend_from_slice(interface.as_bytes());
        message.data.push(0);
        while message.data.len() % 4 != 0 {
            message.data.push(0);
        }
        message
    }

    /// The interface token, as binder wants it: the character count, then the
    /// name as UTF-16.
    pub fn interface_token(&mut self, name: &str) {
        let units: Vec<u8> = name
            .encode_utf16()
            .flat_map(|unit| unit.to_le_bytes().to_vec())
            .collect();
        self.data
            .extend_from_slice(&((units.len() / 2) as u32).to_le_bytes());
        self.data.extend_from_slice(&units);
        while self.data.len() % 4 != 0 {
            self.data.push(0);
        }
    }

    /// A string argument, inline: byte count, bytes, pad.
    pub fn str8(&mut self, value: &str) {
        self.data
            .extend_from_slice(&(value.len() as u32).to_le_bytes());
        self.data.extend_from_slice(value.as_bytes());
        while self.data.len() % 4 != 0 {
            self.data.push(0);
        }
    }

    /// A HIDL `string`: a pointer to a NUL-terminated copy plus its length.
    pub fn text(&mut self, value: &str) {
        let mut raw = value.as_bytes().to_vec();
        raw.push(0);
        let at = self.keep(raw);
        self.framed(at, value.len(), value.len() + 1);
    }

    /// A HIDL `vec<T>` of words: the count, then the words.
    pub fn words(&mut self, values: &[u32]) {
        self.data
            .extend_from_slice(&(values.len() as u64).to_le_bytes());
        for value in values {
            self.data.extend_from_slice(&value.to_le_bytes());
        }
    }

    /// A HIDL `vec<T>` of structs, already laid out as words.
    pub fn vec_of(&mut self, words: &[u32]) {
        self.words(words);
    }

    /// A single word, for counts and flags.
    pub fn word(&mut self, value: u32) {
        self.data.extend_from_slice(&value.to_le_bytes());
    }

    /// 一个 HIDL `Blob`：先 `u64` 长度，再这么多字节，补齐到
    /// the next field starts on an eight-byte boundary.
    /// The bytes exactly as given, padded to a word. For HIDL parcels built
    /// by hand (see [`crate::keymaster`]).
    pub fn raw(&mut self, bytes: &[u8]) {
        self.data.extend_from_slice(bytes);
        while self.data.len() % 4 != 0 {
            self.data.push(0);
        }
    }

    pub fn blob(&mut self, bytes: &[u8]) {
        self.data
            .extend_from_slice(&(bytes.len() as u64).to_le_bytes());
        let mut raw = bytes.to_vec();
        while raw.len() % WORD != 0 {
            raw.push(0);
        }
        let at = self.keep(raw);
        self.address(at, bytes.len(), None);
    }

    fn keep(&mut self, bytes: Vec<u8>) -> u64 {
        let bytes = bytes.into_boxed_slice();
        let at = bytes.as_ptr() as u64;
        self.held.push(bytes);
        at
    }

    fn framed(&mut self, at: u64, count: usize, length: usize) {
        let mut frame = Vec::with_capacity(FRAME_BYTES);
        frame.extend_from_slice(&at.to_le_bytes());
        frame.extend_from_slice(&(count as u32).to_le_bytes());
        frame.extend_from_slice(&[0u8; 4]);
        let frame_at = self.keep(frame);
        let parent = self.address(frame_at, FRAME_BYTES, None);
        self.address(at, length, Some(parent));
    }

    fn address(&mut self, at: u64, length: usize, inside: Option<usize>) -> usize {
        let which = self.offsets.len();
        self.offsets.push(self.data.len() as u64);
        self.data.extend_from_slice(&ADDRESS.to_le_bytes());
        self.data
            .extend_from_slice(&inside.map_or(0u32, |_| 1u32).to_le_bytes());
        self.data.extend_from_slice(&at.to_le_bytes());
        self.data.extend_from_slice(&(length as u64).to_le_bytes());
        self.data
            .extend_from_slice(&(inside.unwrap_or(0) as u64).to_le_bytes());
        self.data.extend_from_slice(&0u64.to_le_bytes());
        self.pointed += length.next_multiple_of(WORD) as u64;
        which
    }

    /// How many bytes this parcel's pointers cover, for the SG header.
    pub fn pointed(&self) -> u64 {
        self.pointed
    }

    /// The words themselves, out-of-line parts excluded (they are in pointers).
    pub fn words_len(&self) -> usize {
        self.data.len()
    }
}

/// An open Binder device, with the mapping the driver writes replies into.
pub struct Binder {
    file: File,
    base: *mut u8,
    len: usize,
}

impl Drop for Binder {
    fn drop(&mut self) {
        if !self.base.is_null() {
            unsafe { libc::munmap(self.base.cast(), self.len) };
        }
    }
}

impl Binder {
    /// Open a device node such as `/dev/binder` or `/dev/hwbinder`.
    pub fn open(path: &str) -> io::Result<Binder> {
        let binder = Binder::open_blocking(path)?;
        // The reads below poll until a deadline; a blocking descriptor would
        // park the thread in `ioctl` instead, which is what made the first
        // service lookup look like a hang.
        let flags = unsafe { libc::fcntl(binder.raw_fd(), libc::F_GETFL) };
        if flags >= 0 {
            unsafe { libc::fcntl(binder.raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) };
        }
        Ok(binder)
    }

    fn raw_fd(&self) -> i32 {
        std::os::unix::io::AsRawFd::as_raw_fd(&self.file)
    }

    fn open_blocking(path: &str) -> io::Result<Binder> {
        let file = File::options().read(true).write(true).open(path)?;
        // The driver hands reply payloads back as pointers inside this mapping,
        // so there has to be one before any transaction can be answered.
        let len = 1 << 20;
        let base = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ,
                libc::MAP_PRIVATE,
                std::os::unix::io::AsRawFd::as_raw_fd(&file),
                0,
            )
        };
        if base == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        Ok(Binder {
            file,
            base: base.cast(),
            len,
        })
    }

    /// Send a transaction and copy the reply out of the driver's mapping.
    pub fn transact(&self, handle: u64, code: u32, message: &Message) -> Result<Reply, Failure> {
        self.transact_parcel(
            handle,
            code,
            &message.data,
            &message.offsets,
            message.pointed as usize,
        )
    }

    /// Send an already assembled parcel: the stream, the object offset table and
    /// the total size of the pointed-to buffers.
    pub fn transact_parcel(
        &self,
        handle: u64,
        code: u32,
        data: &[u8],
        offsets: &[u64],
        buffers: usize,
    ) -> Result<Reply, Failure> {
        let fd = self.file.as_raw_fd();
        if tracing() {
            let head: Vec<u64> = offsets.iter().take(8).copied().collect();
            eprintln!(
                "transact fd {fd} 映射 {:p}+{} handle {handle} code {code} data {} offsets {head:?} buffers {buffers}",
                self.base,
                self.len,
                data.len()
            );
        }
        let td = TransactionData {
            target: handle,
            cookie: 0,
            code,
            flags: TF_ACCEPT_FDS,
            sender_pid: 0,
            sender_euid: 0,
            data_size: data.len() as u64,
            offsets_size: (offsets.len() * 8) as u64,
            buffer: data.as_ptr() as u64,
            offsets: offsets.as_ptr() as u64,
        };

        let mut write = Vec::with_capacity(4 + 64 + 8);
        // `struct binder_transaction_data_sg` 就是「事务体 + buffers_size」，长在消息后面。
        write.extend_from_slice(&BC_TRANSACTION_SG.to_le_bytes());
        write.extend_from_slice(as_bytes(&td));
        write.extend_from_slice(&(buffers as u64).to_le_bytes());

        let mut read = vec![0u8; 4096];
        let mut rw = WriteRead {
            write_size: write.len() as u64,
            write_buffer: write.as_mut_ptr() as u64,
            read_size: read.len() as u64,
            read_buffer: read.as_mut_ptr() as u64,
            ..Default::default()
        };
        let rc = unsafe { libc::ioctl(fd, BINDER_WRITE_READ as _, &mut rw as *mut WriteRead) };
        let mut said = if rc < 0 {
            let errno = io::Error::last_os_error().raw_os_error().unwrap_or(0);
            if errno != libc::EAGAIN && errno != libc::EWOULDBLOCK {
                return Err(Failure::Io(errno));
            }
            // `EAGAIN` 只是说"回复还没到"：事务已经交给内核了，接着往下读。
            Vec::new()
        } else {
            read[..rw.read_consumed as usize].to_vec()
        };
        if tracing() {
            let codes: Vec<String> = said
                .chunks(4)
                .take(8)
                .map(|w| {
                    format!(
                        "{:08x}",
                        u32::from_le_bytes([
                            w[0],
                            w.get(1).copied().unwrap_or(0),
                            w.get(2).copied().unwrap_or(0),
                            w.get(3).copied().unwrap_or(0)
                        ])
                    )
                })
                .collect();
            eprintln!("binder: {} 字节，头几个字 {:?}", said.len(), codes);
        }
        for _ in 0..600 {
            if let Some(reply) = scan(fd, &said, self.base, self.len) {
                return Ok(reply);
            }
            let mut fresh = vec![0u8; 4096];
            let mut only = WriteRead {
                write_size: 0,
                read_size: fresh.len() as u64,
                read_buffer: fresh.as_mut_ptr() as u64,
                ..Default::default()
            };
            let rc =
                unsafe { libc::ioctl(fd, BINDER_WRITE_READ as _, &mut only as *mut WriteRead) };
            if rc < 0 {
                let errno = io::Error::last_os_error().raw_os_error().unwrap_or(0);
                if errno == libc::EAGAIN || errno == libc::EWOULDBLOCK {
                    std::thread::sleep(std::time::Duration::from_millis(2));
                    continue;
                }
                return Err(Failure::Io(errno));
            }
            said = fresh[..only.read_consumed as usize].to_vec();
            if said.is_empty() {
                // An empty read is "nothing yet", not "the service stayed quiet":
                // in recovery the reply rides on the first read, but on a booted
                // system the driver hands it over on a later one.
                std::thread::sleep(std::time::Duration::from_millis(2));
                continue;
            }
        }
        Err(Failure::Silent)
    }
}

/// Set by [`set_trace`]: the driver's own command words, echoed to stderr, are
/// the only way to tell "the service said no" apart from "the transaction never
/// reached it".
static TRACE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Turn the driver trace on or off for the rest of the process.
///
/// A switch on the command line, not an environment variable: a shipped
/// recovery binary should behave the same whatever the shell exports.
pub fn set_trace(on: bool) {
    TRACE.store(on, std::sync::atomic::Ordering::Relaxed);
}

fn tracing() -> bool {
    TRACE.load(std::sync::atomic::Ordering::Relaxed)
}

/// 给回复里带的每个句柄加一份强引用。
///
/// 内核把回复缓冲区里的 `BINDER_TYPE_HANDLE` 对象算作该缓冲区持有；`BC_FREE_BUFFER`
/// 不是逐个减引用。客户端要在放缓冲区之前自己 `BC_ACQUIRE`，句柄才能活得比缓冲区久。
fn acquire_handles(
    fd: i32,
    data: &[u8],
    offsets: u64,
    offsets_size: u64,
    map_base: *mut u8,
    map_len: usize,
) {
    let count = (offsets_size / 8) as usize;
    if count == 0 || map_base.is_null() {
        return;
    }
    let start = map_base as usize;
    let at = offsets as usize;
    if at < start || at + count * 8 > start + map_len {
        return;
    }
    let list = unsafe { std::slice::from_raw_parts(offsets as *const u64, count) };
    for &slot in list {
        let slot = slot as usize;
        if slot + 24 > data.len() {
            continue;
        }
        let kind = u32::from_le_bytes(data[slot..slot + 4].try_into().unwrap());
        if kind != BINDER_TYPE_HANDLE && kind != BINDER_TYPE_WEAK_HANDLE {
            continue;
        }
        let handle = u32::from_le_bytes(data[slot + 8..slot + 12].try_into().unwrap());
        let mut cmd = BC_ACQUIRE.to_le_bytes().to_vec();
        cmd.extend_from_slice(&handle.to_le_bytes());
        let mut rw = WriteRead {
            write_size: cmd.len() as u64,
            write_buffer: cmd.as_mut_ptr() as u64,
            ..Default::default()
        };
        let rc = unsafe { libc::ioctl(fd, BINDER_WRITE_READ as _, &mut rw as *mut WriteRead) };
        if tracing() {
            eprintln!("binder: BC_ACQUIRE {handle} 鈫?{rc}");
        }
        let mut cmd = BC_ACQUIRE.to_le_bytes().to_vec();
        cmd.extend_from_slice(&handle.to_le_bytes());
        let mut rw = WriteRead {
            write_size: cmd.len() as u64,
            write_buffer: cmd.as_mut_ptr() as u64,
            ..Default::default()
        };
        let rc = unsafe { libc::ioctl(fd, BINDER_WRITE_READ as _, &mut rw as *mut WriteRead) };
        if tracing() {
            let errno = io::Error::last_os_error();
            eprintln!("binder: BC_ACQUIRE {handle} → {rc}（{errno}）");
        }
    }
}

/// Walk one batch of notifications; return the reply payload if there is one.
fn scan(fd: i32, mut said: &[u8], map_base: *mut u8, map_len: usize) -> Option<Reply> {
    while said.len() >= 4 {
        let cmd = u32::from_le_bytes(said[..4].try_into().unwrap());
        let base = (cmd & 0xffff) as u16;
        if tracing() {
            eprintln!("binder: 命令 {cmd:#010x}（base {base:#06x}）");
        }
        said = &said[4..];
        match base {
            BR_NOOP | BR_OK | BR_TRANSACTION_COMPLETE | BR_SPAWN_LOOPER => {}
            BR_DEAD_REPLY | BR_FAILED_REPLY | BR_ERROR => return None,
            BR_TRANSACTION => {
                // Somebody else's call; we are not a server, so step over it.
                if said.len() < 64 {
                    return None;
                }
                said = &said[64..];
            }
            BR_REPLY => {
                if said.len() < 64 {
                    return None;
                }
                let td: TransactionData = unsafe { std::ptr::read_unaligned(said.as_ptr().cast()) };
                if tracing() {
                    let list: Vec<u64> = if td.offsets_size > 0
                        && (td.offsets as usize) >= map_base as usize
                        && (td.offsets as usize + td.offsets_size as usize)
                            <= map_base as usize + map_len
                    {
                        unsafe {
                            std::slice::from_raw_parts(
                                td.offsets as *const u64,
                                (td.offsets_size / 8) as usize,
                            )
                        }
                        .to_vec()
                    } else {
                        Vec::new()
                    };
                    eprintln!(
                        "binder: 回执 data {} offsets {}（{} 个对象，位置 {:?}）buffer {:#x}",
                        td.data_size,
                        td.offsets_size,
                        td.offsets_size / 8,
                        list,
                        td.buffer
                    );
                }
                let start = map_base as usize;
                let at = td.buffer as usize;
                // The payload lives inside our own mapping; anything outside it
                // is a reply we cannot read, not one worth crashing on.
                if map_base.is_null() || at < start || at + td.data_size as usize > start + map_len
                {
                    if tracing() {
                        eprintln!(
                            "binder: 回执指针 {:#x} 不在映射 {:#x}+{map_len} 内",
                            td.buffer, start
                        );
                    }
                    return None;
                }
                let out = unsafe {
                    std::slice::from_raw_parts(td.buffer as *const u8, td.data_size as usize)
                }
                .to_vec();
                let children =
                    collect_children(&out, td.offsets, td.offsets_size, map_base, map_len);

                // 回复里的句柄归**回复缓冲区**所有：内核在 `BC_FREE_BUFFER` 时会把这块
                // 缓冲区里的 HANDLE 对象逐个减引用。先自己 `BC_ACQUIRE` 拿一份强引用，
                // 再放缓冲区，否则引用计数归零，这个句柄立刻变成"无效句柄"。
                acquire_handles(fd, &out, td.offsets, td.offsets_size, map_base, map_len);

                let mut free = BC_FREE_BUFFER.to_le_bytes().to_vec();
                free.extend_from_slice(&td.buffer.to_le_bytes());
                let mut fw = WriteRead {
                    write_size: free.len() as u64,
                    write_buffer: free.as_mut_ptr() as u64,
                    ..Default::default()
                };
                // 顺序不能反：先加引用，再放缓冲区。
                unsafe { libc::ioctl(fd, BINDER_WRITE_READ as _, &mut fw as *mut WriteRead) };
                return Some(Reply {
                    data: out,
                    children,
                });
            }
            _ => return None,
        }
    }
    None
}

/// One reply: the parcel stream plus copies of every pointed-to buffer.
///
/// The child buffers die with the reply buffer (`BC_FREE_BUFFER`), so they are
/// copied out before the free and looked up by the addresses the driver wrote
/// into the parent objects. Reading a `hidl_vec` out of a reply is then just
/// "follow the pointer, look it up here".
#[derive(Debug, Default, Clone)]
pub struct Reply {
    pub data: Vec<u8>,
    pub children: Vec<(u64, Vec<u8>)>,
}

impl Reply {
    /// The bytes the reply's pointer `addr` designates, if the driver sent them.
    pub fn at(&self, addr: u64) -> Option<&[u8]> {
        self.children
            .iter()
            .find(|(start, _)| *start == addr)
            .map(|(_, bytes)| bytes.as_slice())
    }

    /// Little-endian `u32` at `offset` of the main stream.
    pub fn word(&self, offset: usize) -> u32 {
        self.data
            .get(offset..offset + 4)
            .and_then(|bytes| bytes.try_into().ok())
            .map(u32::from_le_bytes)
            .unwrap_or(0)
    }

    /// Little-endian `u64` at `offset` of the main stream.
    pub fn long(&self, offset: usize) -> u64 {
        self.data
            .get(offset..offset + 8)
            .and_then(|bytes| bytes.try_into().ok())
            .map(u64::from_le_bytes)
            .unwrap_or(0)
    }
}

/// Copy every pointed-to buffer out of a reply before the buffer is freed.
fn collect_children(
    data: &[u8],
    offsets: u64,
    offsets_size: u64,
    map_base: *mut u8,
    map_len: usize,
) -> Vec<(u64, Vec<u8>)> {
    let mut children = Vec::new();
    let count = (offsets_size / 8) as usize;
    let start = map_base as usize;
    let at = offsets as usize;
    if count == 0 || map_base.is_null() || at < start || at + count * 8 > start + map_len {
        return children;
    }
    let list = unsafe { std::slice::from_raw_parts(offsets as *const u64, count) };
    for &slot in list {
        let slot = slot as usize;
        if slot + 40 > data.len() {
            continue;
        }
        let kind = u32::from_le_bytes(data[slot..slot + 4].try_into().unwrap());
        if kind != ADDRESS {
            continue;
        }
        let buffer = u64::from_le_bytes(data[slot + 8..slot + 16].try_into().unwrap());
        let length = u64::from_le_bytes(data[slot + 16..slot + 24].try_into().unwrap()) as usize;
        let inner = buffer as usize;
        if length == 0 || inner < start || inner + length > start + map_len {
            continue;
        }
        let bytes = unsafe { std::slice::from_raw_parts(buffer as *const u8, length) }.to_vec();
        children.push((buffer, bytes));
    }
    children
}

/// The status word every HIDL reply starts with.
pub fn status(reply: &[u8]) -> i32 {
    if reply.len() < 4 {
        return i32::MIN;
    }
    i32::from_le_bytes(reply[..4].try_into().unwrap())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_starts_with_the_interface_name() {
        let message = Message::call("android.hidl.base@1.0::IBase");
        assert!(message.words_len() >= 32);
        assert_eq!(message.pointed(), 0);
    }

    #[test]
    fn a_string_contributes_a_pointer_and_keeps_the_bytes_alive() {
        let mut message = Message::call("iface");
        message.text("mars");
        // One out-of-line pointer for the frame, one for the bytes.
        assert_eq!(message.pointed(), (FRAME_BYTES as u64) + 8);
    }

    #[test]
    fn a_blob_is_length_prefixed_and_padded() {
        let mut message = Message::call("iface");
        message.blob(&[1, 2, 3]);
        // The length word is inline; the bytes are pointed at, padded to 8.
        assert_eq!(message.pointed(), 8);
        assert!(message.words_len() >= 8);
    }

    #[test]
    fn status_reads_the_first_word() {
        assert_eq!(status(&[0, 0, 0, 0]), 0);
        assert_eq!(status(&[0xff, 0xff, 0xff, 0xff]), -1);
        assert_eq!(status(&[]), i32::MIN);
    }
}
