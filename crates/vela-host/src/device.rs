//! What the recovery knows about the machine it is running on.
//!
//! On a phone this comes from `/proc`, the GPT and the `androidboot.*` command
//! line; on the host it comes from a text descriptor, so every planner and rule
//! below can be exercised without a device attached.

use std::fmt;

/// One physical or logical partition, as seen by the block layer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Partition {
    pub name: String,
    /// Size in bytes.
    pub size: u64,
    /// Lives inside `super`, not in the GPT.
    pub logical: bool,
    /// `ext4`, `f2fs`, `erofs`, or `None` for a bare image container.
    pub fs: Option<String>,
}

/// Everything the planners need to reason about a device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceSpec {
    pub codename: String,
    pub model: String,
    pub soc: String,
    pub firmware: String,
    /// A/B (two slots) versus A-only.
    pub ab: bool,
    /// virtual A/B (VABC): the B slot is a COW snapshot inside /data, and the
    /// `*_b` logical partitions carry no extents in super.
    pub virtual_ab: bool,
    pub slots: u8,
    /// Android Verified Boot currently enforcing.
    pub avb: bool,
    /// File-based encryption enabled on userdata.
    pub fbe: bool,
    /// vbmeta header flags for the active slot, when the image could be read.
    pub vbmeta_flags: Option<u32>,
    /// Bytes still free inside the dynamic `super` partition.
    pub super_free: u64,
    /// Bytes still free on userdata.
    pub data_free: u64,
    /// Partitions this device must never be written, slot suffix stripped
    /// (`boot` covers `boot_a` and `boot_b`). `apply --real` refuses them.
    pub never_write: Vec<String>,
    /// Which slot the bootloader will try next.
    pub active_slot: u8,
    pub boot_count: u32,
    pub max_boot_count: u32,
    pub partitions: Vec<Partition>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceError {
    pub line: usize,
    pub message: String,
}

impl fmt::Display for DeviceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for DeviceError {}

impl DeviceSpec {
    /// Look a partition up by its exact name.
    ///
    /// There is deliberately no "strip the slot and try the other slot" fallback:
    /// on an A/B device that would turn a slot-b plan into a slot-a write while
    /// still calling the partition known and reversible.
    pub fn partition(&self, name: &str) -> Option<&Partition> {
        self.partitions.iter().find(|p| p.name == name)
    }

    /// `_a` / `_b` for slotted builds, empty for A-only ones.
    pub fn suffix(&self, slot: u8) -> String {
        if self.ab {
            if slot == 0 {
                "_a".to_string()
            } else {
                "_b".to_string()
            }
        } else {
            String::new()
        }
    }

    /// Name of `base` on `slot`, e.g. `boot` + slot 1 → `boot_b`.
    pub fn slotted(&self, base: &str, slot: u8) -> String {
        format!("{}{}", base, self.suffix(slot))
    }

    /// The other slot, wrapping for A-only devices (which have no other slot).
    pub fn other_slot(&self, slot: u8) -> u8 {
        if self.slots >= 2 {
            1 - slot.min(1)
        } else {
            slot
        }
    }

    /// True when writing `partition` comes out of the shared `super` budget —
    /// either a logical partition inside it, or `super` itself.
    pub fn is_in_super(&self, partition: &str) -> bool {
        self.partition(partition)
            .map(|p| p.logical || strip_slot(&p.name) == "super")
            .unwrap_or(false)
    }

    /// Free bytes available for a write: `super` contents share `super_free`,
    /// everything else is assumed to be rewritten in place.
    pub fn free_for(&self, partition: &str) -> u64 {
        if self.is_in_super(partition) {
            self.super_free
        } else {
            u64::MAX
        }
    }

    pub fn total_bytes(&self) -> u64 {
        self.partitions.iter().map(|p| p.size).sum()
    }

    /// Parse the fixture format: `key = value` lines plus `[partition name]`
    /// sections. `#` starts a comment. Unknown keys are an error, so a typo in a
    /// fixture cannot silently produce a wrong plan.
    pub fn parse(text: &str) -> Result<DeviceSpec, DeviceError> {
        let mut dev = DeviceSpec {
            codename: String::new(),
            model: String::new(),
            soc: String::new(),
            firmware: String::new(),
            ab: true,
            virtual_ab: false,
            slots: 2,
            avb: true,
            fbe: true,
            vbmeta_flags: None,
            super_free: 0,
            data_free: 0,
            never_write: Vec::new(),
            active_slot: 1,
            boot_count: 0,
            max_boot_count: 5,
            partitions: Vec::new(),
        };
        let mut current: Option<Partition> = None;

        for (idx, raw) in text.lines().enumerate() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let lineno = idx + 1;
            if let Some(rest) = line.strip_prefix("[partition ") {
                if let Some(part) = current.take() {
                    dev.partitions.push(part);
                }
                let name = rest.trim_end_matches(']').trim().to_string();
                if name.is_empty() {
                    return Err(DeviceError {
                        line: lineno,
                        message: "empty partition name".into(),
                    });
                }
                current = Some(Partition {
                    name,
                    size: 0,
                    logical: false,
                    fs: None,
                });
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                return Err(DeviceError {
                    line: lineno,
                    message: "expected `key = value`".into(),
                });
            };
            let key = key.trim();
            let value = strip_comment(value).trim();
            match &mut current {
                None => match key {
                    "codename" => dev.codename = value.into(),
                    "model" => dev.model = value.into(),
                    "soc" => dev.soc = value.into(),
                    "firmware" => dev.firmware = value.into(),
                    "ab" => dev.ab = parse_bool(value, lineno)?,
                    "virtual_ab" | "vabc" => dev.virtual_ab = parse_bool(value, lineno)?,
                    "slots" => dev.slots = parse_num(value, lineno)? as u8,
                    "avb" => dev.avb = parse_bool(value, lineno)?,
                    "fbe" => dev.fbe = parse_bool(value, lineno)?,
                    "vbmeta_flags" => dev.vbmeta_flags = Some(parse_hex(value, lineno)?),
                    "super_free" => dev.super_free = parse_size(value, lineno)?,
                    "data_free" => dev.data_free = parse_size(value, lineno)?,
                    "never_write" => {
                        dev.never_write = value
                            .split(',')
                            .map(|name| strip_slot(name.trim()).to_string())
                            .filter(|name| !name.is_empty())
                            .collect()
                    }
                    "active_slot" => dev.active_slot = parse_num(value, lineno)? as u8,
                    "boot_count" => dev.boot_count = parse_num(value, lineno)? as u32,
                    "max_boot_count" => dev.max_boot_count = parse_num(value, lineno)? as u32,
                    other => {
                        return Err(DeviceError {
                            line: lineno,
                            message: format!("unknown key `{other}`"),
                        })
                    }
                },
                Some(part) => match key {
                    "size" => part.size = parse_size(value, lineno)?,
                    "logical" => part.logical = parse_bool(value, lineno)?,
                    "fs" => part.fs = Some(value.to_string()),
                    other => {
                        return Err(DeviceError {
                            line: lineno,
                            message: format!("unknown partition key `{other}`"),
                        })
                    }
                },
            }
        }
        if let Some(part) = current.take() {
            dev.partitions.push(part);
        }
        if dev.codename.is_empty() {
            return Err(DeviceError {
                line: 0,
                message: "missing `codename`".into(),
            });
        }
        Ok(dev)
    }
}

/// `boot_b` → `boot`; `super` → `super`.
pub fn strip_slot(name: &str) -> &str {
    if let Some(base) = name.strip_suffix("_a") {
        return base;
    }
    if let Some(base) = name.strip_suffix("_b") {
        return base;
    }
    name
}

/// Parse `42`, `512k`, `8M`, `41MiB`, `6G`, `1.5G` into bytes.
pub fn parse_size(value: &str, line: usize) -> Result<u64, DeviceError> {
    let lower = value.trim().to_ascii_lowercase();
    let split = lower
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '_'))
        .unwrap_or(lower.len());
    let (num, unit) = lower.split_at(split);
    let mult: u64 = match unit.trim() {
        "" | "b" => 1,
        "k" | "kb" | "kib" => 1024,
        "m" | "mb" | "mib" => 1024 * 1024,
        "g" | "gb" | "gib" => 1024 * 1024 * 1024,
        "t" | "tb" | "tib" => 1024 * 1024 * 1024 * 1024,
        other => {
            return Err(DeviceError {
                line,
                message: format!("`{other}` is not a size unit"),
            })
        }
    };
    let n: f64 = num.trim().parse().map_err(|_| DeviceError {
        line,
        message: format!("`{value}` is not a size"),
    })?;
    Ok((n * mult as f64).round() as u64)
}

/// Drop a trailing `# …` comment, but keep a `#` that sits inside quotes.
pub(crate) fn strip_comment(value: &str) -> &str {
    let bytes = value.as_bytes();
    let mut in_quote = false;
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b'"' => in_quote = !in_quote,
            b'#' if !in_quote && (i == 0 || bytes[i - 1].is_ascii_whitespace()) => {
                return &value[..i];
            }
            _ => {}
        }
    }
    value
}

fn parse_bool(value: &str, line: usize) -> Result<bool, DeviceError> {
    match value.to_ascii_lowercase().as_str() {
        "true" | "yes" | "on" | "1" => Ok(true),
        "false" | "no" | "off" | "0" => Ok(false),
        _ => Err(DeviceError {
            line,
            message: format!("`{value}` is not a boolean"),
        }),
    }
}

fn parse_num(value: &str, line: usize) -> Result<u64, DeviceError> {
    value.trim().parse().map_err(|_| DeviceError {
        line,
        message: format!("`{value}` is not a number"),
    })
}

fn parse_hex(value: &str, line: usize) -> Result<u32, DeviceError> {
    let value = value.trim().trim_start_matches("0x");
    u32::from_str_radix(value, 16).map_err(|_| DeviceError {
        line,
        message: format!("`{value}` is not a hex number"),
    })
}

/// The device every example and test in this crate runs against.
pub fn demo_nezha() -> DeviceSpec {
    DeviceSpec {
        codename: "nezha".into(),
        model: "Xiaomi 17 Ultra".into(),
        soc: "SM8850".into(),
        firmware: "OS3.0.7.0.WOACNXM".into(),
        ab: true,
        virtual_ab: false,
        slots: 2,
        avb: true,
        fbe: true,
        vbmeta_flags: Some(3),
        super_free: 41 * 1024 * 1024,
        data_free: 96 * 1024 * 1024 * 1024,
        never_write: vec!["boot".into()],
        active_slot: 1,
        boot_count: 3,
        max_boot_count: 5,
        partitions: vec![
            Partition {
                name: "boot_a".into(),
                size: 100_663_296,
                logical: false,
                fs: None,
            },
            Partition {
                name: "boot_b".into(),
                size: 100_663_296,
                logical: false,
                fs: None,
            },
            Partition {
                name: "init_boot_a".into(),
                size: 8_388_608,
                logical: false,
                fs: None,
            },
            Partition {
                name: "init_boot_b".into(),
                size: 8_388_608,
                logical: false,
                fs: None,
            },
            Partition {
                name: "dtbo_a".into(),
                size: 25_165_824,
                logical: false,
                fs: None,
            },
            Partition {
                name: "dtbo_b".into(),
                size: 25_165_824,
                logical: false,
                fs: None,
            },
            Partition {
                name: "vbmeta_a".into(),
                size: 8_192,
                logical: false,
                fs: None,
            },
            Partition {
                name: "vbmeta_b".into(),
                size: 8_192,
                logical: false,
                fs: None,
            },
            Partition {
                name: "super".into(),
                size: 9_126_805_504,
                logical: false,
                fs: None,
            },
            Partition {
                name: "userdata".into(),
                size: 512_110_100_480,
                logical: false,
                fs: Some("f2fs".into()),
            },
            Partition {
                name: "system".into(),
                size: 3_221_225_472,
                logical: true,
                fs: Some("erofs".into()),
            },
            Partition {
                name: "vendor".into(),
                size: 1_073_741_824,
                logical: true,
                fs: Some("erofs".into()),
            },
            Partition {
                name: "product".into(),
                size: 2_147_483_648,
                logical: true,
                fs: Some("erofs".into()),
            },
        ],
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_never_write_entry_covers_both_slots() {
        let text = "codename = mars\nnever_write = boot, vbmeta_a ,super\n";
        let dev = DeviceSpec::parse(text).expect("parses");
        assert_eq!(dev.never_write, vec!["boot", "vbmeta", "super"]);
        // what `apply --real` compares: the step names come with a slot suffix
        assert_eq!(super::strip_slot("boot_b"), "boot");
        assert_eq!(super::strip_slot("vbmeta"), "vbmeta");
    }

    use super::*;

    const FIXTURE: &str = r#"
# test device
codename = nezha
model = Xiaomi 17 Ultra
soc = SM8850
firmware = OS3.0.7.0.WOACNXM
ab = true
avb = false
super_free = 41M
data_free = 96G
active_slot = 1
boot_count = 3

[partition boot_a]
size = 96M

[partition boot_b]
size = 96M

[partition super]
size = 8.5G

[partition system]
size = 3G
logical = true
fs = erofs
"#;

    #[test]
    fn parses_fixture() {
        let dev = DeviceSpec::parse(FIXTURE).expect("fixture parses");
        assert_eq!(dev.codename, "nezha");
        assert!(!dev.avb);
        assert_eq!(dev.super_free, 41 * 1024 * 1024);
        assert_eq!(dev.partitions.len(), 4);
        assert_eq!(dev.partition("boot_b").unwrap().size, 96 * 1024 * 1024);
        assert!(dev.partition("system").unwrap().logical);
    }

    #[test]
    fn a_bare_name_never_resolves_to_another_slot() {
        let mars = DeviceSpec::parse(include_str!("../../../fixtures/mars.toml"))
            .expect("mars fixture parses");
        assert!(mars.partition("system_a").is_some());
        assert!(mars.partition("system_b").is_none());
        assert!(
            mars.partition("system").is_none(),
            "bare `system` must not resolve to system_a"
        );
        assert!(mars.partition("boot").is_none());
        assert!(mars.partition("boot_b").is_some());
    }

    #[test]
    fn rejects_typos() {
        let err = DeviceSpec::parse("codename = x\ncodenamee = y\n").unwrap_err();
        assert_eq!(err.line, 2);
        assert!(err.message.contains("unknown key"));
    }

    #[test]
    fn slots_and_suffixes() {
        let dev = demo_nezha();
        assert_eq!(dev.slotted("boot", 0), "boot_a");
        assert_eq!(dev.slotted("boot", 1), "boot_b");
        assert_eq!(dev.other_slot(0), 1);
        assert_eq!(dev.other_slot(1), 0);

        let mut a_only = demo_nezha();
        a_only.ab = false;
        a_only.slots = 1;
        assert_eq!(a_only.slotted("boot", 0), "boot");
        assert_eq!(a_only.other_slot(0), 0);
    }

    #[test]
    fn free_space_only_applies_inside_super() {
        let dev = demo_nezha();
        assert_eq!(dev.free_for("system"), dev.super_free);
        assert_eq!(dev.free_for("boot_b"), u64::MAX);
    }

    #[test]
    fn shipped_fixtures_parse() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
        for name in ["nezha.toml", "nezha-clean.toml"] {
            let text = std::fs::read_to_string(dir.join(name))
                .unwrap_or_else(|e| panic!("fixture {name}: {e}"));
            let dev = DeviceSpec::parse(&text).unwrap_or_else(|e| panic!("fixture {name}: {e}"));
            assert_eq!(dev.codename, "nezha");
            assert!(!dev.partitions.is_empty(), "{name} has partitions");
            assert!(dev.partition("boot_b").is_some(), "{name} has boot_b");
        }
    }

    #[test]
    fn the_shipped_profile_parses_too() {
        // `profiles/` is what the porting guide tells people to copy, so it has
        // to go through the same parser — a stale key there is a documentation
        // bug that would only surface on someone else's device.
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../profiles/mars.profile");
        let text =
            std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let dev = DeviceSpec::parse(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        assert_eq!(dev.codename, "mars");
        assert_eq!(dev.slots, 2);
        assert!(dev.never_write.iter().any(|p| p == "boot"));
        assert!(
            dev.partition("dtbo_b").is_some(),
            "the profile carries the writable slot-b partitions"
        );
    }

    #[test]
    fn sizes_with_units() {
        assert_eq!(parse_size("512k", 1).unwrap(), 524_288);
        assert_eq!(parse_size("1.5G", 1).unwrap(), 1_610_612_736);
        assert_eq!(parse_size("8192", 1).unwrap(), 8192);
    }
}
