//! Read-only facts about metadata encryption (`dm-default-key` v2).
//!
//! Vela never unlocks `/data` by guessing: it reads what the device already has on
//! disk and reports the pieces needed to mount the metadata layer. Nothing in this
//! module writes, mounts or asks for a credential; it only looks and parses.

use std::fs;
use std::path::Path;

/// Directory the platform uses for the metadata-encryption key material.
pub const KEY_DIR: &str = "/metadata/vold/metadata_encryption/key";

/// Older images keep the five files in the parent directory instead.
pub const KEY_DIR_LEGACY: &str = "/metadata/vold/metadata_encryption";

/// The five files a healthy key directory carries.
pub const KEY_FILES: [&str; 5] = [
    "encrypted_key",
    "keymaster_key_blob",
    "secdiscardable",
    "stretching",
    "version",
];

/// Where the platform keeps its fstab entries.
pub const FSTABS: [&str; 4] = [
    "/vendor/etc/fstab.qcom",
    "/vendor/etc/fstab.default",
    "/system/etc/fstab.qcom",
    "/etc/recovery.fstab",
];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    /// `/metadata/vold/metadata_encryption` was readable.
    pub present: bool,
    /// Size of each entry in [`KEY_FILES`], in the same order. Zero means missing.
    pub files: [u64; 5],
    /// Contents of `version`, as a little-endian u32.
    pub version: Option<u32>,
    /// `metadata_encryption=` value from the fstab `/data` line.
    pub spec: Option<String>,
    /// Block device the fstab names for `/data` (usually a by-name link).
    pub raw: Option<String>,
    /// The kernel exposes a `dm-*` target, so `dm-default-key` is plausibly available.
    pub dm_default_key: bool,
    /// Keymaster service binary found under `/vendor/bin/hw`.
    pub keymaster: Option<String>,
    /// Gatekeeper service binary found under `/vendor/bin/hw`.
    pub gatekeeper: Option<String>,
}

impl Facts {
    /// Every key file is present, so the key directory is not half-written.
    pub fn complete(&self) -> bool {
        self.files.iter().all(|bytes| *bytes > 0)
    }

    /// The one-line verdict shown next to the FBE row.
    pub fn verdict(&self) -> Verdict {
        if !self.present {
            return Verdict::NoMaterial;
        }
        if !self.complete() {
            return Verdict::Incomplete;
        }
        if !self.dm_default_key {
            return Verdict::NoDmDefaultKey;
        }
        if self.keymaster.is_none() {
            return Verdict::NoKeymaster;
        }
        Verdict::Ready
    }
}

/// Why the metadata layer is not mountable (or that it is).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    NoMaterial,
    Incomplete,
    NoDmDefaultKey,
    NoKeymaster,
    Ready,
}

impl Verdict {
    pub fn zh(self) -> &'static str {
        match self {
            Verdict::NoMaterial => "没有密钥材料",
            Verdict::Incomplete => "密钥材料不全",
            Verdict::NoDmDefaultKey => "内核缺 dm-default-key",
            Verdict::NoKeymaster => "没有 keymaster 服务",
            Verdict::Ready => "可以尝试挂载",
        }
    }

    pub fn en(self) -> &'static str {
        match self {
            Verdict::NoMaterial => "no key material",
            Verdict::Incomplete => "key material incomplete",
            Verdict::NoDmDefaultKey => "kernel lacks dm-default-key",
            Verdict::NoKeymaster => "no keymaster service",
            Verdict::Ready => "ready to mount",
        }
    }
}

/// Pull `metadata_encryption=<value>` out of an fstab body.
pub fn parse_spec(fstab: &str) -> Option<String> {
    for line in fstab.lines() {
        let line = line.trim();
        if line.starts_with('#') || line.is_empty() {
            continue;
        }
        for field in line.split_whitespace() {
            for opt in field.split(',') {
                if let Some(value) = opt.strip_prefix("metadata_encryption=") {
                    if !value.is_empty() {
                        return Some(value.to_string());
                    }
                }
            }
        }
    }
    None
}

/// Pull the block device of the encrypted `/data` line out of an fstab body.
pub fn parse_raw(fstab: &str) -> Option<String> {
    for line in fstab.lines() {
        let line = line.trim();
        if line.starts_with('#') || line.is_empty() {
            continue;
        }
        let mut fields = line.split_whitespace();
        let src = fields.next()?;
        let _mount = fields.next()?;
        let rest = fields.collect::<Vec<_>>().join(" ");
        if rest.contains("metadata_encryption=") {
            return Some(src.to_string());
        }
    }
    None
}

/// `version` is a little-endian u32.
pub fn parse_version(bytes: &[u8]) -> Option<u32> {
    match bytes.len() {
        0 => None,
        1 => Some(bytes[0] as u32),
        _ => {
            let head: [u8; 4] = bytes.get(..4)?.try_into().ok()?;
            Some(u32::from_le_bytes(head))
        }
    }
}

fn file_len(path: &Path) -> u64 {
    fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

fn find_service(name: &str) -> Option<String> {
    for entry in fs::read_dir("/vendor/bin/hw").ok()?.flatten() {
        let file = entry.file_name().to_string_lossy().into_owned();
        if file.contains(name) {
            return Some(file);
        }
    }
    None
}

/// Read the device. Every failure is reported as an absence, never as an error.
/// Whether the running kernel was built with `dm-default-key`.
///
/// `/sys/module` only lists loadable modules on some vendors, so when the
/// kernel carries its own config the compiled-in answer wins. `None` means the
/// question could not be answered on this build.
pub fn kernel_default_key() -> Option<bool> {
    let out = std::process::Command::new("sh")
        .arg("-c")
        .arg("zcat /proc/config.gz 2>/dev/null | grep -cE '^CONFIG_DM_(DEFAULT_KEY|CRYPT)=y$'")
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let n: usize = String::from_utf8_lossy(&out.stdout).trim().parse().ok()?;
    Some(n >= 2)
}

pub fn probe() -> Facts {
    let mut dir = Path::new(KEY_DIR);
    if !dir.is_dir() {
        dir = Path::new(KEY_DIR_LEGACY);
    }
    let present = dir.is_dir();

    let mut files = [0u64; KEY_FILES.len()];
    if present {
        for (slot, name) in files.iter_mut().zip(KEY_FILES) {
            *slot = file_len(&dir.join(name));
        }
    }

    let version = fs::read(dir.join("version"))
        .ok()
        .and_then(|bytes| parse_version(&bytes));

    let fstab = FSTABS
        .iter()
        .find_map(|path| fs::read_to_string(path).ok())
        .unwrap_or_default();

    Facts {
        present,
        files,
        version,
        spec: parse_spec(&fstab),
        raw: parse_raw(&fstab),
        dm_default_key: Path::new("/sys/module/dm_default_key").exists()
            || Path::new("/sys/module/dm_crypt").exists()
            || kernel_default_key().unwrap_or(false),
        keymaster: find_service("keymaster"),
        gatekeeper: find_service("gatekeeper"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FSTAB: &str = "# comment\n\
/dev/block/by-name/userdata /data f2fs noatime,inlinecrypt,fileencryption=aes-256-xts:aes-256-cts:v2+inlinecrypt_optimized+wrappedkey_v0,metadata_encryption=aes-256-xts:wrappedkey_v0,keydirectory=/metadata/vold/metadata_encryption wait,check\n\
/dev/block/by-name/metadata /metadata ext4 noatime wait,check\n";

    #[test]
    fn reads_the_metadata_spec() {
        assert_eq!(
            parse_spec(FSTAB).as_deref(),
            Some("aes-256-xts:wrappedkey_v0")
        );
    }

    #[test]
    fn reads_the_raw_device_from_the_same_line() {
        assert_eq!(
            parse_raw(FSTAB).as_deref(),
            Some("/dev/block/by-name/userdata")
        );
    }

    #[test]
    fn ignores_comments_and_lines_without_the_option() {
        let fstab = "#metadata_encryption=nope\n/dev/x /y ext4 ro\n";
        assert_eq!(parse_spec(fstab), None);
        assert_eq!(parse_raw(fstab), None);
    }

    #[test]
    fn version_is_little_endian() {
        assert_eq!(parse_version(&[2, 0, 0, 0]), Some(2));
        assert_eq!(parse_version(&[0, 1]), None);
    }

    #[test]
    fn verdict_names_the_missing_piece() {
        let mut facts = Facts::default();
        assert_eq!(facts.verdict(), Verdict::NoMaterial);
        facts.present = true;
        assert_eq!(facts.verdict(), Verdict::Incomplete);
        facts.files = [266, 224, 16384, 10, 1];
        assert_eq!(facts.verdict(), Verdict::NoDmDefaultKey);
        facts.dm_default_key = true;
        assert_eq!(facts.verdict(), Verdict::NoKeymaster);
        facts.keymaster = Some("android.hardware.keymaster@4.1-service-qti".to_string());
        assert_eq!(facts.verdict(), Verdict::Ready);
    }

    #[test]
    fn verdict_text_is_localised() {
        assert_eq!(Verdict::Ready.zh(), "可以尝试挂载");
        assert_eq!(Verdict::Ready.en(), "ready to mount");
    }
}
