//! `payload.bin` — the Android OTA / full-package format.
//!
//! Header layout (all big-endian):
//!
//! ```text
//! "CrAU" | version:u64 | manifest_size:u64 | [metadata_signature_size:u32]
//!        | manifest: bytes (protobuf DeltaArchiveManifest) | metadata sig | data blobs
//! ```
//!
//! We only decode the manifest, which is enough to know *what* the package will
//! write and *how many bytes* each partition needs.

use vela_io::BlockDevice;

use crate::proto;

pub const MAGIC: &[u8; 4] = b"CrAU";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PayloadOp {
    /// `InstallOperation.type`: 0 = REPLACE, 6 = ZERO, everything else needs a
    /// source image and is refused rather than guessed.
    pub kind: u32,
    /// Offset of the op's data inside the payload's data blob.
    pub data_offset: u64,
    pub data_length: u64,
    /// Byte offset inside the partition this op writes to.
    pub dst_offset: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PayloadPartition {
    pub name: String,
    /// Bytes the partition will occupy after the update (`0` when the manifest
    /// only carries an incremental op list).
    pub new_size: u64,
    /// The package ships a source hash for this partition → it is a delta.
    pub incremental: bool,
    pub ops: Vec<PayloadOp>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PayloadManifest {
    pub version: u64,
    pub manifest_bytes: usize,
    /// Where the data blob starts: after the header, the manifest and (for
    /// version 2 payloads) the metadata signature.
    pub data_start: usize,
    pub partitions: Vec<PayloadPartition>,
}

impl PayloadManifest {
    pub fn is_delta(&self) -> bool {
        self.partitions.iter().any(|p| p.incremental)
    }

    pub fn total_new_bytes(&self) -> u64 {
        self.partitions.iter().map(|p| p.new_size).sum()
    }

    pub fn partition(&self, name: &str) -> Option<&PayloadPartition> {
        self.partitions.iter().find(|p| p.name == name)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PayloadError {
    TooShort,
    NotAPayload,
    TruncatedManifest,
    NoSuchPartition(String),
}

impl std::fmt::Display for PayloadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PayloadError::TooShort => f.write_str("file is shorter than a payload header"),
            PayloadError::NotAPayload => f.write_str("magic is not CrAU"),
            PayloadError::TruncatedManifest => {
                f.write_str("manifest runs past the end of the file")
            }
            PayloadError::NoSuchPartition(name) => {
                write!(f, "payload has no partition `{name}`")
            }
        }
    }
}

impl std::error::Error for PayloadError {}

fn be_u64(buf: &[u8], at: usize) -> Option<u64> {
    let slice = buf.get(at..at + 8)?;
    let mut arr = [0u8; 8];
    arr.copy_from_slice(slice);
    Some(u64::from_be_bytes(arr))
}

/// Parse the header and manifest of a `payload.bin`.
/// The same manifest, read from a device: only the header and the manifest
/// itself reach memory, never the data blob.
pub fn parse_from(source: &mut dyn vela_io::BlockDevice) -> Result<PayloadManifest, PayloadError> {
    let size = source.size();
    if size < 20 {
        return Err(PayloadError::TooShort);
    }
    let mut head = [0u8; 24];
    source
        .read_at(0, &mut head[..20])
        .map_err(|_| PayloadError::TooShort)?;
    if &head[..4] != MAGIC {
        return Err(PayloadError::NotAPayload);
    }
    let version = be_u64(&head, 4).ok_or(PayloadError::TooShort)?;
    let manifest_size = be_u64(&head, 12).ok_or(PayloadError::TooShort)? as usize;
    let header_len: usize = if version >= 2 { 24 } else { 20 };
    if header_len == 24 {
        source
            .read_at(20, &mut head[20..24])
            .map_err(|_| PayloadError::TooShort)?;
    }
    let end = header_len
        .checked_add(manifest_size)
        .ok_or(PayloadError::TruncatedManifest)?;
    if end as u64 > size {
        return Err(PayloadError::TruncatedManifest);
    }
    let mut buf = vec![0u8; end];
    source
        .read_at(0, &mut buf)
        .map_err(|_| PayloadError::TruncatedManifest)?;
    parse(&buf)
}

pub fn parse(data: &[u8]) -> Result<PayloadManifest, PayloadError> {
    if data.len() < 20 {
        return Err(PayloadError::TooShort);
    }
    if &data[..4] != MAGIC {
        return Err(PayloadError::NotAPayload);
    }
    let version = be_u64(data, 4).ok_or(PayloadError::TooShort)?;
    let manifest_size = be_u64(data, 12).ok_or(PayloadError::TooShort)? as usize;
    let header_len = if version >= 2 { 24 } else { 20 };
    if data.len() < header_len {
        return Err(PayloadError::TooShort);
    }
    let end = header_len
        .checked_add(manifest_size)
        .ok_or(PayloadError::TruncatedManifest)?;
    if end > data.len() {
        return Err(PayloadError::TruncatedManifest);
    }
    let manifest = &data[header_len..end];
    // version 2 payloads carry the metadata signature between the manifest and
    // the data blob; ops' data_offset is relative to the blob, not the file.
    let meta_sig = if version >= 2 {
        u32::from_be_bytes(
            data.get(20..24)
                .and_then(|s| s.try_into().ok())
                .ok_or(PayloadError::TooShort)?,
        ) as usize
    } else {
        0
    };
    let data_start = end
        .checked_add(meta_sig)
        .ok_or(PayloadError::TruncatedManifest)?;
    Ok(PayloadManifest {
        version,
        manifest_bytes: manifest_size,
        data_start,
        partitions: parse_manifest(manifest),
    })
}

/// DeltaArchiveManifest: field 13 is a repeated PartitionUpdate.
fn parse_manifest(buf: &[u8]) -> Vec<PayloadPartition> {
    let mut out = Vec::new();
    proto::walk(buf, |f| {
        if f.number == 13 && f.wire == 2 {
            if let Some(part) = parse_partition_update(f.bytes) {
                out.push(part);
            }
        }
    });
    out
}

/// PartitionUpdate (AOSP `update_metadata.proto`): 1 = partition_name,
/// 7 = old_partition_info (only for delta payloads), 8 = new_partition_info,
/// 9 = repeated InstallOperation.
fn parse_partition_update(buf: &[u8]) -> Option<PayloadPartition> {
    let mut name = String::new();
    let mut new_size = 0u64;
    let mut incremental = false;
    let mut ops: Vec<PayloadOp> = Vec::new();
    proto::walk(buf, |f| match (f.number, f.wire) {
        (1, 2) => {
            if let Some(s) = proto::as_str(f.bytes) {
                name = s.to_string();
            }
        }
        (7, 2) => incremental = true,
        (8, 2) => {
            proto::walk(f.bytes, |info| {
                if info.number == 1 && info.wire == 0 {
                    new_size = info.varint;
                }
            });
        }
        (9, 2) => {
            if let Some(op) = parse_op(f.bytes) {
                ops.push(op);
            }
        }
        _ => {}
    });
    if name.is_empty() {
        return None;
    }
    Some(PayloadPartition {
        name,
        new_size,
        incremental,
        ops,
    })
}

/// InstallOperation: 1 = type, 2 = data_offset, 3 = data_length,
/// 6 = dst_extents (Extent: 1 = start, 2 = len). All offsets are relative to
/// the payload's data blob, not to the file.
fn parse_op(buf: &[u8]) -> Option<PayloadOp> {
    let mut kind = 0u32;
    let mut has_kind = false;
    let mut data_offset = 0u64;
    let mut data_length = 0u64;
    let mut dst_offset = 0u64;
    proto::walk(buf, |f| match (f.number, f.wire) {
        (1, 0) => {
            kind = f.varint as u32;
            has_kind = true;
        }
        (2, 0) => data_offset = f.varint,
        (3, 0) => data_length = f.varint,
        (6, 2) => {
            // only the first extent matters for ordering; a partition written
            // in several extents still arrives in op order
            proto::walk(f.bytes, |e| {
                if e.number == 1 && e.wire == 0 && dst_offset == 0 {
                    dst_offset = e.varint;
                }
            });
        }
        _ => {}
    });
    if !has_kind {
        return None;
    }
    Some(PayloadOp {
        kind,
        data_offset,
        data_length,
        dst_offset,
    })
}

// ---------------------------------------------------------------------------
// streaming the real bytes
// ---------------------------------------------------------------------------

/// Where a payload's bytes come from: memory, or a device that is read as it
/// goes. A 6 GiB package must never be pulled into RAM to be written.
pub enum Source<'a> {
    Slice(vela_io::SliceDisk<'a>),
    Device(&'a mut dyn vela_io::BlockDevice),
}

impl<'a> Source<'a> {
    pub fn from_bytes(bytes: &'a [u8]) -> Self {
        Self::Slice(vela_io::SliceDisk::new(bytes))
    }

    pub fn from_device(device: &'a mut dyn vela_io::BlockDevice) -> Self {
        Self::Device(device)
    }

    pub fn len(&self) -> u64 {
        match self {
            Self::Slice(s) => s.size(),
            Self::Device(d) => d.size(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn device(&mut self) -> &mut dyn vela_io::BlockDevice {
        match self {
            Self::Slice(s) => s,
            Self::Device(d) => &mut **d,
        }
    }
}

/// One partition's walk through the ops, without the bytes behind it.
///
/// Only whole-image ops are handled: `REPLACE` (0) copies from the blob and
/// `ZERO` (6) yields zeroes. Everything else (BSDIFF, SOURCE_COPY, …) needs the
/// old image and is refused instead of approximated.
#[derive(Clone, Debug)]
pub struct PayloadCursor {
    data_start: u64,
    ops: Vec<PayloadOp>,
    op: usize,
    pos: u64,
    zeros_left: u64,
}

impl PayloadCursor {
    pub fn new(manifest: &PayloadManifest, part: &str) -> Result<Self, PayloadError> {
        let entry = manifest
            .partition(part)
            .ok_or_else(|| PayloadError::NoSuchPartition(part.to_string()))?;
        Ok(Self {
            data_start: manifest.data_start as u64,
            ops: entry.ops.clone(),
            op: 0,
            pos: 0,
            zeros_left: 0,
        })
    }

    /// Ops this cursor still has to walk. Cheap way for the CLI to say how many
    /// pieces a partition arrives in.
    pub fn ops(&self) -> usize {
        self.ops.len()
    }

    fn error(msg: &str) -> std::io::Error {
        std::io::Error::new(std::io::ErrorKind::InvalidData, msg.to_string())
    }

    /// Fill `buf` from `source`, whose length bounds the whole payload.
    pub fn read_from(
        &mut self,
        source: &mut dyn vela_io::BlockDevice,
        file_len: u64,
        buf: &mut [u8],
    ) -> std::io::Result<usize> {
        let mut filled = 0usize;
        while filled < buf.len() {
            if self.zeros_left > 0 {
                let n = (self.zeros_left as usize).min(buf.len() - filled);
                buf[filled..filled + n].fill(0);
                filled += n;
                self.zeros_left -= n as u64;
                continue;
            }
            let Some(op) = self.ops.get(self.op).copied() else {
                break;
            };
            match op.kind {
                0 => {
                    let start = self.data_start + op.data_offset + self.pos;
                    let end = self.data_start + op.data_offset + op.data_length;
                    if start > end || end > file_len {
                        return Err(Self::error("op data runs past the end of the payload"));
                    }
                    let have = end - start;
                    let n = (have as usize).min(buf.len() - filled);
                    source.read_at(start, &mut buf[filled..filled + n])?;
                    filled += n;
                    self.pos += n as u64;
                    if self.pos >= op.data_length {
                        self.op += 1;
                        self.pos = 0;
                    }
                }
                6 => {
                    self.zeros_left = op.data_length;
                    self.op += 1;
                }
                other => {
                    return Err(Self::error(&format!(
                        "op {} has type {other}: it needs the old image, and this build only writes whole-image ops",
                        self.op + 1
                    )));
                }
            }
        }
        Ok(filled)
    }
}

/// Serves one partition's bytes out of a payload's data blob, op by op.
pub struct PayloadReader<'a> {
    source: Source<'a>,
    cursor: PayloadCursor,
}

impl<'a> PayloadReader<'a> {
    pub fn new(
        file: &'a [u8],
        manifest: &PayloadManifest,
        part: &str,
    ) -> Result<Self, PayloadError> {
        Ok(Self {
            source: Source::from_bytes(file),
            cursor: PayloadCursor::new(manifest, part)?,
        })
    }

    pub fn from_device(
        source: &'a mut dyn vela_io::BlockDevice,
        manifest: &PayloadManifest,
        part: &str,
    ) -> Result<Self, PayloadError> {
        Ok(Self {
            source: Source::from_device(source),
            cursor: PayloadCursor::new(manifest, part)?,
        })
    }

    pub fn ops(&self) -> usize {
        self.cursor.ops()
    }
}

impl std::io::Read for PayloadReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let len = self.source.len();
        let device = self.source.device();
        self.cursor.read_from(device, len, buf)
    }
}

// ---------------------------------------------------------------------------
// test helpers: build a payload without protobuf codegen
// ---------------------------------------------------------------------------

/// Builders for tests and for `vela demo`: a payload needs no protobuf codegen.
pub mod fixtures {
    use super::*;

    pub fn varint(mut value: u64) -> Vec<u8> {
        let mut out = Vec::new();
        loop {
            let mut byte = (value & 0x7f) as u8;
            value >>= 7;
            if value != 0 {
                byte |= 0x80;
            }
            out.push(byte);
            if value == 0 {
                break;
            }
        }
        out
    }

    pub fn field_varint(number: u64, value: u64) -> Vec<u8> {
        let mut out = varint(number << 3);
        out.extend(varint(value));
        out
    }

    pub fn field_bytes(number: u64, payload: &[u8]) -> Vec<u8> {
        let mut out = varint((number << 3) | 2);
        out.extend(varint(payload.len() as u64));
        out.extend_from_slice(payload);
        out
    }

    /// A PartitionUpdate with a name and (optionally) a new size.
    /// Field numbers follow `update_metadata.proto`: 7 = old info (delta),
    /// 8 = new info, 9 = operations.
    pub fn partition_update(name: &str, new_size: Option<u64>, delta: bool) -> Vec<u8> {
        let mut msg = field_bytes(1, name.as_bytes());
        if delta {
            // an empty old_partition_info is enough to mark a delta package
            msg.extend(field_bytes(7, &field_varint(1, 4096)));
        }
        if let Some(size) = new_size {
            msg.extend(field_bytes(8, &field_varint(1, size)));
        }
        msg
    }

    /// One InstallOperation: `kind` 0 = REPLACE (data lives in the blob),
    /// 6 = ZERO (no data). `data` is appended by [`payload_with_data`].
    pub fn op(kind: u32, dst_offset: u64, data_offset: u64, data_length: u64) -> Vec<u8> {
        let mut msg = field_varint(1, kind as u64);
        if data_length > 0 {
            msg.extend(field_varint(2, data_offset));
            msg.extend(field_varint(3, data_length));
        }
        let mut extent = field_varint(1, dst_offset);
        extent.extend(field_varint(2, data_length));
        msg.extend(field_bytes(6, &extent));
        msg
    }

    /// A PartitionUpdate that also carries operations.
    pub fn partition_update_with_ops(
        name: &str,
        new_size: Option<u64>,
        ops: &[Vec<u8>],
    ) -> Vec<u8> {
        let mut msg = field_bytes(1, name.as_bytes());
        if let Some(size) = new_size {
            msg.extend(field_bytes(8, &field_varint(1, size)));
        }
        for o in ops {
            msg.extend(field_bytes(9, o));
        }
        msg
    }

    /// Wrap manifests into a full `payload.bin` with a signature blob after it.
    pub fn payload(version: u64, manifest: &[u8]) -> Vec<u8> {
        payload_with_data(version, manifest, &[])
    }

    /// Same, then the data blob the ops' offsets point into.
    pub fn payload_with_data(version: u64, manifest: &[u8], data: &[u8]) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        out.extend(version.to_be_bytes());
        out.extend((manifest.len() as u64).to_be_bytes());
        if version >= 2 {
            out.extend(64u32.to_be_bytes()); // metadata signature size
        }
        out.extend_from_slice(manifest);
        if version >= 2 {
            out.extend_from_slice(&[0u8; 64]); // metadata signature
        }
        out.extend_from_slice(data);
        out
    }

    pub fn manifest(parts: &[(&str, Option<u64>, bool)]) -> Vec<u8> {
        let mut msg = Vec::new();
        for (name, size, delta) in parts {
            msg.extend(field_bytes(13, &partition_update(name, *size, *delta)));
        }
        msg
    }
}

#[cfg(test)]
mod tests {
    use super::fixtures::*;
    use super::*;

    #[test]
    fn parses_full_package() {
        let m = manifest(&[
            ("boot", Some(100_663_296), false),
            ("system", Some(3_221_225_472), false),
            ("vendor", Some(1_073_741_824), false),
        ]);
        let bin = payload(2, &m);
        let parsed = parse(&bin).expect("parses");
        assert_eq!(parsed.version, 2);
        assert_eq!(parsed.partitions.len(), 3);
        assert_eq!(parsed.partition("system").unwrap().new_size, 3_221_225_472);
        assert_eq!(
            parsed.total_new_bytes(),
            100_663_296 + 3_221_225_472 + 1_073_741_824
        );
        assert!(!parsed.is_delta());
    }

    #[test]
    fn detects_delta() {
        let m = manifest(&[("system", Some(1), true)]);
        let parsed = parse(&payload(2, &m)).unwrap();
        assert!(parsed.is_delta());
    }

    #[test]
    fn rejects_wrong_magic() {
        assert_eq!(
            parse(b"NOPE123456789012345678").unwrap_err(),
            PayloadError::NotAPayload
        );
        assert_eq!(parse(b"CrAU").unwrap_err(), PayloadError::TooShort);
    }

    #[test]
    fn rejects_truncated_manifest() {
        let m = manifest(&[("boot", Some(1), false)]);
        let mut bin = payload(2, &m);
        bin.truncate(30);
        assert_eq!(parse(&bin).unwrap_err(), PayloadError::TruncatedManifest);
    }

    /// Build a one-partition payload whose ops point into `data`.
    fn payload_with_ops(ops: &[Vec<u8>], data: &[u8]) -> (Vec<u8>, PayloadManifest) {
        let part = partition_update_with_ops("boot", Some(data.len() as u64), ops);
        let m = field_bytes(13, &part);
        let bin = payload_with_data(2, &m, data);
        let parsed = parse(&bin).unwrap();
        (bin, parsed)
    }

    #[test]
    fn reads_replace_ops_in_order() {
        let ops = vec![op(0, 0, 0, 4), op(0, 4, 4, 2)];
        let (bin, m) = payload_with_ops(&ops, b"AAAABB");
        let mut r = PayloadReader::new(&bin, &m, "boot").unwrap();
        let mut out = Vec::new();
        std::io::Read::read_to_end(&mut r, &mut out).unwrap();
        assert_eq!(out, b"AAAABB");
    }

    #[test]
    fn zero_ops_need_no_data() {
        let ops = vec![op(0, 0, 0, 2), op(6, 2, 0, 3)];
        let (bin, m) = payload_with_ops(&ops, b"XY");
        let mut r = PayloadReader::new(&bin, &m, "boot").unwrap();
        let mut out = Vec::new();
        std::io::Read::read_to_end(&mut r, &mut out).unwrap();
        assert_eq!(out, b"XY\0\0\0");
    }

    #[test]
    fn ops_that_need_the_old_image_are_refused() {
        // 3 = BSDIFF: it patches the old bytes, so there is nothing to write
        // from a full package.
        let (bin, m) = payload_with_ops(&[op(3, 0, 0, 0)], b"");
        let mut r = PayloadReader::new(&bin, &m, "boot").unwrap();
        let mut out = [0u8; 8];
        let err = std::io::Read::read(&mut r, &mut out).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
        assert!(err.to_string().contains("type 3"), "{err}");
    }

    #[test]
    fn data_blob_starts_after_header_manifest_and_metadata_signature() {
        let (bin, m) = payload_with_ops(&[op(0, 0, 0, 1)], b"Z");
        assert_eq!(m.data_start, 24 + m.manifest_bytes + 64);
        assert_eq!(&bin[m.data_start..m.data_start + 1], b"Z");
    }

    #[test]
    fn unknown_partition_is_an_error() {
        let (bin, m) = payload_with_ops(&[], b"");
        match PayloadReader::new(&bin, &m, "system") {
            Err(PayloadError::NoSuchPartition(name)) => assert_eq!(name, "system"),
            Err(other) => panic!("wrong error: {other}"),
            Ok(_) => panic!("system is not in this payload"),
        }
    }
}
