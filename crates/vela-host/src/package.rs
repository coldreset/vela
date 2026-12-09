//! Recognise a package, say what it is, and list what it would write.
//!
//! Nothing here needs a device: format detection reads magic bytes, the payload
//! manifest is decoded from its protobuf header, and the SHA-256 is computed in
//! streaming chunks so a 6 GiB zip is never held in memory.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use crate::payload::{self, PayloadManifest};
use crate::sha256::Sha256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// `payload.bin` inside an OTA, decoded by [`crate::payload`].
    Payload,
    /// Android sparse image (`0xED26FF3A`).
    Sparse,
    /// `ANDROID!` boot / init_boot / vendor_boot image.
    BootImage,
    /// `AVB0` vbmeta image (big-endian header, see [`AvbInfo`]).
    Avb,
    /// ext4 superblock at offset 1080.
    Ext4,
    Erofs,
    F2fs,
    /// Zip container (an OTA, a ROM, a patch package).
    Zip,
    /// `tar.gz` rootfs.
    TarGz,
    /// `tar.zst` rootfs.
    TarZst,
    /// Unknown binary; treated as a raw image that writes one partition.
    RawImage,
    Unknown,
}

impl Format {
    pub fn label(self) -> &'static str {
        match self {
            Format::Payload => "payload.bin",
            Format::Sparse => "sparse",
            Format::BootImage => "boot image",
            Format::Avb => "vbmeta",
            Format::Ext4 => "ext4",
            Format::Erofs => "erofs",
            Format::F2fs => "f2fs",
            Format::Zip => "zip",
            Format::TarGz => "tar.gz",
            Format::TarZst => "tar.zst",
            Format::RawImage => "raw image",
            Format::Unknown => "unknown",
        }
    }
}

/// The fields of a vbmeta image that change what a plan is allowed to promise.
///
/// Read from the real header layout (all big-endian), which is the thing that
/// decides whether verification still runs after a write.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AvbInfo {
    pub version_major: u32,
    pub version_minor: u32,
    pub algorithm: u32,
    pub rollback_index: u64,
    pub flags: u32,
}

impl AvbInfo {
    pub const FLAG_HASHTREE_DISABLED: u32 = 1;
    pub const FLAG_VERIFICATION_DISABLED: u32 = 2;

    pub fn parse(head: &[u8]) -> Option<Self> {
        if head.len() < 124 || &head[..4] != b"AVB0" {
            return None;
        }
        let be32 = |o: usize| u32::from_be_bytes([head[o], head[o + 1], head[o + 2], head[o + 3]]);
        let be64 = |o: usize| {
            let mut v: u64 = 0;
            for i in 0..8 {
                v = (v << 8) | head[o + i] as u64;
            }
            v
        };
        Some(Self {
            version_major: be32(4),
            version_minor: be32(8),
            algorithm: be32(28),
            rollback_index: be64(112),
            flags: be32(120),
        })
    }

    pub fn hashtree_disabled(&self) -> bool {
        self.flags & Self::FLAG_HASHTREE_DISABLED != 0
    }

    pub fn verification_disabled(&self) -> bool {
        self.flags & Self::FLAG_VERIFICATION_DISABLED != 0
    }

    /// One line for the inspector, phrased as the consequence, not the bitfield.
    pub fn note(&self) -> String {
        let state = match (self.verification_disabled(), self.hashtree_disabled()) {
            (true, _) => "校验已关闭".to_string(),
            (false, true) => "dm-verity 已关闭".to_string(),
            _ => "校验开启".to_string(),
        };
        format!(
            "vbmeta {}.{} · flags 0x{:x} · {} · rollback {}",
            self.version_major, self.version_minor, self.flags, state, self.rollback_index
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InnerPart {
    /// Bare name without slot suffix (`boot`, `system`, …).
    pub name: String,
    pub bytes: u64,
}

impl InnerPart {
    pub fn new(name: impl Into<String>, bytes: u64) -> Self {
        Self {
            name: into_bare_name(&name.into()),
            bytes,
        }
    }
}

/// Everything the planner and the triage rules need to know about a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageFacts {
    pub name: String,
    pub size: u64,
    pub sha256: String,
    pub format: Format,
    /// Only meaningful for [`Format::Payload`].
    pub is_delta: bool,
    pub partitions: Vec<InnerPart>,
    /// Bytes on disk after the write (sparse expands, payload keeps its size).
    pub expanded_bytes: u64,
    pub notes: Vec<String>,
}

impl PackageFacts {
    pub fn total_write_bytes(&self) -> u64 {
        self.partitions
            .iter()
            .map(|p| p.bytes)
            .sum::<u64>()
            .max(self.expanded_bytes)
    }

    pub fn partition(&self, name: &str) -> Option<&InnerPart> {
        self.partitions.iter().find(|p| p.name == name)
    }
}

const SPARSE_MAGIC: [u8; 4] = [0x3A, 0xFF, 0x26, 0xED]; // 0xED26FF3A little-endian
const GZIP_MAGIC: [u8; 2] = [0x1F, 0x8B];
const ZSTD_MAGIC: [u8; 4] = [0x28, 0xB5, 0x2F, 0xFD];

/// Detect a format from the first bytes of a file.
pub fn detect(head: &[u8]) -> Format {
    if head.len() >= 4 && &head[..4] == payload::MAGIC {
        return Format::Payload;
    }
    if head.len() >= 4 && head[..4] == SPARSE_MAGIC {
        return Format::Sparse;
    }
    if head.len() >= 8 && &head[..8] == b"ANDROID!" {
        return Format::BootImage;
    }
    if head.len() >= 4 && &head[..4] == b"AVB0" {
        return Format::Avb;
    }
    if head.len() >= 4 && &head[..4] == b"PK\x03\x04" {
        return Format::Zip;
    }
    if head.len() >= 2 && head[..2] == GZIP_MAGIC {
        return Format::TarGz;
    }
    if head.len() >= 4 && head[..4] == ZSTD_MAGIC {
        return Format::TarZst;
    }
    // ext4 superblock magic 0xEF53 sits at 1080 within the superblock.
    if head.len() >= 1082 && head[1080] == 0x53 && head[1081] == 0xEF {
        return Format::Ext4;
    }
    // erofs superblock magic at 1024 (0xE2E1F5E0 little-endian).
    if head.len() >= 1028 && head[1024..1028] == [0xE2, 0xE1, 0xF5, 0xE0] {
        return Format::Erofs;
    }
    // f2fs magic at 1024 (bytes 0x10 0x20 0xF5 0xF2).
    if head.len() >= 1028 && head[1024..1028] == [0x10, 0x20, 0xF5, 0xF2] {
        return Format::F2fs;
    }
    Format::Unknown
}

/// Parse the Android sparse header: expanded size and block count.
pub fn sparse_info(head: &[u8]) -> Option<(u64, u32)> {
    if head.len() < 28 || head[..4] != SPARSE_MAGIC {
        return None;
    }
    let blk_sz = u32::from_le_bytes(head[12..16].try_into().ok()?);
    let total_blks = u32::from_le_bytes(head[16..20].try_into().ok()?);
    Some((blk_sz as u64 * total_blks as u64, total_blks))
}

/// `boot_b.img` → `boot`; `lineage-22.1.zip` → `lineage-22.1`.
pub fn into_bare_name(file_name: &str) -> String {
    let base = file_name.rsplit(['/', '\\']).next().unwrap_or(file_name);
    let mut stem = base.to_ascii_lowercase();
    for ext in [".tar.zst", ".tar.gz", ".img", ".bin", ".zip", ".gz", ".zst"] {
        if let Some(stripped) = stem.strip_suffix(ext) {
            stem = stripped.to_string();
            break;
        }
    }
    let stem = stem
        .strip_suffix("_a")
        .or_else(|| stem.strip_suffix("_b"))
        .unwrap_or(&stem)
        .to_string();
    stem
}

/// Inspect a byte buffer that is already in memory (tests, small files).
pub fn inspect_bytes(name: &str, data: &[u8]) -> PackageFacts {
    let head = &data[..data.len().min(4096)];
    let format = detect(head);
    let mut notes = Vec::new();
    let mut partitions = Vec::new();
    let mut expanded_bytes = 0u64;
    let mut is_delta = false;

    match format {
        Format::Payload => {
            if let Ok(manifest) = payload::parse(data) {
                is_delta = manifest.is_delta();
                expanded_bytes = manifest.total_new_bytes();
                partitions = manifest
                    .partitions
                    .iter()
                    .map(|p| InnerPart::new(p.name.clone(), p.new_size))
                    .collect();
                if is_delta {
                    notes.push("增量包 · 需要设备上的原分区作为源".to_string());
                }
                notes.push(format!(
                    "manifest 列出 {} 个分区 · {:.1} GiB",
                    partitions.len(),
                    expanded_bytes as f64 / 1_073_741_824.0
                ));
            } else {
                notes.push("payload 头或 manifest 损坏".to_string());
            }
        }
        Format::Avb => {
            if let Some(avb) = AvbInfo::parse(head) {
                partitions.push(InnerPart::new(into_bare_name(name), data.len() as u64));
                expanded_bytes = data.len() as u64;
                notes.push(avb.note());
            } else {
                notes.push("vbmeta 头不完整".to_string());
            }
        }
        Format::Sparse => {
            if let Some((bytes, blks)) = sparse_info(head) {
                expanded_bytes = bytes;
                partitions.push(InnerPart::new(into_bare_name(name), bytes));
                notes.push(format!(
                    "sparse 镜像 · {blks} 个块，写入时展开到 {:.2} GiB",
                    bytes as f64 / 1_073_741_824.0
                ));
            }
        }
        Format::Zip => {
            let has_payload = find_bytes(data, b"payload.bin");
            if has_payload {
                notes.push("zip 内含 payload.bin · 安装时按 manifest 逐分区写入".to_string());
            }
            notes.push("zip 容器 · 只在安装时解出需要的条目".to_string());
            partitions.push(InnerPart::new(into_bare_name(name), data.len() as u64));
            expanded_bytes = data.len() as u64;
        }
        Format::BootImage => {
            partitions.push(InnerPart::new(into_bare_name(name), data.len() as u64));
            expanded_bytes = data.len() as u64;
            notes.push("boot 镜像 · 写入前会剥离 AVB footer（如果存在）".to_string());
        }
        Format::TarGz | Format::TarZst => {
            notes.push("rootfs 归档 · 解压到 /data/vela/rootfs，原系统不动".to_string());
        }
        Format::Ext4 | Format::Erofs | Format::F2fs => {
            partitions.push(InnerPart::new(into_bare_name(name), data.len() as u64));
            expanded_bytes = data.len() as u64;
            notes.push(format!("{} 文件系统镜像", format.label()));
        }
        Format::RawImage | Format::Unknown => {
            partitions.push(InnerPart::new(into_bare_name(name), data.len() as u64));
            expanded_bytes = data.len() as u64;
            if format == Format::Unknown {
                notes.push("未识别的格式 · 将按原始镜像写入一个分区".to_string());
            }
        }
    }

    PackageFacts {
        name: name.to_string(),
        size: data.len() as u64,
        sha256: crate::sha256::sha256_hex(data),
        format,
        is_delta,
        partitions,
        expanded_bytes,
        notes,
    }
}

/// Inspect a file on disk without loading it into memory.
pub fn inspect_path(path: &Path) -> std::io::Result<PackageFacts> {
    inspect_path_inner(path, true)
}

/// Identify a file without hashing its whole contents. Used by the install-page
/// scanner; the selected file can still be hashed later before a write.
pub fn inspect_path_quick(path: &Path) -> std::io::Result<PackageFacts> {
    inspect_path_inner(path, false)
}

fn inspect_path_inner(path: &Path, hash: bool) -> std::io::Result<PackageFacts> {
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    let display = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string_lossy().to_string());

    let mut head = vec![0u8; 4096.min(size as usize)];
    file.read_exact(&mut head)?;
    let format = detect(&head);

    // For payloads we need the manifest, which sits right after the header.
    let mut manifest: Option<PayloadManifest> = None;
    if format == Format::Payload && size >= 24 {
        file.seek(SeekFrom::Start(0))?;
        let mut header = vec![0u8; 24];
        file.read_exact(&mut header)?;
        let version = u64::from_be_bytes(header[4..12].try_into().unwrap());
        let manifest_size = u64::from_be_bytes(header[12..20].try_into().unwrap()) as usize;
        let header_len: u64 = if version >= 2 { 24 } else { 20 };
        let want = header_len + manifest_size as u64;
        if want <= size && manifest_size <= 64 * 1024 * 1024 {
            file.seek(SeekFrom::Start(0))?;
            let mut buf = vec![0u8; want as usize];
            file.read_exact(&mut buf)?;
            manifest = payload::parse(&buf).ok();
        }
    }

    let sha256 = if hash {
        // Streaming hash over the whole file.
        file.seek(SeekFrom::Start(0))?;
        let mut hasher = Sha256::new();
        let mut chunk = vec![0u8; 64 * 1024];
        loop {
            let n = file.read(&mut chunk)?;
            if n == 0 {
                break;
            }
            hasher.update(&chunk[..n]);
        }
        hasher.finish_hex()
    } else {
        String::new()
    };

    let mut facts = inspect_bytes(&display, &head);
    facts.size = size;
    facts.sha256 = sha256;
    facts.format = format;

    // `inspect_bytes` only saw the 4 KiB head, so its partition rows are the
    // head's length. Everything except a payload writes exactly one partition
    // whose size is the file's (sparse keeps its expanded size from the header).
    if format != Format::Payload {
        facts.partitions = vec![InnerPart::new(into_bare_name(&display), size)];
        if format != Format::Sparse {
            facts.expanded_bytes = size;
        }
    }

    if let Some(m) = manifest {
        facts.is_delta = m.is_delta();
        facts.expanded_bytes = m.total_new_bytes();
        facts.partitions = m
            .partitions
            .iter()
            .map(|p| InnerPart::new(p.name.clone(), p.new_size))
            .collect();
        facts.notes.retain(|n| !n.starts_with("payload 头"));
        facts.notes.push(format!(
            "manifest 列出 {} 个分区 · {:.1} GiB",
            facts.partitions.len(),
            facts.expanded_bytes as f64 / 1_073_741_824.0
        ));
        if facts.is_delta {
            facts
                .notes
                .push("增量包 · 需要设备上的原分区作为源".to_string());
        }
    }
    Ok(facts)
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::payload::fixtures;

    #[test]
    fn names_lose_extension_and_slot() {
        assert_eq!(into_bare_name("boot_b.img"), "boot");
        assert_eq!(into_bare_name("C:\\x\\init_boot_a.img"), "init_boot");
        assert_eq!(into_bare_name("lineage-22.1.zip"), "lineage-22.1");
        assert_eq!(
            into_bare_name("debian-trixie-arm64.tar.zst"),
            "debian-trixie-arm64"
        );
        assert_eq!(into_bare_name("super.img"), "super");
    }

    #[test]
    fn sparse_header_expands() {
        let mut head = vec![0u8; 28];
        head[..4].copy_from_slice(&SPARSE_MAGIC);
        head[12..16].copy_from_slice(&4096u32.to_le_bytes());
        head[16..20].copy_from_slice(&1000u32.to_le_bytes());
        let (bytes, blks) = sparse_info(&head).unwrap();
        assert_eq!(bytes, 4_096_000);
        assert_eq!(blks, 1000);
    }

    #[test]
    fn detects_payload_and_reads_manifest() {
        let m = fixtures::manifest(&[("boot", Some(1024), false), ("system", Some(4096), false)]);
        let bin = fixtures::payload(2, &m);
        let facts = inspect_bytes("oTA.zip", &bin);
        assert_eq!(facts.format, Format::Payload);
        assert_eq!(facts.partitions.len(), 2);
        assert_eq!(facts.partition("system").unwrap().bytes, 4096);
        assert_eq!(facts.expanded_bytes, 5120);
        assert!(!facts.is_delta);
        assert_eq!(facts.sha256.len(), 64);
    }

    #[test]
    fn zip_notes_payload_inside() {
        let mut zip = b"PK\x03\x04".to_vec();
        zip.extend_from_slice(&[0u8; 64]);
        zip.extend_from_slice(b"payload.bin");
        zip.extend_from_slice(&[0u8; 64]);
        let facts = inspect_bytes("rom.zip", &zip);
        assert_eq!(facts.format, Format::Zip);
        assert!(facts.notes.iter().any(|n| n.contains("payload.bin")));
    }

    #[test]
    fn unknown_is_treated_as_raw() {
        let facts = inspect_bytes("vendor_boot_b.img", &[0u8; 4096]);
        assert_eq!(facts.format, Format::Unknown);
        assert_eq!(facts.partitions[0].name, "vendor_boot");
        assert_eq!(facts.partitions[0].bytes, 4096);
    }

    #[test]
    fn boot_image_magic_wins_over_size() {
        let mut data = b"ANDROID!".to_vec();
        data.extend_from_slice(&[0u8; 4000]);
        let facts = inspect_bytes("boot_a.img", &data);
        assert_eq!(facts.format, Format::BootImage);
        assert_eq!(facts.partitions[0].name, "boot");
    }

    #[test]
    fn detects_erofs_magic_at_1024() {
        let mut head = vec![0u8; 1028];
        head[1024..1028].copy_from_slice(&[0xE2, 0xE1, 0xF5, 0xE0]);
        assert_eq!(detect(&head), Format::Erofs);
    }

    #[test]
    fn quick_inspect_skips_the_hash_but_keeps_the_identity() {
        let dir = Path::new("target/test-tmp/package-scan");
        std::fs::create_dir_all(dir).unwrap();
        let path = dir.join("boot_a.img");
        let mut data = b"ANDROID!".to_vec();
        data.extend_from_slice(&[7u8; 4092]);
        std::fs::write(&path, &data).unwrap();

        let quick = inspect_path_quick(&path).unwrap();
        let full = inspect_path(&path).unwrap();
        assert_eq!(quick.format, Format::BootImage);
        assert_eq!(quick.partitions[0].name, "boot");
        assert_eq!(quick.size, data.len() as u64);
        assert!(quick.sha256.is_empty());
        assert_eq!(full.sha256.len(), 64);
        std::fs::remove_file(path).ok();
    }
}
