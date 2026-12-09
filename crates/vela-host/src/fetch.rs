//! Resumable, verifiable downloads — the half of "update from the network" that
//! can be written and tested without a phone and without a network.
//!
//! The split is deliberate:
//!
//! * [`FetchPlan`] is pure arithmetic (chunking, resume offset, verification);
//! * [`Transport`] is the only thing that talks to the outside world, and the
//!   desktop implementation is just `curl -L --range`;
//! * [`fetch_to`] drives them and reports progress, but writes nothing it has
//!   not verified.
//!
//! A recovery image cannot afford "download and hope", so a file only lands at
//! its final name after the SHA-256 matches. Bytes go to `<dest>.part` first.

use std::io::{self, Read, Write};
use std::path::Path;

use crate::sha256::Sha256;

/// How many bytes one request asks for. Big enough that a 6 GiB OTA is ~100
/// requests, small enough that a dropped connection costs little.
pub const CHUNK: u64 = 64 * 1024 * 1024;

/// What to download and how to check it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FetchPlan {
    pub url: String,
    /// Expected total size in bytes, when the manifest knows it.
    pub size: Option<u64>,
    /// Lowercase hex SHA-256 of the whole file, when the manifest knows it.
    pub sha256: Option<String>,
    /// Bytes already on disk (a previous attempt); the download resumes here.
    pub resume_from: u64,
    /// `(start, end)` pairs, inclusive, that still need to come down.
    pub ranges: Vec<(u64, u64)>,
}

impl FetchPlan {
    /// Plan a fetch. `have` is how many bytes of `<dest>.part` already exist.
    pub fn new(url: &str, size: Option<u64>, sha256: Option<&str>, have: u64) -> Self {
        let ranges = match size {
            Some(total) if total > have => chunk_ranges(have, total),
            // without a known size there is nothing to chunk: one open request
            _ => Vec::new(),
        };
        Self {
            url: url.to_string(),
            size,
            sha256: sha256.map(|s| s.trim().to_ascii_lowercase()),
            resume_from: have,
            ranges,
        }
    }

    /// Bytes still to transfer.
    pub fn remaining(&self) -> u64 {
        self.size
            .map(|s| s.saturating_sub(self.resume_from))
            .unwrap_or(0)
    }

    pub fn is_complete(&self) -> bool {
        matches!(self.size, Some(s) if self.resume_from >= s)
    }

    /// The part file this plan writes into.
    pub fn part_path(dest: &Path) -> std::path::PathBuf {
        let mut s = dest.as_os_str().to_owned();
        s.push(".part");
        std::path::PathBuf::from(s)
    }
}

fn chunk_ranges(from: u64, total: u64) -> Vec<(u64, u64)> {
    let mut out = Vec::new();
    let mut at = from;
    while at < total {
        let end = (at + CHUNK - 1).min(total - 1);
        out.push((at, end));
        at = end + 1;
    }
    out
}

/// Where bytes come from. Behind a trait so tests never touch the network.
pub trait Transport {
    /// Fetch `[start, end]` inclusive of `url`.
    fn get_range(&self, url: &str, start: u64, end: u64) -> io::Result<Vec<u8>>;
}

/// Desktop transport: shell out to `curl`, which is present on Windows 10+ and
/// on every build machine. No TLS library is linked into Vela because of it.
pub struct CurlTransport;

impl Transport for CurlTransport {
    fn get_range(&self, url: &str, start: u64, end: u64) -> io::Result<Vec<u8>> {
        let out = std::process::Command::new("curl")
            .args([
                "-sSfL",
                "--retry",
                "3",
                "--retry-delay",
                "1",
                "--range",
                &format!("{start}-{end}"),
                url,
            ])
            .output()?;
        if !out.status.success() {
            let msg = String::from_utf8_lossy(&out.stderr);
            return Err(io::Error::other(format!("curl failed: {}", msg.trim())));
        }
        Ok(out.stdout)
    }
}

/// Verifies a finished part file against the plan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verified {
    /// Size and (when known) hash match.
    Ok { bytes: u64, sha256: String },
    /// The bytes are there but do not hash to what the manifest said.
    HashMismatch { want: String, got: String },
    /// Fewer bytes than the manifest promised.
    Short { want: u64, got: u64 },
}

/// Progress callback: bytes written so far, total if known.
pub type Progress<'a> = &'a mut dyn FnMut(u64, Option<u64>);

/// Download into `<dest>.part`, resuming whatever is already there, then verify
/// and only then rename to `dest`.
pub fn fetch_to<T: Transport>(
    plan: &FetchPlan,
    dest: &Path,
    transport: &T,
    progress: Progress<'_>,
) -> io::Result<Verified> {
    let part = FetchPlan::part_path(dest);
    if let Some(parent) = dest.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }

    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(plan.resume_from > 0)
        .truncate(plan.resume_from == 0)
        .write(true)
        .open(&part)?;

    let mut written = plan.resume_from;
    progress(written, plan.size);
    for (start, end) in &plan.ranges {
        let bytes = transport.get_range(&plan.url, *start, *end)?;
        // a server that ignores Range answers with the whole file; refusing is
        // better than writing the wrong bytes at the wrong offset
        let want = end - start + 1;
        if bytes.len() as u64 != want {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "expected {want} bytes for {start}-{end}, got {}",
                    bytes.len()
                ),
            ));
        }
        file.write_all(&bytes)?;
        written += bytes.len() as u64;
        progress(written, plan.size);
    }
    file.flush()?;
    drop(file);

    let verified = verify(&part, plan.size, plan.sha256.as_deref())?;
    if matches!(verified, Verified::Ok { .. }) {
        std::fs::rename(&part, dest)?;
    }
    Ok(verified)
}

/// Hash and size check for a file already on disk.
pub fn verify(path: &Path, size: Option<u64>, sha256: Option<&str>) -> io::Result<Verified> {
    let file = std::fs::File::open(path)?;
    let got_len = file.metadata()?.len();
    if let Some(want) = size {
        if got_len != want {
            return Ok(Verified::Short { want, got: got_len });
        }
    }
    // hashed in pieces: a 6 GiB image must not be pulled into memory to be
    // checked
    let mut reader = io::BufReader::new(file);
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 128 * 1024];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let got = hasher.finish_hex();
    match sha256 {
        Some(want) if !want.eq_ignore_ascii_case(&got) => Ok(Verified::HashMismatch {
            want: want.to_ascii_lowercase(),
            got,
        }),
        _ => Ok(Verified::Ok {
            bytes: got_len,
            sha256: got,
        }),
    }
}

/// How a streamed download ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FetchOutcome {
    /// Everything arrived and was checked.
    Verified(Verified),
    /// The caller asked it to stop; `have` bytes are in the `.part` file.
    Stopped { have: u64 },
}

/// A transport that streams a range instead of returning it whole: a phone has
/// no room for a 64 MiB buffer per chunk.
pub trait StreamTransport {
    /// Open `[start, end]` inclusive; `end: None` means "to the end of the file".
    fn open(&self, url: &str, start: u64, end: Option<u64>) -> io::Result<Box<dyn io::Read>>;
}

/// The streaming driver: same promises as [`fetch_to`] (bytes go to `.part`,
/// the final name only after the hash matches), plus it can be told to stop
/// between reads and it copes with a size nobody knows yet.
pub fn fetch_stream<T: StreamTransport>(
    plan: &FetchPlan,
    dest: &Path,
    transport: &T,
    progress: Progress<'_>,
    stop: &mut dyn FnMut() -> bool,
) -> io::Result<FetchOutcome> {
    let part = FetchPlan::part_path(dest);
    if let Some(parent) = dest.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }

    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(plan.resume_from > 0)
        .truncate(plan.resume_from == 0)
        .write(true)
        .open(&part)?;

    let mut written = plan.resume_from;
    progress(written, plan.size);

    // a known size is fetched in chunks; an unknown one is one open request
    let requests: Vec<(u64, Option<u64>)> = match plan.size {
        Some(_) => plan.ranges.iter().map(|(s, e)| (*s, Some(*e))).collect(),
        None => vec![(plan.resume_from, None)],
    };

    let mut buf = vec![0u8; 128 * 1024];
    for (start, end) in requests {
        if stop() {
            return Ok(FetchOutcome::Stopped { have: written });
        }
        let mut reader = transport.open(&plan.url, start, end)?;
        let want = end.map(|e| e - start + 1);
        let mut got = 0u64;
        loop {
            if stop() {
                return Ok(FetchOutcome::Stopped {
                    have: written + got,
                });
            }
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            got += n as u64;
            // a server that ignores Range answers with the whole file;
            // refusing is better than writing the wrong bytes
            if let Some(want) = want {
                if got > want {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!(
                            "server sent more than the {want} bytes asked for from offset {start}"
                        ),
                    ));
                }
            }
            file.write_all(&buf[..n])?;
            progress(written + got, plan.size);
        }
        if let Some(want) = want {
            if got != want {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("expected {want} bytes from offset {start}, got {got}"),
                ));
            }
        }
        written += got;
    }

    file.flush()?;
    drop(file);

    let verified = verify(&part, plan.size, plan.sha256.as_deref())?;
    if matches!(verified, Verified::Ok { .. }) {
        std::fs::rename(&part, dest)?;
    }
    Ok(FetchOutcome::Verified(verified))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sha256::sha256_hex;
    use std::cell::RefCell;

    /// Serves a fixed buffer, honouring nothing but the requested range.
    struct Memory {
        data: Vec<u8>,
        asked: RefCell<Vec<(u64, u64)>>,
    }

    impl Memory {
        fn new(data: Vec<u8>) -> Self {
            Self {
                data,
                asked: RefCell::new(Vec::new()),
            }
        }
    }

    impl Transport for Memory {
        fn get_range(&self, _url: &str, start: u64, end: u64) -> io::Result<Vec<u8>> {
            self.asked.borrow_mut().push((start, end));
            let end = end.min(self.data.len() as u64 - 1);
            Ok(self.data[start as usize..=end as usize].to_vec())
        }
    }

    fn dir() -> std::path::PathBuf {
        // inside the workspace, because a test run may be sandboxed away from
        // the system temp directory
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-tmp")
            .join(format!("fetch-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&p);
        p
    }

    #[test]
    fn ranges_chunk_a_small_file_once() {
        let p = FetchPlan::new("u", Some(1000), None, 0);
        assert_eq!(p.ranges, vec![(0, 999)]);
        assert_eq!(p.remaining(), 1000);
        assert!(!p.is_complete());
    }

    #[test]
    fn ranges_resume_from_existing_bytes() {
        let p = FetchPlan::new("u", Some(CHUNK + 10), None, 100);
        // chunks are measured from the resume offset, so the tail is one request
        assert_eq!(p.ranges, vec![(100, CHUNK + 9)]);
        assert_eq!(p.remaining(), CHUNK + 10 - 100);
    }

    #[test]
    fn a_complete_plan_asks_for_nothing() {
        let p = FetchPlan::new("u", Some(10), None, 10);
        assert!(p.is_complete());
        assert!(p.ranges.is_empty());
        assert_eq!(p.remaining(), 0);
    }

    #[test]
    fn unknown_size_means_one_open_request() {
        let p = FetchPlan::new("u", None, None, 0);
        assert!(p.ranges.is_empty());
        assert!(!p.is_complete());
        assert_eq!(p.remaining(), 0);
    }

    #[test]
    fn downloads_and_renames_only_after_verifying() {
        let data = b"vela plan fixture".to_vec();
        let want = sha256_hex(&data);
        let dest = dir().join("ok.bin");
        let _ = std::fs::remove_file(&dest);
        let plan = FetchPlan::new("mem", Some(data.len() as u64), Some(&want), 0);
        let mem = Memory::new(data.clone());
        let mut seen = Vec::new();
        let mut cb = |written: u64, total: Option<u64>| seen.push((written, total));
        let out = fetch_to(&plan, &dest, &mem, &mut cb).unwrap();
        assert!(matches!(out, Verified::Ok { .. }));
        assert!(dest.exists());
        assert!(!FetchPlan::part_path(&dest).exists());
        assert_eq!(std::fs::read(&dest).unwrap(), data);
        assert_eq!(seen.last().unwrap().0, data.len() as u64);
    }

    #[test]
    fn a_bad_hash_leaves_the_part_file_behind() {
        let data = b"tampered".to_vec();
        let dest = dir().join("bad.bin");
        let _ = std::fs::remove_file(&dest);
        let _ = std::fs::remove_file(FetchPlan::part_path(&dest));
        let plan = FetchPlan::new("mem", Some(data.len() as u64), Some(&"00".repeat(32)), 0);
        let mem = Memory::new(data.clone());
        let mut cb = |_: u64, _: Option<u64>| {};
        let out = fetch_to(&plan, &dest, &mem, &mut cb).unwrap();
        assert!(matches!(out, Verified::HashMismatch { .. }));
        assert!(
            !dest.exists(),
            "unverified bytes must not take the final name"
        );
        assert!(FetchPlan::part_path(&dest).exists());
    }

    #[test]
    fn a_short_file_is_not_success() {
        let dest = dir().join("short.bin");
        let _ = std::fs::remove_file(&dest);
        std::fs::write(&dest, b"abc").unwrap();
        let out = verify(&dest, Some(10), None).unwrap();
        assert_eq!(out, Verified::Short { want: 10, got: 3 });
    }

    #[test]
    fn server_ignoring_range_is_refused() {
        struct Full(Vec<u8>);
        impl Transport for Full {
            fn get_range(&self, _u: &str, _s: u64, _e: u64) -> io::Result<Vec<u8>> {
                Ok(self.0.clone())
            }
        }
        let dest = dir().join("range.bin");
        let _ = std::fs::remove_file(&dest);
        let plan = FetchPlan::new("full", Some(10), None, 4);
        let t = Full(b"0123456789".to_vec());
        let mut cb = |_: u64, _: Option<u64>| {};
        let err = fetch_to(&plan, &dest, &t, &mut cb).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    }
}
