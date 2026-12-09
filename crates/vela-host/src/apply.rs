//! The writer: the first thing in Vela that actually changes bytes.
//!
//! It runs against [`BlockDevice`]s, so the same code path is exercised by tests
//! on memory disks and (later) by a phone writing `/dev/block/by-name/…`.
//!
//! Two promises are enforced here rather than documented here:
//!
//! 1. **Nothing is written until the plan allows it.** A blocked plan (no space,
//!    delta payload, missing partition) is refused before the first byte.
//! 2. **Every reversible step can be undone.** The original bytes of each
//!    reversible step are read into the backup store *before* that step writes,
//!    and any failure rolls all of them back and syncs.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::PathBuf;

use vela_io::DiskLookup;

use crate::device::strip_slot;
use crate::plan::{Plan, PlanStep};
use crate::sha256::Sha256;

/// Where the bytes to write come from.
///
/// A real implementation reads the package (payload.bin entry, sparse image,
/// zip member). [`PatternPayload`] generates deterministic bytes so the writer
/// can be tested end to end without shipping a 6 GiB file.
pub trait Payload {
    /// Called once per step, with the partition and how many bytes will be read.
    fn open(&mut self, part: &str, bytes: u64) -> io::Result<()>;
    /// Fill `buf`; returning fewer bytes than `buf.len()` is an error.
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize>;
}

/// Deterministic filler: the same partition always yields the same bytes, so a
/// test can hash the expected result without keeping a fixture around.
pub struct PatternPayload {
    state: u64,
}

impl PatternPayload {
    pub fn new() -> Self {
        Self { state: 0 }
    }
}

impl Default for PatternPayload {
    fn default() -> Self {
        Self::new()
    }
}

impl Payload for PatternPayload {
    fn open(&mut self, part: &str, _bytes: u64) -> io::Result<()> {
        // seed from the name so two partitions never produce the same stream
        let mut seed: u64 = 0xcbf2_9ce4_8422_2325;
        for b in part.bytes() {
            seed ^= b as u64;
            seed = seed.wrapping_mul(0x100_0000_01b3);
        }
        self.state = seed | 1;
        Ok(())
    }

    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        for slot in buf.iter_mut() {
            // xorshift64*, cheap and deterministic
            self.state ^= self.state >> 12;
            self.state ^= self.state << 25;
            self.state ^= self.state >> 27;
            *slot = (self.state.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 56) as u8;
        }
        Ok(buf.len())
    }
}

/// Bytes straight out of a raw image file, such as `boot.img`/`dtbo.img`.
pub struct FilePayload {
    file: File,
}

impl FilePayload {
    pub fn open(path: &std::path::Path) -> io::Result<Self> {
        Ok(Self {
            file: File::open(path)?,
        })
    }
}

impl Payload for FilePayload {
    fn open(&mut self, _part: &str, _bytes: u64) -> io::Result<()> {
        use std::io::Seek;
        self.file.seek(std::io::SeekFrom::Start(0))?;
        Ok(())
    }

    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.file.read(buf)?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "raw image ended before the planned bytes were read",
            ));
        }
        Ok(n)
    }
}

/// Bytes straight out of a `payload.bin`'s data blob.
///
/// Only whole-image ops are served (`REPLACE`/`ZERO`); a package whose partition
/// needs a source image is refused by the reader instead of being approximated.
pub struct PackagePayload<'a> {
    source: crate::payload::Source<'a>,
    manifest: crate::payload::PayloadManifest,
    cursor: Option<crate::payload::PayloadCursor>,
}

impl<'a> PackagePayload<'a> {
    pub fn new(file: &'a [u8]) -> Result<Self, crate::payload::PayloadError> {
        let manifest = crate::payload::parse(file)?;
        Ok(Self {
            source: crate::payload::Source::from_bytes(file),
            manifest,
            cursor: None,
        })
    }

    /// The same package read straight from a device, so a multi-gigabyte
    /// payload never has to fit in memory.
    pub fn from_device(
        source: &'a mut dyn vela_io::BlockDevice,
    ) -> Result<Self, crate::payload::PayloadError> {
        let manifest = crate::payload::parse_from(source)?;
        Ok(Self {
            source: crate::payload::Source::from_device(source),
            manifest,
            cursor: None,
        })
    }

    pub fn manifest(&self) -> &crate::payload::PayloadManifest {
        &self.manifest
    }

    /// Does this package actually carry data for `part`? A manifest-only payload
    /// (as produced for plan previews) does not.
    pub fn has_data_for(&self, part: &str) -> bool {
        self.manifest
            .partition(part)
            .map(|p| !p.ops.is_empty())
            .unwrap_or(false)
    }

    pub fn ops_for(&self, part: &str) -> usize {
        self.manifest
            .partition(part)
            .map(|p| p.ops.len())
            .unwrap_or(0)
    }
}

impl Payload for PackagePayload<'_> {
    fn open(&mut self, part: &str, _bytes: u64) -> io::Result<()> {
        self.cursor = Some(
            crate::payload::PayloadCursor::new(&self.manifest, part)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e.to_string()))?,
        );
        Ok(())
    }

    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let Some(cursor) = self.cursor.as_mut() else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "no partition opened",
            ));
        };
        let len = self.source.len();
        let device = self.source.device();
        cursor.read_from(device, len, buf)
    }
}

pub struct ApplyOpts {
    /// Bytes per write call. 1 MiB keeps the ledger readable and matches nothing
    /// in particular — a phone may want 128 KiB.
    pub chunk: usize,
    /// Hash what was written, so the caller can compare against the package.
    pub hash: bool,
    /// Where original blocks are kept. `None` keeps them in RAM (tests/small
    /// steps); a real write must point this at a directory on `/data`.
    pub backup_dir: Option<PathBuf>,
}

impl Default for ApplyOpts {
    fn default() -> Self {
        Self {
            chunk: 1024 * 1024,
            hash: true,
            backup_dir: None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct AppliedStep {
    pub part: String,
    pub bytes: u64,
    pub sha256: String,
    pub backed_up: u64,
}

#[derive(Clone, Debug)]
pub struct Applied {
    pub steps: Vec<AppliedStep>,
    pub backup_bytes: u64,
    /// True when a failure was rolled back and the disks are as they were.
    pub rolled_back: bool,
}

#[derive(Debug)]
pub struct ApplyError {
    /// Index of the step that failed, when it got that far.
    pub step: Option<usize>,
    pub part: Option<String>,
    pub source: io::Error,
    /// True when every completed step was undone.
    pub rolled_back: bool,
}

impl std::fmt::Display for ApplyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match (&self.part, self.step) {
            (Some(part), Some(i)) => write!(
                f,
                "step {} ({}): {}{}",
                i + 1,
                part,
                self.source,
                if self.rolled_back {
                    " — rolled back"
                } else {
                    " — rollback incomplete"
                }
            ),
            _ => write!(
                f,
                "{}{}",
                self.source,
                if self.rolled_back {
                    " — rolled back"
                } else {
                    ""
                }
            ),
        }
    }
}

/// A region of a disk that was copied aside before it was overwritten.
enum Saved {
    Memory {
        disk: String,
        offset: u64,
        bytes: Vec<u8>,
    },
    File {
        disk: String,
        offset: u64,
        len: u64,
        path: PathBuf,
    },
}

impl Saved {
    fn len(&self) -> u64 {
        match self {
            Saved::Memory { bytes, .. } => bytes.len() as u64,
            Saved::File { len, .. } => *len,
        }
    }
}

pub fn apply(
    plan: &Plan,
    disks: &mut impl DiskLookup,
    payload: &mut dyn Payload,
    opts: &ApplyOpts,
) -> Result<Applied, ApplyError> {
    if plan.blocking() {
        return Err(ApplyError {
            step: None,
            part: None,
            source: io::Error::other(format!(
                "plan is blocked ({}): refusing before the first byte",
                if plan.delta { "delta payload" } else { "risk" }
            )),
            rolled_back: true,
        });
    }

    let mut saved: Vec<Saved> = Vec::new();
    let mut out: Vec<AppliedStep> = Vec::new();

    for (index, step) in plan.steps.iter().enumerate() {
        match write_step(index, step, disks, payload, opts, &mut saved) {
            Ok(applied) => out.push(applied),
            Err((source, part)) => {
                let rolled_back = rollback(&saved, disks).is_ok();
                return Err(ApplyError {
                    step: Some(index),
                    part: Some(part),
                    source,
                    rolled_back,
                });
            }
        }
    }

    Ok(Applied {
        backup_bytes: saved.iter().map(Saved::len).sum(),
        steps: out,
        rolled_back: false,
    })
}

fn write_step(
    index: usize,
    step: &PlanStep,
    disks: &mut impl DiskLookup,
    payload: &mut dyn Payload,
    opts: &ApplyOpts,
    saved: &mut Vec<Saved>,
) -> Result<AppliedStep, (io::Error, String)> {
    let disk_name = step
        .disk
        .clone()
        .unwrap_or_else(|| strip_slot(&step.part).to_string());
    let part = step.part.clone();
    let segments: Vec<crate::plan::WriteSegment> = if step.segments.is_empty() {
        vec![crate::plan::WriteSegment {
            src_offset: 0,
            dst_offset: 0,
            len: step.bytes,
        }]
    } else {
        step.segments.clone()
    };
    let total = segments
        .iter()
        .try_fold(0u64, |total, segment| total.checked_add(segment.len));
    let Some(total) = total else {
        return Err((io::Error::other("segment byte total overflows u64"), part));
    };
    if total != step.bytes {
        return Err((
            io::Error::other(format!(
                "segments cover {total} bytes, the step says {}",
                step.bytes
            )),
            part,
        ));
    }

    let disk = match disks.get(&disk_name) {
        Some(d) => d,
        None => return Err((io::Error::other(format!("no such disk: {disk_name}")), part)),
    };
    for s in &segments {
        let Some(end) = s.dst_offset.checked_add(s.len) else {
            return Err((
                io::Error::other(format!(
                    "destination range overflows u64: offset={} len={}",
                    s.dst_offset, s.len
                )),
                part,
            ));
        };
        if end > disk.size() {
            return Err((
                io::Error::other(format!(
                    "{disk_name} is {} bytes, segment wants {}..{}",
                    disk.size(),
                    s.dst_offset,
                    end
                )),
                part,
            ));
        }
    }

    // keep the original bytes before touching anything
    let mut backed_up = 0u64;
    if step.reversible {
        let multi = segments.len() > 1;
        for (si, s) in segments.iter().enumerate() {
            if s.len == 0 {
                continue;
            }
            let name = if multi {
                format!("{index:02}-{si:02}-{disk_name}.bak")
            } else {
                format!("{index:02}-{disk_name}.bak")
            };
            let entry = match &opts.backup_dir {
                Some(dir) => {
                    fs::create_dir_all(dir).map_err(|e| (e, part.clone()))?;
                    let path = dir.join(name);
                    let mut out = File::create(&path).map_err(|e| (e, part.clone()))?;
                    let mut buf = vec![0u8; opts.chunk.min(s.len as usize).max(1)];
                    let mut hasher = Sha256::new();
                    let mut offset = 0u64;
                    while offset < s.len {
                        let want = (s.len - offset).min(buf.len() as u64) as usize;
                        disk.read_at(s.dst_offset + offset, &mut buf[..want])
                            .map_err(|e| (e, part.clone()))?;
                        hasher.update(&buf[..want]);
                        out.write_all(&buf[..want]).map_err(|e| (e, part.clone()))?;
                        offset += want as u64;
                    }
                    out.sync_all().map_err(|e| (e, part.clone()))?;
                    // the sidecar is what makes the pool restorable later, when
                    // nothing remembers which offset these bytes came from
                    let meta = format!(
                        "disk={}\noffset={}\nlen={}\nsha256={}\n",
                        disk_name,
                        s.dst_offset,
                        s.len,
                        hasher.finish_hex()
                    );
                    let meta_path = path.with_extension("meta");
                    fs::write(&meta_path, meta).map_err(|e| (e, part.clone()))?;
                    Saved::File {
                        disk: disk_name.clone(),
                        offset: s.dst_offset,
                        len: s.len,
                        path,
                    }
                }
                None => {
                    if s.len > 64 * 1024 * 1024 {
                        return Err((
                            io::Error::other("backup_dir is required for large partitions"),
                            part,
                        ));
                    }
                    let mut original = vec![0u8; s.len as usize];
                    disk.read_at(s.dst_offset, &mut original)
                        .map_err(|e| (e, part.clone()))?;
                    Saved::Memory {
                        disk: disk_name.clone(),
                        offset: s.dst_offset,
                        bytes: original,
                    }
                }
            };
            backed_up += s.len;
            saved.push(entry);
        }
    }

    if let Err(e) = payload.open(&part, step.bytes) {
        return Err((e, part));
    }

    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; opts.chunk.min(step.bytes as usize).max(1)];
    let mut src_pos = 0u64;
    for s in &segments {
        if s.src_offset > src_pos {
            let mut skip = s.src_offset - src_pos;
            while skip > 0 {
                let want = skip.min(buf.len() as u64) as usize;
                let n = match payload.read(&mut buf[..want]) {
                    Ok(n) => n,
                    Err(e) => return Err((e, part)),
                };
                if n == 0 {
                    return Err((
                        io::Error::new(
                            io::ErrorKind::UnexpectedEof,
                            "payload ended before the planned bytes were read",
                        ),
                        part,
                    ));
                }
                skip -= n as u64;
                src_pos += n as u64;
            }
        }
        let mut done = 0u64;
        while done < s.len {
            let want = (s.len - done).min(buf.len() as u64) as usize;
            let n = match payload.read(&mut buf[..want]) {
                Ok(n) => n,
                Err(e) => return Err((e, part)),
            };
            if n == 0 {
                return Err((
                    io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "payload ended before the planned bytes were read",
                    ),
                    part,
                ));
            }
            if opts.hash {
                hasher.update(&buf[..n]);
            }
            if let Err(e) = disk.write_at(s.dst_offset + done, &buf[..n]) {
                return Err((e, part));
            }
            done += n as u64;
            src_pos += n as u64;
        }
    }
    if let Err(e) = disk.sync() {
        return Err((e, part));
    }

    Ok(AppliedStep {
        part,
        bytes: step.bytes,
        sha256: if opts.hash {
            hasher.finish_hex()
        } else {
            String::new()
        },
        backed_up,
    })
}

fn rollback(saved: &[Saved], disks: &mut impl DiskLookup) -> io::Result<()> {
    // newest first: an earlier save of the same region must win
    for s in saved.iter().rev() {
        match s {
            Saved::Memory {
                disk,
                offset,
                bytes,
            } => {
                let dev = disks
                    .get(disk)
                    .ok_or_else(|| io::Error::other(format!("no such disk: {disk}")))?;
                dev.write_at(*offset, bytes)?;
                dev.sync()?;
            }
            Saved::File {
                disk,
                offset,
                len,
                path,
            } => {
                let mut backup = File::open(path)?;
                let dev = disks
                    .get(disk)
                    .ok_or_else(|| io::Error::other(format!("no such disk: {disk}")))?;
                let mut buf = vec![0u8; (1024 * 1024).min(*len as usize).max(1)];
                let mut done = 0u64;
                while done < *len {
                    let want = (*len - done).min(buf.len() as u64) as usize;
                    backup.read_exact(&mut buf[..want])?;
                    dev.write_at(*offset + done, &buf[..want])?;
                    done += want as u64;
                }
                dev.sync()?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::demo_nezha;
    use crate::package::{Format, PackageFacts};
    use vela_io::DiskSet;

    fn facts(parts: &[(&str, u64)], delta: bool) -> PackageFacts {
        PackageFacts {
            name: "test".into(),
            size: parts.iter().map(|(_, b)| *b).sum(),
            sha256: String::new(),
            format: Format::Payload,
            is_delta: delta,
            partitions: parts
                .iter()
                .map(|(n, b)| crate::package::InnerPart::new(*n, *b))
                .collect(),
            expanded_bytes: parts.iter().map(|(_, b)| *b).sum(),
            notes: Vec::new(),
        }
    }

    /// Only the disks a test actually writes to: a fixture's `userdata` is
    /// hundreds of gigabytes and would be a real allocation here.
    fn small_disks(names: &[&str], size: u64) -> DiskSet {
        let mut set = DiskSet::new();
        for n in names {
            set.insert(n, vela_io::MemoryDisk::new(size, 0xAA));
        }
        set
    }

    #[test]
    fn overflowing_segment_total_is_rejected_before_writing() {
        let dev = demo_nezha();
        let mut disks = small_disks(&["boot"], 8192);
        let mut plan = crate::plan::build(&facts(&[("boot", 4096)], false), &dev, 0);
        plan.steps[0].segments = vec![
            crate::plan::WriteSegment {
                src_offset: 0,
                dst_offset: 0,
                len: u64::MAX,
            },
            crate::plan::WriteSegment {
                src_offset: 0,
                dst_offset: 0,
                len: 1,
            },
        ];
        let mut payload = PatternPayload::new();

        let err = apply(&plan, &mut disks, &mut payload, &ApplyOpts::default()).unwrap_err();
        assert!(err.to_string().contains("segment byte total overflows u64"));
        assert_eq!(disks.get("boot").unwrap().written, 0);
    }

    #[test]
    fn overflowing_destination_range_is_rejected_before_writing() {
        let dev = demo_nezha();
        let mut disks = small_disks(&["boot"], 8192);
        let mut plan = crate::plan::build(&facts(&[("boot", 8)], false), &dev, 0);
        plan.steps[0].segments = vec![crate::plan::WriteSegment {
            src_offset: 0,
            dst_offset: u64::MAX - 3,
            len: 8,
        }];
        let mut payload = PatternPayload::new();

        let err = apply(&plan, &mut disks, &mut payload, &ApplyOpts::default()).unwrap_err();
        assert!(err.to_string().contains("destination range overflows u64"));
        assert_eq!(disks.get("boot").unwrap().written, 0);
    }

    #[test]
    fn writes_the_packages_own_bytes() {
        use crate::payload::fixtures;

        // a payload whose boot partition is one REPLACE op carrying 8 bytes
        let op = fixtures::op(0, 0, 0, 8);
        let part = fixtures::partition_update_with_ops("boot", Some(8), &[op]);
        let manifest = fixtures::field_bytes(13, &part);
        let file = fixtures::payload_with_data(2, &manifest, b"VELABOOT");

        let dev = demo_nezha();
        let mut disks = small_disks(&["boot"], 8192);
        let plan = crate::plan::build(&facts(&[("boot", 8)], false), &dev, 0);
        let mut payload = PackagePayload::new(&file).unwrap();
        assert!(payload.has_data_for("boot"));
        assert_eq!(payload.ops_for("boot"), 1);

        let applied = apply(&plan, &mut disks, &mut payload, &ApplyOpts::default()).unwrap();
        assert_eq!(applied.steps[0].bytes, 8);
        assert_eq!(&disks.get("boot").unwrap().bytes()[..8], b"VELABOOT");

        // the ledger hashes what it wrote, not what it meant to write
        let mut hasher = Sha256::new();
        hasher.update(b"VELABOOT");
        assert_eq!(hasher.finish_hex(), applied.steps[0].sha256);
    }

    #[test]
    fn a_manifest_only_payload_reports_no_data() {
        use crate::payload::fixtures;
        let manifest = fixtures::manifest(&[("boot", Some(4096), false)]);
        let file = fixtures::payload(2, &manifest);
        let payload = PackagePayload::new(&file).unwrap();
        assert!(!payload.has_data_for("boot"));
        assert_eq!(payload.ops_for("boot"), 0);
    }

    #[test]
    fn writes_and_hashes_what_it_writes() {
        let dev = demo_nezha();
        let mut disks = small_disks(&["boot"], 8192);
        let plan = crate::plan::build(&facts(&[("boot", 4096)], false), &dev, 0);
        let mut payload = PatternPayload::new();
        let applied = apply(&plan, &mut disks, &mut payload, &ApplyOpts::default()).unwrap();

        assert_eq!(applied.steps.len(), 1);
        assert_eq!(applied.steps[0].backed_up, 4096);
        assert!(!applied.steps[0].sha256.is_empty());

        // what the ledger says it wrote is what is actually on the disk
        let on_disk: Vec<u8> = {
            let d = disks.get("boot").unwrap();
            d.bytes()[..4096].to_vec()
        };
        let mut hasher = Sha256::new();
        hasher.update(&on_disk);
        assert_eq!(hasher.finish_hex(), applied.steps[0].sha256);
        assert!(
            on_disk.iter().any(|b| *b != 0xAA),
            "the disk was not written"
        );
    }

    #[test]
    fn file_backups_are_written_and_can_be_restored() {
        use crate::payload::fixtures;
        use vela_io::{DiskMap, FileDisk};

        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-tmp")
            .join(format!(
                "apply-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
        std::fs::create_dir_all(&dir).unwrap();
        let disk_path = dir.join("boot.img");
        std::fs::write(&disk_path, vec![0xAAu8; 8192]).unwrap();

        let mut map = DiskMap::new();
        map.insert("boot", FileDisk::open(&disk_path).unwrap());

        let op = fixtures::op(0, 0, 0, 8);
        let part = fixtures::partition_update_with_ops("boot", Some(8), &[op]);
        let manifest = fixtures::field_bytes(13, &part);
        let file = fixtures::payload_with_data(2, &manifest, b"VELABOOT");
        let mut payload = PackagePayload::new(&file).unwrap();

        let plan = crate::plan::build(&facts(&[("boot", 8)], false), &demo_nezha(), 0);
        let opts = ApplyOpts {
            backup_dir: Some(dir.join("backup")),
            ..ApplyOpts::default()
        };
        apply(&plan, &mut map, &mut payload, &opts).unwrap();

        let mut written = [0u8; 8];
        map.get("boot").unwrap().read_at(0, &mut written).unwrap();
        assert_eq!(&written, b"VELABOOT");

        let backup_path = dir.join("backup").join("00-boot.bak");
        let backup = std::fs::read(&backup_path).unwrap();
        assert_eq!(&backup[..8], &[0xAAu8; 8]);

        // put the backup back through the same path a failure would use
        let saved = Saved::File {
            disk: "boot".into(),
            offset: 0,
            len: 8,
            path: backup_path,
        };
        rollback(&[saved], &mut map).unwrap();
        map.get("boot").unwrap().read_at(0, &mut written).unwrap();
        assert_eq!(&written, &[0xAAu8; 8]);

        drop(map);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_backup_sidecar_says_where_the_bytes_came_from() {
        use crate::payload::fixtures;
        use vela_io::{DiskMap, FileDisk};

        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-tmp")
            .join(format!(
                "meta-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
        std::fs::create_dir_all(&dir).unwrap();
        let disk_path = dir.join("boot.img");
        std::fs::write(&disk_path, vec![0xAAu8; 8192]).unwrap();

        let mut map = DiskMap::new();
        map.insert("boot", FileDisk::open(&disk_path).unwrap());

        let op = fixtures::op(0, 0, 0, 8);
        let part = fixtures::partition_update_with_ops("boot", Some(8), &[op]);
        let manifest = fixtures::field_bytes(13, &part);
        let file = fixtures::payload_with_data(2, &manifest, b"VELABOOT");
        let mut payload = PackagePayload::new(&file).unwrap();

        let plan = crate::plan::build(&facts(&[("boot", 8)], false), &demo_nezha(), 0);
        let opts = ApplyOpts {
            backup_dir: Some(dir.join("backup")),
            ..ApplyOpts::default()
        };
        apply(&plan, &mut map, &mut payload, &opts).unwrap();

        let meta = std::fs::read_to_string(dir.join("backup").join("00-boot.meta")).unwrap();
        assert!(meta.contains("disk=boot"), "{meta}");
        assert!(meta.contains("offset=0"), "{meta}");
        assert!(meta.contains("len=8"), "{meta}");
        // the checksum is of the original bytes, not of what was written
        let original = [0xAAu8; 8];
        assert!(
            meta.contains(&crate::sha256::sha256_hex(&original)),
            "{meta}"
        );

        drop(map);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn logical_segments_write_into_the_super_image() {
        use crate::lp::parse_lpdump;
        use crate::payload::fixtures;
        use vela_io::{DiskMap, FileDisk};

        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-tmp")
            .join(format!(
                "logical-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
        std::fs::create_dir_all(&dir).unwrap();
        let super_path = dir.join("super.img");
        std::fs::write(&super_path, vec![0xAAu8; 64 * 1024]).unwrap();

        let layout = parse_lpdump(
            "\
Partition table:
------------------------
  Name: system_a
  Extents:
    0 .. 7 linear super 16
------------------------
",
        );
        let plan = crate::plan::build_with_super(
            &facts(&[("system", 4096)], false),
            &demo_nezha(),
            0,
            &layout,
        );
        let data: Vec<u8> = (0..4096u32).map(|i| ((i * 31 + 7) % 251) as u8).collect();
        let op = fixtures::op(0, 0, 0, 4096);
        let part = fixtures::partition_update_with_ops("system", Some(4096), &[op]);
        let manifest = fixtures::field_bytes(13, &part);
        let file = fixtures::payload_with_data(2, &manifest, &data);
        let mut payload = PackagePayload::new(&file).unwrap();

        let mut map = DiskMap::new();
        map.insert("super", FileDisk::open(&super_path).unwrap());
        let opts = ApplyOpts {
            backup_dir: Some(dir.join("backup")),
            ..ApplyOpts::default()
        };
        apply(&plan, &mut map, &mut payload, &opts).unwrap();

        let mut back = vec![0u8; 4096];
        map.get("super")
            .unwrap()
            .read_at(16 * 512, &mut back)
            .unwrap();
        assert_eq!(back, data);
        let backup = std::fs::read(dir.join("backup").join("00-super.bak")).unwrap();
        assert_eq!(backup, vec![0xAAu8; 4096]);

        let saved = Saved::File {
            disk: "super".into(),
            offset: 16 * 512,
            len: 4096,
            path: dir.join("backup").join("00-super.bak"),
        };
        rollback(&[saved], &mut map).unwrap();
        map.get("super")
            .unwrap()
            .read_at(16 * 512, &mut back)
            .unwrap();
        assert_eq!(back, vec![0xAAu8; 4096]);

        drop(map);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_failure_rolls_every_finished_step_back() {
        let dev = demo_nezha();
        let mut disks = small_disks(&["boot", "vendor_boot"], 8192);
        // the second disk fails once the writer is 2 KiB into it
        disks.insert(
            "vendor_boot",
            vela_io::MemoryDisk::failing_at(8192, 0xAA, 2048),
        );
        let plan = crate::plan::build(
            &facts(&[("boot", 4096), ("vendor_boot", 4096)], false),
            &dev,
            0,
        );
        let mut payload = PatternPayload::new();
        let err = apply(&plan, &mut disks, &mut payload, &ApplyOpts::default()).unwrap_err();
        assert!(err.rolled_back, "{err}");
        // the finished first step is back to the fill byte
        assert_eq!(disks.get("boot").unwrap().bytes()[..4096], [0xAAu8; 4096]);
    }

    #[test]
    fn blocked_plans_never_reach_a_disk() {
        let dev = demo_nezha();
        let mut disks = small_disks(&["boot"], 8192);
        let plan = crate::plan::build(&facts(&[("boot", 4096)], true), &dev, 0);
        let mut payload = PatternPayload::new();
        let err = apply(&plan, &mut disks, &mut payload, &ApplyOpts::default()).unwrap_err();
        assert!(err.step.is_none());
        assert_eq!(disks.get("boot").unwrap().written, 0);
    }
}
