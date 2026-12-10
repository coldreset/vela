//! The things a recovery touches, behind traits.
//!
//! Everything above this crate — plans, triage, the UI — is pure logic that can
//! be tested on a laptop. This crate is the boundary where that logic meets the
//! outside world: block devices, a framebuffer, a key source.
//!
//! The point of putting the boundary here is that the *real* implementations can
//! be swapped in without touching a single line of the layers above: on a phone
//! [`BlockDevice`] is an `open("/dev/block/by-name/…")` wrapper and
//! [`FrameSink`] is fbdev; in tests and in the demo both are memory.
//!
//! No dependencies on purpose. Nothing here knows what a partition table is.

use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// A random-access, byte-addressed block device.
///
/// `read_at`/`write_at` take an offset so the same trait covers a whole
/// partition and a region inside one. Implementations must reject a range that
/// runs past [`BlockDevice::size`] rather than growing silently.
pub trait BlockDevice {
    fn size(&self) -> u64;
    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> io::Result<()>;
    fn write_at(&mut self, offset: u64, buf: &[u8]) -> io::Result<()>;
    fn sync(&mut self) -> io::Result<()>;
}

/// Wraps a disk and fails once a write would cross `at`.
///
/// A real partition does not fail on purpose, so the rollback path has no
/// rehearsal without this: `apply --fail-at` on `--real` swaps the device for
/// this wrapper, the writer takes its error path, and the blocks it backed up
/// before that write are what the rollback puts back.
pub struct FaultyDisk<D> {
    inner: D,
    at: u64,
    written: u64,
    /// The failure is injected once. If it stayed armed, the rollback that
    /// follows could not put the original blocks back either — which is the one
    /// thing this wrapper exists to observe.
    failed: bool,
}

impl<D> FaultyDisk<D> {
    pub fn new(inner: D, at: u64) -> Self {
        Self {
            inner,
            at,
            written: 0,
            failed: false,
        }
    }
}

impl<D: BlockDevice> BlockDevice for FaultyDisk<D> {
    fn size(&self) -> u64 {
        self.inner.size()
    }

    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        self.inner.read_at(offset, buf)
    }

    fn write_at(&mut self, offset: u64, buf: &[u8]) -> io::Result<()> {
        let end = self.written.saturating_add(buf.len() as u64);
        if !self.failed && end > self.at {
            self.failed = true;
            return Err(io::Error::other(format!(
                "injected failure after {} bytes (--fail-at {})",
                self.written, self.at
            )));
        }
        self.written = end;
        self.inner.write_at(offset, buf)
    }

    fn sync(&mut self) -> io::Result<()> {
        self.inner.sync()
    }
}

/// A read-only view over a byte slice, so an in-memory payload goes through
/// the same `BlockDevice` path as a file on disk.
pub struct SliceDisk<'a> {
    bytes: &'a [u8],
}

impl<'a> SliceDisk<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { bytes }
    }
}

impl BlockDevice for SliceDisk<'_> {
    fn size(&self) -> u64 {
        self.bytes.len() as u64
    }

    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        let end = offset
            .checked_add(buf.len() as u64)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "offset overflow"))?;
        if end > self.bytes.len() as u64 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "read past the end of the slice",
            ));
        }
        buf.copy_from_slice(&self.bytes[offset as usize..end as usize]);
        Ok(())
    }

    fn write_at(&mut self, _offset: u64, _buf: &[u8]) -> io::Result<()> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "a slice is read only",
        ))
    }

    fn sync(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A block device that lives in a `Vec<u8>`.
///
/// `fail_at` makes the next write that *reaches* that offset fail with
/// [`io::ErrorKind::Other`], which is how the writer's rollback path gets
/// exercised without a flaky phone.
pub struct MemoryDisk {
    bytes: Vec<u8>,
    fail_at: Option<u64>,
    pub written: u64,
}

impl MemoryDisk {
    pub fn new(size: u64, fill: u8) -> Self {
        Self {
            bytes: vec![fill; size as usize],
            fail_at: None,
            written: 0,
        }
    }

    /// A device that pretends to fail once the writer reaches `at`.
    pub fn failing_at(size: u64, fill: u8, at: u64) -> Self {
        let mut d = Self::new(size, fill);
        d.fail_at = Some(at);
        d
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

impl BlockDevice for MemoryDisk {
    fn size(&self) -> u64 {
        self.bytes.len() as u64
    }

    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        let end = offset
            .checked_add(buf.len() as u64)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "offset overflow"))?;
        if end > self.size() {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                format!("read {offset}..{end} past the end of {} bytes", self.size()),
            ));
        }
        buf.copy_from_slice(&self.bytes[offset as usize..end as usize]);
        Ok(())
    }

    fn write_at(&mut self, offset: u64, buf: &[u8]) -> io::Result<()> {
        let end = offset
            .checked_add(buf.len() as u64)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "offset overflow"))?;
        if end > self.size() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "write {offset}..{end} past the end of {} bytes",
                    self.size()
                ),
            ));
        }
        if let Some(at) = self.fail_at {
            if offset <= at && at < end {
                self.fail_at = None;
                return Err(io::Error::other(format!("injected failure at byte {at}")));
            }
        }
        self.bytes[offset as usize..end as usize].copy_from_slice(buf);
        self.written += buf.len() as u64;
        Ok(())
    }

    fn sync(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A real file or block device. The same code path writes `target/disk.img`
/// in tests and `/dev/block/by-name/boot_a` on the phone.
pub struct FileDisk {
    file: File,
    size: u64,
    path: PathBuf,
}

impl FileDisk {
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        let path = path.as_ref().to_path_buf();
        let file = OpenOptions::new().read(true).write(true).open(&path)?;
        let mut size = file.metadata()?.len();
        if size == 0 {
            // block devices often report a zero length; seeking to the end is
            // the portable way to ask the kernel for their size
            let mut probe = &file;
            size = probe.seek(SeekFrom::End(0))?;
        }
        if size == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{} has no size", path.display()),
            ));
        }
        Ok(Self { file, size, path })
    }

    pub fn open_with_size(path: impl AsRef<Path>, size: u64) -> io::Result<Self> {
        let path = path.as_ref().to_path_buf();
        let file = OpenOptions::new().read(true).write(true).open(&path)?;
        Ok(Self { file, size, path })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl BlockDevice for FileDisk {
    fn size(&self) -> u64 {
        self.size
    }

    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        let end = offset + buf.len() as u64;
        if end > self.size {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                format!("read {offset}..{end} past {} bytes", self.size),
            ));
        }
        self.file.seek(SeekFrom::Start(offset))?;
        self.file.read_exact(buf)
    }

    fn write_at(&mut self, offset: u64, buf: &[u8]) -> io::Result<()> {
        let end = offset + buf.len() as u64;
        if end > self.size {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("write {offset}..{end} past {} bytes", self.size),
            ));
        }
        self.file.seek(SeekFrom::Start(offset))?;
        self.file.write_all(buf)
    }

    fn sync(&mut self) -> io::Result<()> {
        self.file.sync_all()
    }
}

/// What the writer needs from a set of disks.
pub trait DiskLookup {
    fn get(&mut self, name: &str) -> Option<&mut (dyn BlockDevice + '_)>;
}

/// A set that can hold memory disks, file images, or real block devices.
pub struct DiskMap {
    disks: BTreeMap<String, Box<dyn BlockDevice>>,
}

impl DiskMap {
    pub fn new() -> Self {
        Self {
            disks: BTreeMap::new(),
        }
    }

    pub fn insert(&mut self, name: &str, disk: impl BlockDevice + 'static) {
        self.disks.insert(name.to_string(), Box::new(disk));
    }

    pub fn get_disk(&mut self, name: &str) -> Option<&mut (dyn BlockDevice + '_)> {
        self.disks
            .get_mut(name)
            .map(|d| &mut **d as &mut (dyn BlockDevice + '_))
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.disks.keys().map(|s| s.as_str())
    }
}

impl Default for DiskMap {
    fn default() -> Self {
        Self::new()
    }
}

impl DiskLookup for DiskMap {
    fn get(&mut self, name: &str) -> Option<&mut (dyn BlockDevice + '_)> {
        self.get_disk(name)
    }
}

/// The disks a recovery would write to, by partition name.
pub struct DiskSet {
    disks: BTreeMap<String, MemoryDisk>,
}

impl DiskSet {
    pub fn new() -> Self {
        Self {
            disks: BTreeMap::new(),
        }
    }

    /// Populate from a device description: every partition gets a disk of its
    /// stated size, filled with `fill` so a test can tell "untouched" from
    /// "rewritten with the same bytes by accident".
    pub fn from_partitions<'a, I>(parts: I, fill: u8) -> Self
    where
        I: IntoIterator<Item = (&'a str, u64)>,
    {
        let mut set = Self::new();
        for (name, size) in parts {
            set.disks
                .insert(name.to_string(), MemoryDisk::new(size, fill));
        }
        set
    }

    pub fn insert(&mut self, name: &str, disk: MemoryDisk) {
        self.disks.insert(name.to_string(), disk);
    }

    pub fn get(&mut self, name: &str) -> Option<&mut MemoryDisk> {
        self.disks.get_mut(name)
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.disks.keys().map(|s| s.as_str())
    }
}

impl Default for DiskSet {
    fn default() -> Self {
        Self::new()
    }
}

impl DiskLookup for DiskSet {
    fn get(&mut self, name: &str) -> Option<&mut (dyn BlockDevice + '_)> {
        self.disks
            .get_mut(name)
            .map(|d| d as &mut (dyn BlockDevice + '_))
    }
}

/// Where pixels go. On a phone this is fbdev; in the demo it is a `Vec<u8>`.
pub trait FrameSink {
    fn size(&self) -> (u32, u32);
    /// `rgba` is `width * height * 4`, tightly packed, straight alpha.
    fn present(&mut self, rgba: &[u8]) -> io::Result<()>;
}

/// A framebuffer that keeps the last frame, so tests can assert on pixels.
pub struct MemoryFrame {
    width: u32,
    height: u32,
    last: Vec<u8>,
    pub frames: u32,
}

impl MemoryFrame {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            last: vec![0; (width * height * 4) as usize],
            frames: 0,
        }
    }

    pub fn last(&self) -> &[u8] {
        &self.last
    }
}

impl FrameSink for MemoryFrame {
    fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    fn present(&mut self, rgba: &[u8]) -> io::Result<()> {
        if rgba.len() != (self.width * self.height * 4) as usize {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "frame size does not match the sink",
            ));
        }
        self.last.copy_from_slice(rgba);
        self.frames += 1;
        Ok(())
    }
}

#[cfg(test)]
mod faulty_tests {
    use super::*;

    #[test]
    fn a_faulty_disk_fails_once_and_then_lets_the_rollback_through() {
        let mut disk = FaultyDisk::new(MemoryDisk::new(4096, 0xAA), 2048);
        disk.write_at(0, &[1u8; 2048]).expect("first block lands");
        let err = disk.write_at(2048, &[2u8; 2048]).expect_err("injected");
        assert!(err
            .to_string()
            .contains("injected failure after 2048 bytes"));
        // the wrapper must not stay armed: the rollback writes through the same
        // handle, and a second failure would make it look like rollback broke
        disk.write_at(0, &[3u8; 2048])
            .expect("rollback write lands");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_image(name: &str) -> PathBuf {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/test-tmp");
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(format!(
            "vela-{name}-{}-{}.img",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    #[test]
    fn memory_disk_rejects_writes_past_the_end() {
        let mut d = MemoryDisk::new(16, 0);
        assert!(d.write_at(12, &[0u8; 8]).is_err());
        assert!(d.write_at(16, &[0u8; 1]).is_err());
        d.write_at(8, &[1u8; 8]).unwrap();
        assert_eq!(d.bytes()[8..], [1u8; 8]);
    }

    #[test]
    fn injected_failure_fires_once() {
        let mut d = MemoryDisk::failing_at(64, 0, 10);
        assert!(d.write_at(0, &[7u8; 32]).is_err());
        // it only fires once, so the rollback write can succeed
        d.write_at(0, &[9u8; 32]).unwrap();
    }

    #[test]
    fn file_disk_reads_writes_and_syncs() {
        let path = temp_image("filedisk");
        std::fs::File::create(&path).unwrap().set_len(16).unwrap();
        let mut disk = FileDisk::open(&path).unwrap();
        assert_eq!(disk.size(), 16);
        disk.write_at(4, &[7u8; 8]).unwrap();
        disk.sync().unwrap();
        let mut back = [0u8; 8];
        disk.read_at(4, &mut back).unwrap();
        assert_eq!(back, [7u8; 8]);
        assert!(disk.write_at(12, &[0u8; 8]).is_err());
        drop(disk);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn disk_map_serves_file_disks() {
        let path = temp_image("diskmap");
        std::fs::File::create(&path).unwrap().set_len(8).unwrap();
        let mut map = DiskMap::new();
        map.insert("boot", FileDisk::open(&path).unwrap());
        map.get("boot").unwrap().write_at(0, b"VELA").unwrap();
        let mut back = [0u8; 4];
        map.get("boot").unwrap().read_at(0, &mut back).unwrap();
        assert_eq!(&back, b"VELA");
        drop(map);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn frame_sink_checks_its_size() {
        let mut f = MemoryFrame::new(2, 2);
        assert!(f.present(&[0u8; 4]).is_err());
        f.present(&[1u8; 16]).unwrap();
        assert_eq!(f.frames, 1);
        assert_eq!(f.last()[0], 1);
    }
}
