//! What one phone model needs, written down once.
//!
//! Everything device-specific lives here: partitions, fstab paths, the shape
//! of encryption, which evdev codes the buttons use, and which partitions are
//! never touched. The rest of the program asks this file instead of testing the
//! model name, so adding a phone means adding a profile, not editing code.
//!
//! The format is deliberately plain — `key = value`, `#` comments, comma
//! separated lists — so it can be edited on a phone, pasted into an issue, and
//! parsed without pulling in a TOML crate.

/// How far a model is known to work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Support {
    /// Mounting and reading were verified on hardware.
    Read,
    /// Writing was verified on hardware, with rollback.
    Write,
    /// Boots, but nothing beyond that was verified.
    Unverified,
}

impl Support {
    /// The word used in the profile file.
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "read" => Some(Support::Read),
            "write" => Some(Support::Write),
            "unverified" => Some(Support::Unverified),
            _ => None,
        }
    }

    /// The word shown in the UI and in the README.
    pub fn zh(self) -> &'static str {
        match self {
            Support::Read => "只读已验证",
            Support::Write => "写入已验证",
            Support::Unverified => "未验证",
        }
    }

    /// The same word in English.
    pub fn en(self) -> &'static str {
        match self {
            Support::Read => "read verified",
            Support::Write => "write verified",
            Support::Unverified => "unverified",
        }
    }
}

/// One model's differences from the default.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    /// `ro.product.device`, e.g. `mars`.
    pub device: String,
    /// Marketing name, e.g. `Xiaomi 11 Pro`.
    pub model: String,
    /// `a/b` or `single`.
    pub slots: Slots,
    /// Whether `super` holds the logical partitions.
    pub super_partition: bool,
    /// Where the fstab might be, most likely first.
    pub fstabs: Vec<String>,
    /// The `metadata_encryption=` value, when the model has one.
    pub metadata_encryption: Option<String>,
    /// The `fileencryption=` value, when the model has one.
    pub file_encryption: Option<String>,
    /// Which key service decrypts the phone, if any.
    pub key_service: KeyService,
    /// Partitions this build must never write.
    pub never_write: Vec<String>,
    /// How far this model is known to work.
    pub support: Support,
}

/// How `/data` is laid out across slots.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slots {
    /// One copy of every partition.
    Single,
    /// Two copies, `_a` and `_b`.
    Ab,
}

impl Slots {
    /// Whether `userdata` carries a slot suffix.
    pub fn suffixed(self) -> bool {
        matches!(self, Slots::Ab)
    }
}

/// Which service holds the key that unlocks `/data`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyService {
    /// `android.hardware.keymaster@4.x`
    Keymaster,
    /// `android.hardware.security.keymint`
    Keymint,
    /// No key service: `/data` is not encrypted.
    None,
}

impl KeyService {
    fn parse(text: &str) -> Self {
        match text.trim().to_ascii_lowercase().as_str() {
            "keymint" => KeyService::Keymint,
            "none" | "" => KeyService::None,
            _ => KeyService::Keymaster,
        }
    }

    /// The service name to look for.
    pub fn zh(self) -> &'static str {
        match self {
            KeyService::Keymaster => "Keymaster 4.x",
            KeyService::Keymint => "KeyMint",
            KeyService::None => "无（未加密）",
        }
    }
}

/// A problem in a profile file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BadLine {
    /// 1-based line number.
    pub line: usize,
    /// What was wrong with it.
    pub why: String,
}

impl BadLine {
    /// One line for the doctor output.
    pub fn zh(&self) -> String {
        format!("第 {} 行：{}", self.line, self.why)
    }
}

fn list(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_string)
        .collect()
}

/// Parse a profile, rejecting lines that do not fit the format.
pub fn parse(text: &str) -> Result<Profile, Vec<BadLine>> {
    let mut device = String::new();
    let mut model = String::new();
    let mut slots = Slots::Ab;
    let mut super_partition = true;
    let mut fstabs = Vec::new();
    let mut metadata_encryption = None;
    let mut file_encryption = None;
    let mut key_service = KeyService::None;
    let mut never_write = Vec::new();
    let mut support = Support::Unverified;
    let mut bad = Vec::new();

    for (index, raw) in text.lines().enumerate() {
        let line = index + 1;
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((key, value)) = trimmed.split_once('=') else {
            bad.push(BadLine {
                line,
                why: "少了 `=`".to_string(),
            });
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        match key {
            "device" => device = value.to_string(),
            "model" => model = value.to_string(),
            "slots" => match value.to_ascii_lowercase().as_str() {
                "a/b" | "ab" | "a_b" => slots = Slots::Ab,
                "single" => slots = Slots::Single,
                other => bad.push(BadLine {
                    line,
                    why: format!("slots 只能是 `a/b` 或 `single`，这里写的是 `{other}`"),
                }),
            },
            "super" => match value.to_ascii_lowercase().as_str() {
                "yes" | "true" | "1" => super_partition = true,
                "no" | "false" | "0" => super_partition = false,
                other => bad.push(BadLine {
                    line,
                    why: format!("super 要写 yes 或 no，这里写的是 `{other}`"),
                }),
            },
            "fstab" => fstabs = list(value),
            "metadata_encryption" => {
                metadata_encryption = if value.is_empty() {
                    None
                } else {
                    Some(value.to_string())
                }
            }
            "file_encryption" => {
                file_encryption = if value.is_empty() {
                    None
                } else {
                    Some(value.to_string())
                }
            }
            "key_service" => key_service = KeyService::parse(value),
            "never_write" => never_write = list(value),
            "support" => match Support::parse(value) {
                Some(level) => support = level,
                None => bad.push(BadLine {
                    line,
                    why: format!("support 只能是 read / write / unverified，这里写的是 `{value}`"),
                }),
            },
            other => bad.push(BadLine {
                line,
                why: format!("不认识这一项 `{other}`"),
            }),
        }
    }

    if device.is_empty() {
        bad.push(BadLine {
            line: 1,
            why: "缺少 `device`".to_string(),
        });
    }
    if bad.is_empty() {
        Ok(Profile {
            device,
            model,
            slots,
            super_partition,
            fstabs,
            metadata_encryption,
            file_encryption,
            key_service,
            never_write,
            support,
        })
    } else {
        Err(bad)
    }
}

/// The profile this build falls back to when no file is given.
pub const BUILTIN: &str = "\
# Xiaomi 11 Pro — verified read-only on hardware, 2026-12-10.
device = mars
model = Xiaomi 11 Pro
slots = a/b
super = yes
fstab = /vendor/etc/fstab.qcom, /vendor/etc/fstab.default
metadata_encryption = aes-256-xts:wrappedkey_v0
file_encryption = aes-256-xts:aes-256-cts:v2
key_service = keymaster
never_write = boot, vbmeta, vbmeta_system, persist, modem, super
support = read
";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_builtin_profile_parses() {
        let profile = parse(BUILTIN).expect("builtin profile must parse");
        assert_eq!(profile.device, "mars");
        assert_eq!(profile.slots, Slots::Ab);
        assert!(profile.super_partition);
        assert_eq!(profile.fstabs.len(), 2);
        assert_eq!(profile.key_service, KeyService::Keymaster);
        assert_eq!(profile.support, Support::Read);
        assert!(profile.never_write.contains(&"vbmeta".to_string()));
    }

    #[test]
    fn comments_and_blank_lines_are_ignored() {
        let text = "# comment\n\ndevice = test\n\n  # indented comment\n";
        let profile = parse(text).expect("should parse");
        assert_eq!(profile.device, "test");
        assert_eq!(profile.support, Support::Unverified);
    }

    #[test]
    fn a_missing_device_is_reported_with_a_line() {
        let err = parse("model = Nobody\n").unwrap_err();
        assert_eq!(err[0].line, 1);
        assert!(err[0].why.contains("device"));
    }

    #[test]
    fn an_unknown_key_is_reported_not_ignored() {
        let err = parse("device = x\nscreen = big\n").unwrap_err();
        assert_eq!(err[0].line, 2);
        assert!(err[0].zh().contains("不认识"));
    }

    #[test]
    fn a_single_slot_model_can_say_so() {
        let profile = parse("device = old\nslots = single\nsuper = no\n").unwrap();
        assert_eq!(profile.slots, Slots::Single);
        assert!(!profile.slots.suffixed());
        assert!(!profile.super_partition);
    }

    #[test]
    fn support_levels_round_trip() {
        for level in [Support::Read, Support::Write, Support::Unverified] {
            let text = format!(
                "device = x\nsupport = {}\n",
                level.en().split(' ').next().unwrap()
            );
            let parsed = parse(&text).expect("should parse");
            assert_eq!(parsed.support, level);
        }
    }
}
