//! Opening `/data` on a phone whose userdata is metadata-encrypted.
//!
//! The chain is the one `vold` uses while booting, done by us so recovery can
//! read `/data` without dragging in the framework:
//!
//! 1. the key directory under `/metadata` holds a 16 KiB `secdiscardable`, a
//!    `stretching` policy and `encrypted_key` (nonce ‖ ciphertext ‖ tag);
//! 2. `appId` = SHA-512 of the padded prefix and those 16 KiB, plus the
//!    stretched secret — empty for `nopassword`;
//! 3. the key service decrypts `encrypted_key` with the key in
//!    `keymaster_key_blob` and that `appId`, yielding the sealed volume key;
//! 4. `exportKey` turns it into the material `dm-default-key` wants;
//! 5. the mapping is activated with inline crypto, the f2fs magic is read back
//!    and the filesystem is mounted read-only.
//!
//! Every step is reported, so a page can say where the chain stopped instead of
//! claiming the disk is unreadable.

#[cfg(unix)]
use std::path::Path;

#[cfg(unix)]
use crate::dm;
#[cfg(unix)]
use crate::keymaster;
#[cfg(unix)]
use crate::km41;

/// The dm device the decrypted view lives on.
pub const MAPPED: &str = "vela_data";

/// Where the decrypted view is usually mounted: recovery's own `/data`.
pub const MOUNT_POINT: &str = "/data";

/// Kept for the case where `/data` is already a mount (a second run, or a
/// framework build that mounted something else there).
pub const SPARE_MOUNT_POINT: &str = "/mnt/vela-data";

/// First four bytes at offset 1024 of an f2fs filesystem.
pub const F2FS_MAGIC: [u8; 4] = [0x10, 0x20, 0xf5, 0xf2];

/// Inline crypto works in 4 KiB units; a short read decrypts to EIO.
pub const BLOCK_BYTES: usize = 4096;

/// How far down the chain to go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// Stop once the key service handed back the sealed volume key.
    Unseal,
    /// Stop once `exportKey` handed back kernel material.
    Export,
    /// Map, check the f2fs magic, then mount read-only.
    Map,
}

impl Stage {
    /// Parse the name a command line or a page hands us.
    pub fn parse(name: &str) -> Option<Stage> {
        match name {
            "" | "unseal" => Some(Stage::Unseal),
            "open" | "export" => Some(Stage::Export),
            "map" | "mount" => Some(Stage::Map),
            _ => None,
        }
    }
}

/// What the chain learned, step by step.
#[derive(Debug, Default, Clone)]
pub struct Report {
    /// `version` from the key directory.
    pub version: String,
    /// `stretching` policy, `nopassword` on a phone without a lock screen.
    pub stretching: String,
    /// Size of the `secdiscardable` file.
    pub secdiscardable_bytes: usize,
    /// Size of `encrypted_key`, nonce and tag included.
    pub encrypted_key_bytes: usize,
    /// Size of `keymaster_key_blob`.
    pub blob_bytes: usize,
    /// The derived application id, 64 bytes plus the stretched secret.
    pub app_id: Vec<u8>,
    /// What `encrypted_key` decrypted to; empty until `Stage::Unseal` runs.
    pub sealed: Vec<u8>,
    /// What `exportKey` returned; empty until `Stage::Export` runs.
    pub material: Vec<u8>,
    /// The block device the mapping reads from.
    pub device: Option<String>,
    /// Sectors handed to the mapping, rounded down to a multiple of eight.
    pub sectors: u64,
    /// First four bytes at offset 1024 of the mapped view.
    pub head: Option<[u8; 4]>,
    /// Where the read-only view ended up, once it is up.
    pub mount_point: Option<String>,
    /// True once the read-only mount succeeded.
    pub mounted: bool,
}

impl Report {
    /// The lines a page or a log shows, in the order the chain ran.
    pub fn lines(&self) -> Vec<String> {
        let mut out = vec![
            format!(
                "密钥目录 · 版本 {} · 拉伸 {}",
                self.version, self.stretching
            ),
            format!(
                "secdiscardable {} 字节 · encrypted_key {} 字节 · blob {} 字节",
                self.secdiscardable_bytes, self.encrypted_key_bytes, self.blob_bytes
            ),
            format!("appId {}", self.app_id.len()),
        ];
        if !self.sealed.is_empty() {
            out.push(format!("卷密钥 blob {} 字节", self.sealed.len()));
        }
        if !self.material.is_empty() {
            out.push(format!("内核材料 {} 字节", self.material.len()));
        }
        if let Some(device) = &self.device {
            out.push(format!("{device} · {} 扇区", self.sectors));
        }
        if let Some(head) = &self.head {
            out.push(format!(
                "偏移 1024 的 4 字节 {head:02x?} · {}",
                if *head == F2FS_MAGIC {
                    "f2fs"
                } else {
                    "不是 f2fs"
                }
            ));
        }
        if self.mounted {
            out.push(format!(
                "已只读挂载到 {}",
                self.mount_point.as_deref().unwrap_or(MOUNT_POINT)
            ));
        }
        out
    }
}

/// Where the chain stopped, with the detail that step produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// This build runs on a host: there is no metadata directory and no binder.
    NotAPhone,
    /// The key directory is missing or unreadable.
    KeyDir(String),
    /// A key directory version or stretching policy we do not implement.
    Unsupported(String),
    /// The directory has no `keymaster_key_blob`: the key lives elsewhere.
    NoBlob,
    /// The key service could not be reached.
    KeyService(String),
    /// The key service refused the stored blob.
    Unseal(String),
    /// `exportKey` refused the unsealed blob.
    Export(String),
    /// No `userdata` block device to map.
    NoUserdata,
    /// Creating, loading or activating the mapping failed.
    Map(String),
    /// Reading the mapped node failed.
    ReadNode(String),
    /// The mapped view is not f2fs: the material or the parameters are wrong.
    NotF2fs([u8; 4]),
    /// The filesystem is fine but the mount command refused.
    Mount(String),
}

impl Failure {
    /// One line, for the page and the log.
    pub fn zh(&self) -> String {
        match self {
            Failure::NotAPhone => "这里不是在手机上，没有 metadata 密钥也没有 binder".to_string(),
            Failure::KeyDir(why) => format!("读密钥目录失败：{why}"),
            Failure::Unsupported(why) => format!("这套加密参数没有实现：{why}"),
            Failure::NoBlob => "密钥目录里没有 keymaster_key_blob".to_string(),
            Failure::KeyService(why) => format!("连不上密钥服务：{why}"),
            // -62 是唯一能自己解释的一种：TA 把密钥绑在 Android 的版本号上，
            // 而 recovery 的 `ro.build.version.*` 通常是 recovery 自己的。
            Failure::Unseal(why) if why.contains("ErrorCode -62") => format!(
                "密钥服务不肯解封这把密钥：{why} · 这张 ramdisk 的 ro.build.version.release \
                 / security_patch 与 Android 的不一致"
            ),
            Failure::Unseal(why) => format!("密钥服务不肯解封这把密钥：{why}"),
            Failure::Export(why) => format!("密钥服务不肯导出内核材料：{why}"),
            Failure::NoUserdata => "找不到 userdata 块设备".to_string(),
            Failure::Map(why) => format!("建映射失败：{why}"),
            Failure::ReadNode(why) => format!("读映射出来的节点失败：{why}"),
            Failure::NotF2fs(head) => {
                format!(
                    "映射出来的第一块不是 f2fs：{}，密钥材料或参数不对",
                    hex4(head)
                )
            }
            Failure::Mount(why) => format!("挂载失败：{why}"),
        }
    }

    /// The same line in English.
    pub fn en(&self) -> String {
        match self {
            Failure::NotAPhone => "not on a phone: no metadata keys and no binder here".to_string(),
            Failure::KeyDir(why) => format!("cannot read the key directory: {why}"),
            Failure::Unsupported(why) => format!("encryption parameters not implemented: {why}"),
            Failure::NoBlob => "the key directory has no keymaster_key_blob".to_string(),
            Failure::KeyService(why) => format!("cannot reach the key service: {why}"),
            Failure::Unseal(why) => format!("the key service refused the stored blob: {why}"),
            Failure::Export(why) => format!("the key service refused to export material: {why}"),
            Failure::NoUserdata => "no userdata block device".to_string(),
            Failure::Map(why) => format!("cannot build the mapping: {why}"),
            Failure::ReadNode(why) => format!("cannot read the mapped node: {why}"),
            Failure::NotF2fs(head) => {
                format!("the mapping does not start with f2fs: {}", hex4(head))
            }
            Failure::Mount(why) => format!("cannot mount: {why}"),
        }
    }
}

/// The four bytes as one word, the way a log line reads them.
fn hex4(bytes: &[u8; 4]) -> String {
    format!(
        "{:02x}{:02x}{:02x}{:02x}",
        bytes[0], bytes[1], bytes[2], bytes[3]
    )
}

/// True when `path` appears as a mount target in `/proc/mounts`.
fn is_mount_point(path: &str) -> bool {
    std::fs::read_to_string("/proc/mounts")
        .map(|mounts| {
            mounts
                .lines()
                .any(|line| line.split_whitespace().nth(1) == Some(path))
        })
        .unwrap_or(false)
}

/// Where this run should hang the view: `/data` when nothing is there yet.
pub fn mount_target() -> &'static str {
    if is_mount_point(MOUNT_POINT) {
        SPARE_MOUNT_POINT
    } else {
        MOUNT_POINT
    }
}

/// The mount target whose device is our own mapping, if any.
///
/// A previous run leaves both a mount and a mapper device behind; creating the
/// device again while it is still mounted fails with `EBUSY`, so the mount has
/// to go first. Only a mount of `vela_data` is touched — `/data` mounted from
/// the real device is somebody else's business.
#[cfg_attr(not(unix), allow(dead_code))]
fn our_mount(mounts: &str) -> Option<String> {
    mounts.lines().find_map(|line| {
        let mut fields = line.split_whitespace();
        let device = fields.next()?;
        let target = fields.next()?;
        if device.rsplit('/').next() == Some(MAPPED) {
            Some(target.to_string())
        } else {
            None
        }
    })
}

/// True when a decrypted view is already up.
pub fn mounted() -> bool {
    is_mount_point(MOUNT_POINT) || is_mount_point(SPARE_MOUNT_POINT)
}

#[cfg(unix)]
mod phone {
    use super::*;

    /// `metadata_encryption` key directory on a phone.
    pub fn key_dir() -> &'static Path {
        Path::new(keymaster::METADATA_KEY_DIR)
    }

    fn hex(bytes: &[u8]) -> String {
        let mut out = String::with_capacity(bytes.len() * 2);
        for byte in bytes {
            out.push_str(&format!("{byte:02x}"));
        }
        out
    }

    fn read_at(path: &str, offset: u64, len: usize) -> std::io::Result<Vec<u8>> {
        use std::io::{Read, Seek, SeekFrom};

        let mut file = std::fs::File::open(path)?;
        file.seek(SeekFrom::Start(offset))?;
        let mut buffer = vec![0u8; len];
        file.read_exact(&mut buffer)?;
        Ok(buffer)
    }

    /// Walk the chain down to `stage`, reporting each step.
    pub fn open_data(stage: Stage) -> Result<Report, Failure> {
        let dir = key_dir();
        if !dir.is_dir() {
            return Err(Failure::KeyDir(format!("{} 不存在", dir.display())));
        }
        let keys = keymaster::read_key_dir(dir).map_err(|why| match why {
            keymaster::Error::Read(..) => Failure::KeyDir(why.zh()),
            _ => Failure::Unsupported(why.zh()),
        })?;
        let mut report = Report {
            version: keys.version.clone(),
            stretching: keys.stretching.clone(),
            secdiscardable_bytes: keys.secdiscardable.len(),
            encrypted_key_bytes: keys.encrypted_key.len(),
            ..Report::default()
        };
        let original = keys.keymaster_key_blob.clone().ok_or(Failure::NoBlob)?;
        report.blob_bytes = original.len();
        report.app_id = keymaster::app_id(&keys.secdiscardable, &keys.stretching, &[])
            .map_err(|why| Failure::Unsupported(why.zh()))?;

        let handle = km41::service().map_err(Failure::KeyService)?;
        // 就用手上这把 blob：`upgradeKey` 在这台机器的 TA 上只有 -33，写出来的
        // `_upgraded` 反而会盖掉能用的那把，所以不读、也不写它。
        report.sealed =
            km41::decrypt_with_keystore(handle, &original, &report.app_id, &keys.encrypted_key)
                .map_err(Failure::Unseal)?;
        if stage == Stage::Unseal {
            return Ok(report);
        }

        report.material =
            km41::export_key(handle, &report.sealed, &[], &[]).map_err(Failure::Export)?;
        // The tail of this material is what the key slot reads; keeping the
        // first 64 bytes only would install a different key.
        if report.material.len() < 64 {
            return Err(Failure::Export(format!(
                "密钥材料只有 {} 字节",
                report.material.len()
            )));
        }
        if stage == Stage::Export {
            return Ok(report);
        }

        let device = [
            "/dev/block/by-name/userdata",
            "/dev/block/bootdevice/by-name/userdata",
        ]
        .into_iter()
        .find(|path| Path::new(path).exists())
        .ok_or(Failure::NoUserdata)?;
        let bytes = dm::device_bytes(device).map_err(|why| Failure::Map(why.to_string()))?;
        // dm-default-key wants whole 4 KiB units.
        report.sectors = (bytes / 512) & !7u64;
        report.device = Some(device.to_string());

        // A view from an earlier run is reported, not rebuilt. Tearing a live
        // mapping down and creating it again destabilises a running Android
        // (measured: the second run in the same boot restarts the phone), and
        // nothing here needs a fresh device — the key is the same key.
        if let Ok(mounts) = std::fs::read_to_string("/proc/mounts") {
            if let Some(target) = our_mount(&mounts) {
                if let Ok(node) = dm::ensure_node(MAPPED) {
                    if let Ok(first) = read_at(&node, 0, BLOCK_BYTES) {
                        let head = [first[1024], first[1025], first[1026], first[1027]];
                        if head == F2FS_MAGIC {
                            report.head = Some(head);
                            report.mounted = true;
                            report.mount_point = Some(target);
                            return Ok(report);
                        }
                    }
                }
                // A leftover that is not a readable view (an empty mapping, a
                // half-built device) is worth clearing out.
                let _ = std::process::Command::new("umount").arg(target).status();
                let _ = dm::remove(MAPPED);
            }
        }
        dm::create(MAPPED).map_err(|why| Failure::Map(why.zh()))?;
        if let Err(why) =
            dm::load_wrapped_default_key(MAPPED, report.sectors, device, &hex(&report.material))
        {
            let _ = dm::remove(MAPPED);
            return Err(Failure::Map(why.zh()));
        }
        if let Err(why) = dm::resume(MAPPED) {
            let _ = dm::remove(MAPPED);
            return Err(Failure::Map(why.zh()));
        }

        let node = dm::ensure_node(MAPPED)
            .map_err(|why| Failure::Map(format!("建 /dev 节点失败：{why}")))?;
        let first = read_at(&node, 0, BLOCK_BYTES)
            .map_err(|why| Failure::ReadNode(format!("{node}: {why}")))?;
        let head = [first[1024], first[1025], first[1026], first[1027]];
        report.head = Some(head);
        if head != F2FS_MAGIC {
            return Err(Failure::NotF2fs(head));
        }

        // Recovery's own `/data`: mounting here is what makes every other page
        // see the real filesystem. A spare directory is used when `/data` is
        // already a mount, so a second run does not stack two views.
        let target = mount_target();
        let _ = std::fs::create_dir_all(target);
        // `norecovery` keeps the filesystem from writing its journal while
        // mounted: this view exists to be read, not repaired.
        let status = std::process::Command::new("mount")
            .args(["-t", "f2fs", "-o", "ro,norecovery", &node, target])
            .status()
            .map_err(|why| Failure::Mount(why.to_string()))?;
        if !status.success() {
            return Err(Failure::Mount(format!("mount 退出码 {status}")));
        }
        report.mounted = true;
        report.mount_point = Some(target.to_string());
        Ok(report)
    }

    /// Unmount the view and drop the mapping, in that order.
    pub fn unmount() -> Result<(), String> {
        let target = if is_mount_point(SPARE_MOUNT_POINT) {
            SPARE_MOUNT_POINT
        } else {
            MOUNT_POINT
        };
        let status = std::process::Command::new("umount")
            .arg(target)
            .status()
            .map_err(|why| why.to_string())?;
        if !status.success() {
            return Err(format!("umount 退出码 {status}"));
        }
        dm::remove(MAPPED).map_err(|why| why.zh())
    }

    /// Make the mounted view writable for the pages that have to write.
    ///
    /// The view comes up read-only on purpose: reading is what a recovery does
    /// by default. A backup writes into the same filesystem, and f2fs refuses
    /// with `EROFS` until the mount is switched over — measured, the first
    /// backup attempt on this phone died on
    /// `create /data/vela/backup/….part: Read-only file system`.
    ///
    /// The switch is a real write: f2fs rolls the journal forward the moment it
    /// becomes writable, which is what a normal boot does anyway. It happens
    /// only after the user asked for something that writes.
    pub fn remount_writable(target: &str) -> Result<(), String> {
        let probe = Path::new(target).join("vela").join(".rw-probe");
        if let Some(dir) = probe.parent() {
            if std::fs::create_dir_all(dir).is_ok() && std::fs::write(&probe, b"ok").is_ok() {
                let _ = std::fs::remove_file(&probe);
                return Ok(());
            }
        }
        let status = std::process::Command::new("mount")
            .args(["-o", "remount,rw", target])
            .status()
            .map_err(|why| format!("mount -o remount,rw {target}: {why}"))?;
        std::fs::write(&probe, b"ok").map_err(|why| {
            format!("mount -o remount,rw {target} exited {status}, still read-only: {why}")
        })?;
        let _ = std::fs::remove_file(&probe);
        Ok(())
    }
}

#[cfg(not(unix))]
mod phone {
    use super::*;

    /// A host has no key directory and no binder: say so instead of guessing.
    pub fn open_data(_stage: Stage) -> Result<Report, Failure> {
        Err(Failure::NotAPhone)
    }

    /// Nothing to unmount off a phone.
    pub fn unmount() -> Result<(), String> {
        Err(Failure::NotAPhone.zh())
    }

    /// A host has no mounted view to switch over.
    pub fn remount_writable(_target: &str) -> Result<(), String> {
        Err(Failure::NotAPhone.zh())
    }
}

pub use phone::{open_data, remount_writable, unmount};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stages_parse_the_names_a_page_and_a_command_use() {
        assert_eq!(Stage::parse(""), Some(Stage::Unseal));
        assert_eq!(Stage::parse("open"), Some(Stage::Export));
        assert_eq!(Stage::parse("map"), Some(Stage::Map));
        assert_eq!(Stage::parse("mount"), Some(Stage::Map));
        assert_eq!(Stage::parse("nope"), None);
    }

    #[test]
    fn the_magic_is_what_f2fs_writes_at_1024() {
        assert_eq!(F2FS_MAGIC, [0x10, 0x20, 0xf5, 0xf2]);
        assert_eq!(BLOCK_BYTES, 4096);
    }

    #[test]
    fn a_report_tells_the_chain_in_order() {
        let report = Report {
            version: "1".into(),
            stretching: "nopassword".into(),
            secdiscardable_bytes: 16384,
            encrypted_key_bytes: 266,
            blob_bytes: 224,
            app_id: vec![0u8; 64],
            sealed: vec![0u8; 238],
            material: vec![0u8; 68],
            device: Some("/dev/block/by-name/userdata".into()),
            sectors: 465_715_160,
            head: Some(F2FS_MAGIC),
            mount_point: Some(MOUNT_POINT.to_string()),
            mounted: true,
        };
        let lines = report.lines();
        assert!(lines[0].contains("nopassword"));
        assert!(lines[1].contains("16384"));
        assert!(lines[2].contains("64"));
        assert!(lines.iter().any(|line| line.contains("238")));
        assert!(lines.iter().any(|line| line.contains("68")));
        assert!(lines.iter().any(|line| line.contains("f2fs")));
        assert!(lines.iter().any(|line| line.contains(MOUNT_POINT)));
    }

    #[test]
    fn a_short_chain_only_reports_what_it_reached() {
        let report = Report {
            version: "1".into(),
            stretching: "nopassword".into(),
            secdiscardable_bytes: 16384,
            encrypted_key_bytes: 266,
            blob_bytes: 224,
            app_id: vec![0u8; 64],
            ..Report::default()
        };
        let lines = report.lines();
        assert_eq!(lines.len(), 3);
        assert!(!lines.iter().any(|line| line.contains("f2fs")));
    }

    #[test]
    fn a_wrong_magic_says_which_bytes_it_found() {
        let why = Failure::NotF2fs([0x2b, 0x9d, 0x59, 0xd6]);
        assert!(why.zh().contains("2b9d59d6"));
        assert!(why.en().contains("2b9d59d6"));
    }

    #[test]
    fn a_missing_key_directory_is_a_reason_not_a_panic() {
        let why = Failure::KeyDir("no such file".into());
        assert!(why.zh().starts_with("读密钥目录失败"));
        assert!(why.en().starts_with("cannot read"));
    }

    #[test]
    #[cfg(not(unix))]
    fn a_host_says_it_is_not_a_phone() {
        assert_eq!(open_data(Stage::Unseal).unwrap_err(), Failure::NotAPhone);
    }

    #[test]
    fn a_leftover_view_is_found_by_its_device_not_by_its_path() {
        let mounts = "\
devtmpfs /dev devtmpfs rw 0 0
/dev/block/mapper/vela_data /mnt/vela-data f2fs ro,norecovery 0 0
/dev/block/dm-33 /data f2fs rw 0 0
";
        assert_eq!(our_mount(mounts).as_deref(), Some("/mnt/vela-data"));
    }

    #[test]
    fn the_real_data_mount_is_never_taken_for_ours() {
        let mounts = "\
/dev/block/dm-33 /data f2fs rw 0 0
/dev/block/dm-34 /data_mirror ext4 rw 0 0
";
        assert_eq!(our_mount(mounts), None);
    }
}
