//! What the phone's storage looks like, read from `/proc` and `/sys`.
//!
//! Nothing here writes: the overview exists so the operator can decide what to
//! mount or repair before touching anyone's data. Every number comes from a
//! file that is read and parsed, and the parsing is separated from the reading
//! so it can be tested without a phone.

use std::collections::HashMap;

/// A volume, in the order the overview shows them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The encrypted `/data` volume.
    Data,
    /// A device-mapper target: a dynamic partition or a mapped volume.
    Logical,
    /// A plain partition from the partition table.
    Physical,
}

/// One line of the storage overview.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub kind: Kind,
    pub name: String,
    pub fstype: String,
    pub size: u64,
    /// `None` when the volume is not mounted, so nothing can be asked about it.
    pub used: Option<u64>,
    pub mount: Option<String>,
}

const SECTOR: u64 = 512;

/// Reads `/proc/mounts` into `device -> (mount point, filesystem)`.
///
/// Overlay and tmpfs lines carry no device, so they are dropped: the overview
/// is about disks, not about the RAM the kernel lends itself.
pub fn parse_mounts(text: &str) -> HashMap<String, (String, String)> {
    let mut out = HashMap::new();
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let (Some(device), Some(target), Some(fs)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        if !device.starts_with("/dev/") {
            continue;
        }
        out.entry(device.to_string())
            .or_insert((target.to_string(), fs.to_string()));
    }
    out
}

/// Sectors as `/sys/class/block/*/size` reports them, in bytes.
pub fn sectors_to_bytes(sectors: &str) -> Option<u64> {
    sectors.trim().parse::<u64>().ok().map(|n| n * SECTOR)
}

/// Turns one `/sys/block/dm-N/dm/name` into the name the operator knows.
pub fn mapper_name(raw: &str) -> String {
    raw.trim().to_string()
}

/// The partitions worth showing, in the order they are shown.
///
/// Data first (it is what the operator came for), then the mapper volumes,
/// then the plain partitions, each group sorted by name so the list does not
/// jump between scans.
/// `ALIGN_TO_*` entries are the gaps the partition table leaves for alignment.
/// They cannot be mounted and nobody can put a filesystem in them, so counting
/// them as volumes is noise on a phone with a hundred partitions.
pub fn is_padding(name: &str) -> bool {
    name.starts_with("ALIGN_TO_")
}

pub fn order(mut rows: Vec<Entry>) -> Vec<Entry> {
    let rank = |k: Kind| match k {
        Kind::Data => 0,
        Kind::Logical => 1,
        Kind::Physical => 2,
    };
    // Mounted volumes come first inside their group: the panel shows only what
    // fits on the screen, and "what is mounted right now" is what the operator
    // is looking for.
    rows.sort_by(|a, b| {
        rank(a.kind)
            .cmp(&rank(b.kind))
            .then_with(|| b.mount.is_some().cmp(&a.mount.is_some()))
            .then_with(|| a.name.cmp(&b.name))
    });
    rows
}

/// `/sys/class/block/<base>` for a `/dev/block/...` path.
pub fn base_name(device: &str) -> &str {
    device.rsplit('/').next().unwrap_or(device)
}

#[cfg(unix)]
mod read {
    use super::{
        base_name, is_padding, mapper_name, order, parse_mounts, sectors_to_bytes, Entry, Kind,
    };
    use std::collections::HashMap;
    use std::fs;
    use std::path::Path;

    /// Bytes in use on `mount`, from `f_blocks - f_bfree`.
    fn used_bytes(mount: &str) -> Option<u64> {
        use std::ffi::CString;
        let path = CString::new(mount).ok()?;
        let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
        let rc = unsafe { libc::statvfs(path.as_ptr(), &mut st) };
        if rc != 0 {
            return None;
        }
        let block = st.f_frsize.max(st.f_bsize) as u64;
        Some((st.f_blocks.saturating_sub(st.f_bfree)) as u64 * block)
    }

    /// Size of a block device, or 0 when the kernel does not say.
    fn size_of(base: &str) -> u64 {
        fs::read_to_string(format!("/sys/class/block/{base}/size"))
            .ok()
            .and_then(|s| sectors_to_bytes(&s))
            .unwrap_or(0)
    }

    /// Every entry of `/dev/block/by-name`, as `name -> base device`.
    fn named_partitions() -> Vec<(String, String)> {
        let mut out = Vec::new();
        let Ok(dir) = fs::read_dir("/dev/block/by-name") else {
            return out;
        };
        for entry in dir.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let Ok(target) = fs::read_link(entry.path()) else {
                continue;
            };
            let base = base_name(&target.to_string_lossy()).to_string();
            out.push((name, base));
        }
        out
    }

    /// Mapper volumes: `dm-N` -> the name written in `dm/name`.
    fn mappers() -> Vec<(String, String)> {
        let mut out = Vec::new();
        let Ok(dir) = fs::read_dir("/sys/block") else {
            return out;
        };
        for entry in dir.flatten() {
            let base = entry.file_name().to_string_lossy().to_string();
            if !base.starts_with("dm-") {
                continue;
            }
            let Ok(raw) = fs::read_to_string(entry.path().join("dm/name")) else {
                continue;
            };
            out.push((base, mapper_name(&raw)));
        }
        out
    }

    pub fn scan() -> Vec<Entry> {
        let mounts = fs::read_to_string("/proc/mounts")
            .map(|text| parse_mounts(&text))
            .unwrap_or_default();
        let mut rows: Vec<Entry> = Vec::new();
        let mut seen: HashMap<String, usize> = HashMap::new();
        // A mounted device in `/proc/mounts` is the real node (`/dev/block/sda17`),
        // while a by-name entry is a symlink to it. Matching on the last path
        // segment is what lets "metadata" find its mount.
        let by_base: HashMap<&str, (&String, &String)> = mounts
            .iter()
            .map(|(device, pair)| (base_name(device), (&pair.0, &pair.1)))
            .collect();

        // Mapper volumes first: a dynamic partition is usually where the
        // interesting filesystems live, and `/data` itself is often one.
        for (base, name) in mappers() {
            let mount = by_base
                .get(base.as_str())
                .map(|(target, fs)| ((*target).clone(), (*fs).clone()));
            let kind = if name == "userdata" {
                Kind::Data
            } else {
                Kind::Logical
            };
            let used = mount.as_ref().and_then(|(target, _)| used_bytes(target));
            seen.insert(name.clone(), rows.len());
            rows.push(Entry {
                kind,
                name,
                fstype: mount.as_ref().map(|(_, fs)| fs.clone()).unwrap_or_default(),
                size: size_of(&base),
                used,
                mount: mount.map(|(target, _)| target),
            });
        }

        for (name, base) in named_partitions() {
            if is_padding(&name) {
                continue;
            }
            if let Some(&at) = seen.get(&name) {
                // The same volume already shown through its mapper name.
                if rows[at].size == 0 {
                    rows[at].size = size_of(&base);
                }
                continue;
            }
            let mount = by_base
                .get(base.as_str())
                .map(|(target, fs)| ((*target).clone(), (*fs).clone()));
            let used = mount.as_ref().and_then(|(target, _)| used_bytes(target));
            let kind = if name == "userdata" {
                Kind::Data
            } else {
                Kind::Physical
            };
            seen.insert(name.clone(), rows.len());
            rows.push(Entry {
                kind,
                name,
                fstype: mount.as_ref().map(|(_, fs)| fs.clone()).unwrap_or_default(),
                size: size_of(&base),
                used,
                mount: mount.map(|(target, _)| target),
            });
        }

        // `/data` is normally mounted from `/dev/block/mapper/userdata` on a
        // dynamic-partition phone; keep its bytes in use even if the name
        // never matched a mapper entry.
        if let Some((at, _)) = rows
            .iter()
            .enumerate()
            .find(|(_, r)| r.mount.as_deref() == Some("/data"))
        {
            rows[at].kind = Kind::Data;
        }

        let _ = Path::new("/");
        order(rows)
    }
}

#[cfg(unix)]
pub use read::scan;

#[cfg(not(unix))]
pub fn scan() -> Vec<Entry> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mounts_keep_only_real_devices() {
        let text = "\
/dev/block/dm-33 /data f2fs rw,seclabel 0 0
tmpfs /dev tmpfs rw 0 0
overlay /system overlay ro 0 0
/dev/block/by-name/metadata /metadata ext4 rw 0 0
";
        let map = parse_mounts(text);
        assert_eq!(
            map.get("/dev/block/dm-33"),
            Some(&("/data".to_string(), "f2fs".to_string()))
        );
        assert_eq!(
            map.get("/dev/block/by-name/metadata"),
            Some(&("/metadata".to_string(), "ext4".to_string()))
        );
        assert!(!map.contains_key("tmpfs"));
        assert!(!map.contains_key("overlay"));
        assert_eq!(map.len(), 2);
    }

    #[test]
    fn a_size_is_in_five_hundred_twelve_byte_sectors() {
        assert_eq!(sectors_to_bytes("2048\n"), Some(1_048_576));
        assert_eq!(sectors_to_bytes("  0 "), Some(0));
        assert_eq!(sectors_to_bytes("not a number"), None);
    }

    #[test]
    fn the_data_volume_comes_first_then_mappers_then_partitions() {
        let row = |kind, name: &str| Entry {
            kind,
            name: name.to_string(),
            fstype: String::new(),
            size: 0,
            used: None,
            mount: None,
        };
        let rows = vec![
            row(Kind::Physical, "boot_b"),
            row(Kind::Logical, "vendor"),
            row(Kind::Data, "userdata"),
            row(Kind::Logical, "system"),
            row(Kind::Physical, "boot_a"),
        ];
        let names: Vec<String> = order(rows).into_iter().map(|r| r.name).collect();
        assert_eq!(names, ["userdata", "system", "vendor", "boot_a", "boot_b"]);
    }

    #[test]
    fn a_device_path_keeps_only_its_last_segment() {
        assert_eq!(base_name("/dev/block/sda34"), "sda34");
        assert_eq!(base_name("/dev/block/dm-33"), "dm-33");
        assert_eq!(base_name("sda1"), "sda1");
    }

    #[test]
    fn a_mapper_name_is_trimmed_of_its_newline() {
        assert_eq!(mapper_name("system_a\n"), "system_a");
    }
}
