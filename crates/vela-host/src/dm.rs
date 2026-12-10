//! Ask the kernel which device-mapper targets it has — in particular whether
//! `default-key` can take a wrapped key, because that decides how `/data` gets
//! mounted on a phone whose key never leaves the TEE.
//!
//! Two ioctls are enough: `DM_VERSION` to agree on the struct version, and
//! `DM_LIST_VERSIONS` to walk the target list the same kernel hands to
//! `dmsetup targets`.

use std::fs::File;
use std::io;
use std::os::unix::io::AsRawFd;

const DM_IOCTL: u8 = 0xfd;
const DM_VERSION_CMD: u8 = 0x00;
const DM_LIST_VERSIONS_CMD: u8 = 13;

/// `struct dm_ioctl` is 312 bytes on 64-bit Linux and the kernel checks it.
pub const IOCTL_BYTES: usize = 312;

const VERSION_OFF: usize = 0;
const NAME_OFF: usize = 48;
const DATA_SIZE_OFF: usize = 12;
const DATA_START_OFF: usize = 16;
const TARGET_COUNT_OFF: usize = 20;
const FLAGS_OFF: usize = 32;
const DATA_OFF: usize = 312;

fn iowr(cmd: u8) -> libc::c_int {
    let (ty, nr, sz) = (DM_IOCTL as u32, cmd as u32, IOCTL_BYTES as u32);
    (3u32 << 30 | (sz << 16) | (ty << 8) | nr) as i32
}

/// The `dm_target_spec` the kernel reads out of the table-load body, 40 bytes.
const SPEC_BYTES: usize = 40;

fn put_u64(buffer: &mut [u8], at: usize, value: u64) {
    buffer[at..at + 8].copy_from_slice(&value.to_le_bytes());
}

fn put_u32(buffer: &mut [u8], at: usize, value: u32) {
    buffer[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

/// Fill the ioctl header every call shares.
fn header(
    name: &str,
    data_start: u32,
    data_size: u32,
    target_count: u32,
) -> Result<Vec<u8>, Failure> {
    if name.is_empty() || name.len() >= 127 {
        return Err(Failure::Io(libc::EINVAL));
    }
    let mut buffer = vec![0u8; data_size as usize];
    put_u32(&mut buffer, VERSION_OFF, 4);
    put_u32(&mut buffer, DATA_SIZE_OFF, data_size);
    put_u32(&mut buffer, DATA_START_OFF, data_start);
    put_u32(&mut buffer, TARGET_COUNT_OFF, target_count);
    buffer[NAME_OFF..NAME_OFF + name.len()].copy_from_slice(name.as_bytes());
    Ok(buffer)
}

fn call(buffer: &mut [u8], cmd: u8) -> Result<(), Failure> {
    let file = open_control()?;
    let fd = file.as_raw_fd();
    let ptr = buffer.as_mut_ptr();
    let rc = unsafe { libc::ioctl(fd, iowr(cmd) as _, ptr) };
    if rc < 0 {
        return Err(Failure::Io(
            io::Error::last_os_error().raw_os_error().unwrap_or(0),
        ));
    }
    Ok(())
}

/// Create an empty device-mapper device by name.
pub fn create(name: &str) -> Result<(), Failure> {
    let mut buffer = header(name, 0, IOCTL_BYTES as u32, 0)?;
    call(&mut buffer, 3)
}

/// Resolve a device-mapper device, which makes its table live.
pub fn resume(name: &str) -> Result<(), Failure> {
    let mut buffer = header(name, 0, IOCTL_BYTES as u32, 0)?;
    call(&mut buffer, 6)
}

/// Drop a device-mapper device and its table.
pub fn remove(name: &str) -> Result<(), Failure> {
    let mut buffer = header(name, 0, IOCTL_BYTES as u32, 0)?;
    call(&mut buffer, 4)
}

/// Load one `default-key` target over `device`, for `sectors` sectors.
///
/// The parameter string is the one `dm-default-key` documents: cipher, key,
/// key offset, device, device offset, then how many extra flags follow. A
/// wrapped key is one the storage hardware unwraps, which is why nothing in
/// userspace ever sees the plaintext.
pub fn load_default_key(
    name: &str,
    sectors: u64,
    device: &str,
    cipher: &str,
    key: &str,
    wrapped: bool,
) -> Result<(), Failure> {
    let mut extras = vec!["allow_discards"];
    if wrapped {
        extras.push("wrappedkey_v0");
    }
    load(name, sectors, device, cipher, key, &extras)
}

/// Load the `default-key` target the way Android's metadata encryption does:
/// over a hardware-wrapped key, so the storage hardware unwraps it in the
/// keyslot and the plaintext key never exists in userspace.
///
/// The key string is the 64-byte material keymaster hands back from
/// `exportKey` (32 bytes of key plus 32 bytes of IV), hex encoded.
///
/// `set_dun` is deliberately absent: this kernel's target rejects the keyword
/// with `EINVAL`, and the DUN is mixed in the way the target defaults to.
pub fn load_wrapped_default_key(
    name: &str,
    sectors: u64,
    device: &str,
    key: &str,
) -> Result<(), Failure> {
    // 三个 feature 缺一不可：`sector_size:` 不给内核会按 512 字节数据单元算
    // 调拨号（DUN），第一块就解成乱码；只给 `sector_size:` 又会被判成
    // "iv_large_sectors must be specified"。`set_dun` 这个关键字本机内核
    // 没有，带上就是 EINVAL。
    let sector = format!("sector_size:{}", logical_block_size(device));
    load(
        name,
        sectors,
        device,
        "aes-xts-plain64",
        key,
        &["wrappedkey_v0", sector.as_str(), "iv_large_sectors"],
    )
}

/// The logical block size the target should treat as one data unit.
///
/// Inline crypto works on the storage's own unit — 4096 bytes on modern UFS —
/// and the kernel silently falls back to 512 when the table does not say
/// otherwise, which decodes the first block of `/data` into noise.
fn logical_block_size(device: &str) -> u64 {
    let base = std::fs::canonicalize(device)
        .ok()
        .and_then(|real| {
            real.file_name()
                .map(|name| name.to_string_lossy().to_string())
        })
        .unwrap_or_default();
    if base.is_empty() {
        return 4096;
    }
    std::fs::read_to_string(format!("/sys/class/block/{base}/queue/logical_block_size"))
        .ok()
        .and_then(|text| text.trim().parse().ok())
        .filter(|size: &u64| *size >= 512 && size.is_power_of_two())
        .unwrap_or(4096)
}

/// Load a `default-key` target with an explicit flag list, for the cases the
/// two wrappers above do not cover.
pub fn load_with_flags(
    name: &str,
    sectors: u64,
    device: &str,
    cipher: &str,
    key: &str,
    extras: &[&str],
) -> Result<(), Failure> {
    load(name, sectors, device, cipher, key, extras)
}

fn load(
    name: &str,
    sectors: u64,
    device: &str,
    cipher: &str,
    key: &str,
    extras: &[&str],
) -> Result<(), Failure> {
    let params = format!(
        "{cipher} {key} 0 {device} 0 {} {}",
        extras.len(),
        extras.join(" ")
    );

    let body_len = (SPEC_BYTES + params.len() + 1).next_multiple_of(8);
    let data_size = IOCTL_BYTES as u32 + body_len as u32;
    let mut buffer = header(name, IOCTL_BYTES as u32, data_size, 1)?;

    let at = IOCTL_BYTES;
    put_u64(&mut buffer, at, 0);
    put_u64(&mut buffer, at + 8, sectors);
    put_u32(&mut buffer, at + 16, 0);
    put_u32(&mut buffer, at + 20, body_len as u32);
    buffer[at + 24..at + 24 + "default-key".len()].copy_from_slice(b"default-key");
    buffer[at + SPEC_BYTES..at + SPEC_BYTES + params.len()].copy_from_slice(params.as_bytes());

    call(&mut buffer, 9)
}

/// Size of a block device in bytes, via the one ioctl that works whether or
/// not the device has a filesystem.
pub fn device_bytes(path: &str) -> io::Result<u64> {
    const BLKGETSIZE64: libc::c_int = 0x8008_1272u32 as i32;
    let file = File::options().read(true).open(path)?;
    let mut bytes: u64 = 0;
    let rc = unsafe { libc::ioctl(file.as_raw_fd(), BLKGETSIZE64 as _, &mut bytes as *mut u64) };
    if rc < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(bytes)
}

/// Where a live device-mapper device shows up.
pub fn node(name: &str) -> String {
    format!("/dev/block/mapper/{name}")
}

/// Make sure a `/dev` node exists for a mapped device and return its path.
///
/// On a full Android system `ueventd` creates it; in a recovery ramdisk there
/// is nobody watching, so the node has to be made by hand from
/// `/sys/class/block/dm-*/dev`.
pub fn ensure_node(name: &str) -> io::Result<String> {
    let path = node(name);
    let sys = std::fs::read_dir("/sys/class/block")?;
    for entry in sys.flatten() {
        let dir = entry.path();
        let named = std::fs::read_to_string(dir.join("dm/name")).unwrap_or_default();
        if named.trim() != name {
            continue;
        }
        let dev = std::fs::read_to_string(dir.join("dev"))?;
        let (major, minor) = dev
            .trim()
            .split_once(':')
            .and_then(|(a, b)| Some((a.parse::<u32>().ok()?, b.parse::<u32>().ok()?)))
            .ok_or_else(|| io::Error::other("unreadable dev numbers"))?;
        // A leftover node from an earlier mapping points at numbers the kernel
        // has since handed to someone else, so always rebuild it.
        let _ = std::fs::remove_file(&path);
        if let Some(parent) = std::path::Path::new(&path).parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let rc = unsafe {
            libc::mknod(
                std::ffi::CString::new(path.clone())
                    .map_err(|why| io::Error::other(why.to_string()))?
                    .as_ptr(),
                libc::S_IFBLK | 0o600,
                libc::makedev(major, minor),
            )
        };
        if rc != 0 {
            return Err(io::Error::last_os_error());
        }
        return Ok(path);
    }
    Err(io::Error::other(format!("no dm device named {name}")))
}

/// One target the kernel knows about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// e.g. `default-key`, `crypt`, `linear`.
    pub name: String,
    /// `major.minor.patch` as reported by the target.
    pub version: [u32; 3],
}

impl Target {
    /// Whether the target advertises a feature, given the kernel's habit of
    /// carrying features as extra words in the minor version.
    pub fn supports(&self, feature: &str) -> bool {
        // The kernel reports features by bumping the minor version and naming
        // them in `/sys/module/<target>/version`; the ioctl only gives numbers.
        let _ = feature;
        false
    }

    /// One line for the console.
    pub fn line(&self) -> String {
        format!(
            "{:<14} {}.{}.{}",
            self.name, self.version[0], self.version[1], self.version[2]
        )
    }
}

/// Why asking the kernel failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// No `/dev/device-mapper`, so device-mapper is not available here.
    NoControl,
    /// The ioctl failed with this errno.
    Io(i32),
}

impl Failure {
    /// One line for the console.
    pub fn zh(self) -> String {
        match self {
            Failure::NoControl => "没有 /dev/device-mapper，这个内核不带 device-mapper".to_string(),
            Failure::Io(code) => format!("device-mapper 查询失败（错误码 {code}）"),
        }
    }
}

fn open_control() -> Result<File, Failure> {
    File::options()
        .read(true)
        .write(true)
        .open("/dev/device-mapper")
        .map_err(|e| match e.kind() {
            io::ErrorKind::NotFound => Failure::NoControl,
            _ => Failure::Io(e.raw_os_error().unwrap_or(0)),
        })
}

fn word(buf: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(buf[at..at + 4].try_into().unwrap())
}

/// Parse the `dm_target_versions` chain the kernel wrote into the data area.
///
/// Each entry starts with `next` (bytes to the following entry) and three
/// version words, then a NUL-terminated name padded to eight bytes.
pub fn parse_targets(data: &[u8]) -> Vec<Target> {
    let mut out = Vec::new();
    let mut at = 0usize;
    while at + 16 <= data.len() {
        let next = word(data, at) as usize;
        let version = [word(data, at + 4), word(data, at + 8), word(data, at + 12)];
        let name_at = at + 16;
        let end = data[name_at..]
            .iter()
            .position(|b| *b == 0)
            .map(|n| name_at + n)
            .unwrap_or(data.len());
        let name = String::from_utf8_lossy(&data[name_at..end]).to_string();
        if !name.is_empty() {
            out.push(Target { name, version });
        }
        if next == 0 {
            break;
        }
        at += next;
    }
    out
}

/// The targets of one mapped device, as the kernel has them now: a working
/// table is the best teacher for building our own.
pub fn table(name: &str) -> Result<Vec<String>, Failure> {
    table_with_dump(name, false)
}

/// The same table, optionally echoing the first 160 raw bytes of the data area.
///
/// On this family of devices the kernel answers with a target count and a name
/// but zeroes the parameter area, so "what the kernel really sent" is the one
/// piece of evidence a driver bug report needs. It stays a parameter rather
/// than a switch read from the environment: a shipped binary should behave the
/// same on every phone.
pub fn table_with_dump(name: &str, dump: bool) -> Result<Vec<String>, Failure> {
    // 16 KiB is enough for the first-stage tables this phone uses.
    const ROOM: u32 = 16384;
    // The ioctl struct is header + data area, and data_start points past the
    // header: allocate both halves or the kernel reads outside our buffer.
    let mut buffer = vec![0u8; DATA_OFF + ROOM as usize];
    put_u32(&mut buffer, VERSION_OFF, 4);
    put_u32(&mut buffer, DATA_SIZE_OFF, ROOM);
    put_u32(&mut buffer, DATA_START_OFF, DATA_OFF as u32);
    buffer[NAME_OFF..NAME_OFF + name.len()].copy_from_slice(name.as_bytes());
    call(&mut buffer, 12)?; // DM_TABLE_STATUS_CMD
    let count = word(&buffer, TARGET_COUNT_OFF);
    if dump {
        let start = DATA_OFF;
        let end = (DATA_OFF + 160).min(buffer.len());
        let hex: String = buffer[start..end]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        eprintln!("raw: {hex}");
    }
    let mut out = Vec::new();
    let mut at = DATA_OFF;
    for _ in 0..count {
        if at + SPEC_BYTES > buffer.len() {
            break;
        }
        let start = u64::from_le_bytes(buffer[at..at + 8].try_into().unwrap_or([0; 8]));
        let length = u64::from_le_bytes(buffer[at + 8..at + 16].try_into().unwrap_or([0; 8]));
        let next = u32::from_le_bytes(buffer[at + 20..at + 24].try_into().unwrap_or([0; 4]));
        let kind_at = at + 24;
        let kind = String::from_utf8_lossy(&buffer[kind_at..(kind_at + 16).min(buffer.len())])
            .trim_end_matches(char::from(0))
            .to_string();
        // The last target's `next` is 0, so take the parameters up to the first
        // NUL rather than trusting the offset.
        let params_at = at + SPEC_BYTES;
        let mut params_end = params_at;
        while params_end < buffer.len() && buffer[params_end] != 0 {
            params_end += 1;
        }
        let params = String::from_utf8_lossy(&buffer[params_at..params_end]).to_string();
        out.push(format!("{start} {length} {kind} {params}"));
        if next == 0 {
            break;
        }
        at += next as usize;
    }
    Ok(out)
}

/// Ask the kernel for its device-mapper ABI version. A cheap liveness check:
/// if this fails, nothing else will work.
pub fn version() -> Result<[u32; 3], Failure> {
    let file = open_control()?;
    let fd = file.as_raw_fd();
    let mut buffer = vec![0u8; IOCTL_BYTES];
    buffer[VERSION_OFF..VERSION_OFF + 4].copy_from_slice(&4u32.to_le_bytes());
    buffer[VERSION_OFF + 4..VERSION_OFF + 8].copy_from_slice(&0u32.to_le_bytes());
    buffer[VERSION_OFF + 8..VERSION_OFF + 12].copy_from_slice(&0u32.to_le_bytes());
    buffer[DATA_SIZE_OFF..DATA_SIZE_OFF + 4].copy_from_slice(&(IOCTL_BYTES as u32).to_le_bytes());
    buffer[DATA_START_OFF..DATA_START_OFF + 4].copy_from_slice(&0u32.to_le_bytes());
    let ptr = buffer.as_mut_ptr();
    let rc = unsafe { libc::ioctl(fd, iowr(DM_VERSION_CMD) as _, ptr) };
    if rc < 0 {
        return Err(Failure::Io(
            io::Error::last_os_error().raw_os_error().unwrap_or(0),
        ));
    }
    Ok([
        word(&buffer, VERSION_OFF),
        word(&buffer, VERSION_OFF + 4),
        word(&buffer, VERSION_OFF + 8),
    ])
}

/// Ask the kernel for every target it has.
pub fn targets() -> Result<Vec<Target>, Failure> {
    let file = open_control()?;
    let fd = file.as_raw_fd();
    let mut buffer = vec![0u8; IOCTL_BYTES + 16 * 1024];

    // The version words are written by us: the kernel accepts what we claim it
    // is and echoes back its own, so any sane triple works for the first call.
    buffer[VERSION_OFF..VERSION_OFF + 4].copy_from_slice(&4u32.to_le_bytes());
    buffer[VERSION_OFF + 4..VERSION_OFF + 8].copy_from_slice(&0u32.to_le_bytes());
    buffer[VERSION_OFF + 8..VERSION_OFF + 12].copy_from_slice(&0u32.to_le_bytes());
    let total_bytes = buffer.len() as u32;
    buffer[DATA_SIZE_OFF..DATA_SIZE_OFF + 4].copy_from_slice(&total_bytes.to_le_bytes());
    buffer[DATA_START_OFF..DATA_START_OFF + 4].copy_from_slice(&0u32.to_le_bytes());
    buffer[FLAGS_OFF..FLAGS_OFF + 4].copy_from_slice(&0u32.to_le_bytes());

    let ptr = buffer.as_mut_ptr();
    let rc = unsafe { libc::ioctl(fd, iowr(DM_LIST_VERSIONS_CMD) as _, ptr) };
    if rc < 0 {
        return Err(Failure::Io(
            io::Error::last_os_error().raw_os_error().unwrap_or(0),
        ));
    }
    let start = word(&buffer, DATA_START_OFF) as usize;
    let end = buffer.len().min(start.saturating_add(16 * 1024));
    Ok(parse_targets(&buffer[start.min(end)..end]))
}

/// Whether `default-key` is present, and whether it claims wrapped-key support.
pub fn default_key() -> Result<(bool, bool), Failure> {
    let list = targets()?;
    let found = list.iter().find(|t| t.name == "default-key");
    match found {
        // A minor version of 0 is the plain target; anything higher is the
        // wrapped-key capable build on this kernel tree.
        Some(target) => Ok((true, target.version[1] > 0)),
        None => Ok((false, false)),
    }
}

/// Current /dev/device-mapper state, for the doctor.
pub fn probe() -> Result<Vec<Target>, Failure> {
    targets()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(next: u32, version: [u32; 3], name: &str) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&next.to_le_bytes());
        for word in version {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        bytes.extend_from_slice(name.as_bytes());
        bytes.push(0);
        while bytes.len() % 8 != 0 {
            bytes.push(0);
        }
        bytes
    }

    #[test]
    fn the_kernel_chain_is_walked_by_next_offsets() {
        // next 是「到下一个条目的字节数」，所以先量出第一条的真实长度再回填。
        let mut first = entry(0, [1, 0, 0], "linear");
        let first_len = first.len() as u32;
        first[0..4].copy_from_slice(&first_len.to_le_bytes());
        let mut data = first;
        let second = entry(0, [1, 5, 0], "crypt");
        data.extend_from_slice(&second);

        let targets = parse_targets(&data);
        assert_eq!(targets.len(), 2);
        assert_eq!(targets[0].name, "linear");
        assert_eq!(targets[1].name, "crypt");
        assert_eq!(targets[1].version, [1, 5, 0]);
    }

    #[test]
    fn a_last_entry_without_next_stops_the_walk() {
        let data = entry(0, [1, 0, 0], "default-key");
        let targets = parse_targets(&data);
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].name, "default-key");
    }

    #[test]
    fn garbage_does_not_panic() {
        assert!(parse_targets(&[]).is_empty());
        assert!(parse_targets(&[1, 2, 3]).is_empty());
        let mut odd = entry(64, [0, 0, 0], "");
        odd.truncate(20);
        let _ = parse_targets(&odd);
    }
}
