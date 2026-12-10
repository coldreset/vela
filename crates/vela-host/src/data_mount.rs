//! Read-only access to `/data` without any key work.
//!
//! Several devices advertise `metadata_encryption=...` in their fstab while
//! the userdata partition underneath is a plain f2fs on a linear dm mapping.
//! On those, a read-only mount needs no keymaster, no vold and no password.
//! This module tries that first and reports what happened, so the UI can say
//! "readable" instead of guessing from the fstab.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Where the read-only view is hung.
pub const MOUNT_POINT: &str = "/mnt/vela-data";

/// Block devices worth trying, most specific first.
pub const CANDIDATES: [&str; 4] = [
    "/dev/block/mapper/userdata",
    "/dev/block/by-name/userdata",
    "/dev/block/bootdevice/by-name/userdata",
    "/dev/block/sda34",
];

/// What a mount attempt ended up doing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The view is up at `mount_point`, backed by `device`.
    Mounted { device: String, mount_point: String },
    /// It was already up; nothing to do.
    AlreadyMounted { mount_point: String },
    /// None of the candidate devices exist (we are not on a phone).
    NoDevice,
    /// The mount command refused.
    Failed { device: String, detail: String },
}

impl Outcome {
    pub fn zh(&self) -> String {
        match self {
            Outcome::Mounted { mount_point, .. } => format!("已只读挂载到 {mount_point}"),
            Outcome::AlreadyMounted { mount_point } => format!("{mount_point} 已经挂着"),
            Outcome::NoDevice => "没找到 userdata 设备".to_string(),
            Outcome::Failed { detail, .. } => format!("挂载被拒：{detail}"),
        }
    }

    pub fn en(&self) -> String {
        match self {
            Outcome::Mounted { mount_point, .. } => {
                format!("mounted read-only at {mount_point}")
            }
            Outcome::AlreadyMounted { mount_point } => format!("{mount_point} is already mounted"),
            Outcome::NoDevice => "no userdata device found".to_string(),
            Outcome::Failed { detail, .. } => format!("mount refused: {detail}"),
        }
    }

    /// True when there is a readable tree behind the mount point.
    pub fn usable(&self) -> bool {
        matches!(
            self,
            Outcome::Mounted { .. } | Outcome::AlreadyMounted { .. }
        )
    }
}

/// Kernel config knob names that mean "dm-default-key is built in".
///
/// `/sys/module` does not list built-in targets on every device, so a mount
/// that fails there must not be read as "the kernel cannot do it".
pub const CONFIG_HINTS: [&str; 2] = ["CONFIG_DM_DEFAULT_KEY=y", "CONFIG_DM_CRYPT=y"];

/// The first candidate that exists on this machine.
pub fn first_existing() -> Option<String> {
    first_existing_among(&CANDIDATES)
}

/// The same question for an arbitrary list, so it can be asked in a test
/// without depending on what the machine happens to have in `/dev`.
fn first_existing_among(candidates: &[&str]) -> Option<String> {
    candidates
        .iter()
        .find(|p| Path::new(p).exists())
        .map(|p| (*p).to_string())
}

/// Read `/proc/mounts` and report whether `point` is already mounted.
pub fn mounted_at(point: &str) -> bool {
    let Ok(text) = std::fs::read_to_string("/proc/mounts") else {
        return false;
    };
    text.lines()
        .any(|line| line.split_whitespace().nth(1) == Some(point))
}

/// Mount the first userdata device read-only, if it is not mounted yet.
pub fn mount_ro() -> Outcome {
    if mounted_at(MOUNT_POINT) {
        return Outcome::AlreadyMounted {
            mount_point: MOUNT_POINT.to_string(),
        };
    }
    let Some(device) = first_existing() else {
        return Outcome::NoDevice;
    };
    let _ = std::fs::create_dir_all(MOUNT_POINT);
    let result = Command::new("mount")
        .args(["-t", "f2fs", "-o", "ro,norecovery", &device, MOUNT_POINT])
        .output();
    let busy = match &result {
        Ok(out) => String::from_utf8_lossy(&out.stderr).contains("busy"),
        Err(_) => false,
    };
    if busy {
        let bind = Command::new("mount")
            .args(["-o", "ro,bind", "/data", MOUNT_POINT])
            .output();
        if let Ok(out) = bind {
            if out.status.success() && mounted_at(MOUNT_POINT) {
                return Outcome::Mounted {
                    device: "/data (bind, read-only)".to_string(),
                    mount_point: MOUNT_POINT.to_string(),
                };
            }
        }
    }
    match result {
        Ok(out) if out.status.success() && mounted_at(MOUNT_POINT) => Outcome::Mounted {
            device,
            mount_point: MOUNT_POINT.to_string(),
        },
        Ok(out) => {
            let detail = String::from_utf8_lossy(&out.stderr).trim().to_string();
            let detail = if detail.is_empty() {
                format!("mount exited with {}", out.status)
            } else {
                detail
            };
            Outcome::Failed { device, detail }
        }
        Err(err) => Outcome::Failed {
            device,
            detail: err.to_string(),
        },
    }
}

/// A single entry of the read-only view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub size: u64,
    pub dir: bool,
}

/// List one directory of the read-only view, directories first, by name.
pub fn list(dir: &Path) -> Vec<Entry> {
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut v: Vec<Entry> = read
        .flatten()
        .map(|e| {
            let meta = e.metadata().ok();
            Entry {
                name: e.file_name().to_string_lossy().to_string(),
                size: meta.as_ref().map(|m| m.len()).unwrap_or(0),
                dir: meta.map(|m| m.is_dir()).unwrap_or(false),
            }
        })
        .collect();
    v.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| a.name.cmp(&b.name)));
    v
}

/// The default place to look inside the view.
pub fn root() -> PathBuf {
    PathBuf::from(MOUNT_POINT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_device_means_no_device() {
        // Paths no machine has: the lookup has to say "nothing here" instead of
        // picking the first entry regardless.
        assert!(super::first_existing_among(&["/dev/block/nope-a", "/dev/block/nope-b"]).is_none());
        // And it has to find a path that *does* exist, without caring where the
        // test runs from — the test binary's own path always exists.
        let me = std::env::current_exe()
            .expect("current_exe")
            .to_string_lossy()
            .to_string();
        assert_eq!(
            super::first_existing_among(&["/dev/block/nope-a", me.as_str()]).as_deref(),
            Some(me.as_str())
        );
    }

    #[test]
    fn outcomes_say_what_happened() {
        assert!(Outcome::Mounted {
            device: "d".into(),
            mount_point: MOUNT_POINT.into()
        }
        .usable());
        assert!(!Outcome::Failed {
            device: "d".into(),
            detail: "x".into()
        }
        .usable());
        assert!(Outcome::NoDevice.zh().contains("userdata"));
    }

    #[test]
    fn listing_a_missing_directory_is_empty() {
        assert!(list(Path::new("/definitely/not/here")).is_empty());
    }
}
