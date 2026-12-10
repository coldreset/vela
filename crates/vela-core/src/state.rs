//! View-model for the interface. Phase one is device-free: this is the mock
//! state the preview renders. Later the same struct is filled by the service
//! crate reading real block devices, /proc and `/metadata/vela`.

use std::borrow::Cow;

use crate::i18n::Txt;

/// Zones offered by the recovery picker. Android ships the packed tzdata
/// these names resolve against; the list is ordered west-to-east by region.
pub const TIMEZONES: &[&str] = &[
    "UTC",
    "Pacific/Auckland",
    "Australia/Sydney",
    "Asia/Seoul",
    "Asia/Tokyo",
    "Asia/Shanghai",
    "Asia/Hong_Kong",
    "Asia/Taipei",
    "Asia/Singapore",
    "Asia/Bangkok",
    "Asia/Kolkata",
    "Asia/Dubai",
    "Europe/Moscow",
    "Europe/Berlin",
    "Europe/London",
    "America/New_York",
    "America/Chicago",
    "America/Denver",
    "America/Los_Angeles",
];

/// Line-art icon identifiers resolved by the renderer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Home,
    Install,
    Boot,
    Tools,
    Settings,
    Backup,
    Terminal,
    Adb,
    Files,
    Shield,
    Wrench,
    Chip,
    Battery,
    Thermometer,
    Storage,
    Check,
    Chevron,
    Arrow,
    Clock,
    Pause,
    Wifi,
    Usb,
    Trash,
    Lock,
    Download,
    Layers,
    Power,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileEntry {
    pub name: String,
    pub dir: bool,
    pub size: u64,
}

/// One filesystem the phone reported as checkable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FsckTarget {
    /// Partition name, e.g. `userdata`.
    pub name: String,
    /// Block device path the checker is pointed at.
    pub device: String,
    /// Filesystem the on-disk magic says it is.
    pub fs: String,
    pub size: u64,
    /// The filesystem is mounted right now, so nothing may touch it.
    pub mounted: bool,
}

/// What a storage row is, which decides where it sits in the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StorageKind {
    /// The encrypted `/data` volume.
    Data,
    /// A volume that only exists as a device-mapper target (dynamic partitions).
    Logical,
    /// A plain partition from the GPT.
    Physical,
}

/// One line of the storage overview.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StorageRow {
    pub kind: StorageKind,
    /// Partition or mapper name, e.g. `userdata`, `system_a`.
    pub name: String,
    /// Filesystem the volume reports, empty when it says nothing.
    pub fstype: String,
    /// Size of the block device in bytes.
    pub size: u64,
    /// Bytes in use, `None` when the volume is not mounted and cannot be asked.
    pub used: Option<u64>,
    /// Where it is mounted, `None` when it is not.
    pub mount: Option<String>,
}

/// Rows of the backup list that fit on one page.
pub const BACKUP_PAGE: usize = 7;
/// One partition that could be dumped into `/data/vela/backup`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackupPart {
    pub name: String,
    pub device: String,
    pub size: u64,
    pub logical: bool,
    /// Mounted right now, so a dump would be torn.
    pub mounted: bool,
    /// The image fits in the free space `/data` has.
    pub fits: bool,
}

/// One image already sitting in the backup folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackupFile {
    /// File name, `<part>.img`.
    pub name: String,
    /// Partition the name points back at.
    pub part: String,
    pub path: String,
    pub size: u64,
    /// A `.sha256` sidecar exists, so a restore can verify before writing.
    pub verified: bool,
}

/// Rows of the rollback pool that fit on one page.
pub const ROLLBACK_PAGE: usize = 6;

/// One restorable region in `/data/vela/backup`: either a segment the writer
/// copied aside before overwriting, or a full image the user dumped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RollbackEntry {
    pub name: String,
    /// Partition this belongs to, without the slot suffix.
    pub disk: String,
    pub offset: u64,
    pub len: u64,
    pub path: String,
    /// Checksum recorded next to the bytes; empty when there is none.
    pub sha256: String,
    /// A whole partition image rather than a segment.
    pub image: bool,
}

#[derive(Clone, Debug)]
pub struct Package {
    pub name: Cow<'static, str>,
    pub kind: &'static str,
    pub size: u64,
    pub verified: bool,
    pub note: Txt,
}

impl Package {
    /// Whether this package carries a delta payload.
    ///
    /// The mock data says so in its note; the real path learns it from the
    /// manifest (`vela_host::package::PackageFacts::is_delta`), which is why
    /// this deliberately reads the note instead of adding a second truth.
    pub fn is_delta(&self) -> bool {
        self.note.get(crate::Lang::Zh).contains("增量")
            || self.note.get(crate::Lang::En).contains("delta")
    }
}

/// One kind of thing you can install: an official OTA, a GSI, a third-party
/// ROM, a single partition image, or a rootfs for the multi-system module.
#[derive(Clone, Debug)]
pub struct Source {
    pub id: &'static str,
    pub label: Txt,
    /// One line explaining what this source writes where.
    pub hint: Txt,
    pub packages: Vec<Package>,
}

/// How a system is booted, which decides whether Vela may switch to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemKind {
    /// A/B slot (the stock system).
    Slot,
    /// Rootfs image inside `/data` (the old second-system design).
    File,
    /// Android's Dynamic System Updates guest; switched outside Vela for now.
    Dsu,
}

/// A bootable system on the device: the stock one in a slot, a rootfs file in
/// /data, or a DSU guest. Any number of them; the boot target picks which one.
#[derive(Clone, Debug)]
pub struct System {
    pub name: Txt,
    pub sub: Txt,
    /// Human size, kept as text because a file-backed system's size is a
    /// number the user picks (see `State::rootfs_gb`).
    pub size: String,
    /// Letter shown on the tile: A / B for slots, L / P for rootfs images.
    pub badge: &'static str,
    pub note: Txt,
    pub level: Level,
    pub active: bool,
    pub kind: SystemKind,
    /// Which A/B slot it boots from (0 = A, 1 = B).
    pub slot: u8,
    /// True when the system is a file inside `/data`, so its size is a number
    /// the user can pick (as opposed to a fixed partition set).
    pub file_backed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Info,
    Ok,
    Warn,
    Err,
    Cmd,
}

#[derive(Clone, Debug)]
pub struct LogLine {
    pub level: Level,
    pub text: Txt,
}

#[derive(Clone, Debug)]
pub struct Tool {
    pub icon: Icon,
    pub title: Txt,
    pub sub: Txt,
    /// Small badge on the tile, e.g. "8.4 GB" or "online".
    pub badge: Txt,
    pub accent: usize,
}

#[derive(Clone, Debug)]
pub struct Setting {
    pub icon: Icon,
    pub title: Txt,
    pub value: Txt,
    pub toggle: Option<bool>,
}

/// One finding of the read-only diagnostic pass.
#[derive(Clone, Debug)]
pub struct TriageCheck {
    pub level: Level,
    pub title: Txt,
    pub detail: Txt,
    /// Raw reading the verdict is based on.
    pub evidence: Txt,
}

/// One hop of the boot chain: boot -> init_boot -> vbmeta -> verity -> system.
#[derive(Clone, Debug)]
pub struct ChainLink {
    pub name: &'static str,
    pub level: Level,
    pub note: Txt,
}

/// One entry of the change ledger. The phone fills these in from
/// `/data/vela/ledger.log`, so every field is owned.
#[derive(Clone, Debug)]
pub struct Change {
    pub time: String,
    pub action: Txt,
    pub target: String,
    pub size: String,
    /// Short hash of what is on disk now; empty when it was not measured.
    pub hash: String,
    pub source: Txt,
    pub reversible: bool,
}

/// A point the ledger can be rolled back to.
#[derive(Clone, Debug)]
pub struct Checkpoint {
    pub time: &'static str,
    pub label: Txt,
    pub size: &'static str,
    pub current: bool,
}

/// One step of a pending write plan (dry run).
#[derive(Clone, Debug)]
pub struct PlanStep {
    pub part: String,
    pub action: Txt,
    pub bytes: u64,
    pub level: Level,
    pub note: Txt,
}

/// What a recipe's signature turned out to be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SigState {
    /// No signature came with the file.
    Unsigned,
    /// The signature matches the key this build trusts.
    Verified,
    /// A signature is there but it is not for this file, or not from that key.
    Bad,
}

/// A recovery flow kept as a file: readable, reviewable, and signed.
#[derive(Clone, Debug)]
pub struct RecipeFile {
    pub name: Txt,
    /// The path as it appears on the command line, or on the phone.
    pub file: Cow<'static, str>,
    pub steps: usize,
    /// Only [`SigState::Verified`] recipes may be executed.
    pub sig: SigState,
    pub summary: Txt,
    /// The file as it is on disk, so the plan is built from the same bytes the
    /// signature was checked against.
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FetchState {
    /// Nothing is moving yet; the plan is on screen.
    Planning,
    Running,
    /// Bytes are all here and the hash is being checked; nothing has landed yet.
    Verifying,
    Done,
    /// The user stopped it; the `.part` file stays for the next try.
    Paused,
    /// It broke; the `.part` file stays and `error` says why.
    Failed,
}

impl FetchState {
    pub fn busy(self) -> bool {
        matches!(self, FetchState::Running | FetchState::Verifying)
    }

    pub fn label(self) -> Txt {
        match self {
            FetchState::Planning => Txt::new("待开始", "ready"),
            FetchState::Running => Txt::new("下载中", "downloading"),
            FetchState::Verifying => Txt::new("校验中", "verifying"),
            FetchState::Done => Txt::new("已落盘", "landed"),
            FetchState::Paused => Txt::new("已暂停", "paused"),
            FetchState::Failed => Txt::new("失败", "failed"),
        }
    }
}

/// One file on its way in from the network.
///
/// This mirrors `vela_host::fetch::FetchPlan` but deliberately holds no
/// transport: the renderer only ever sees numbers, and the actual download
/// happens in the host process (or, on device, in the net module).
#[derive(Clone, Debug)]
pub struct Fetch {
    pub name: Txt,
    pub url: Cow<'static, str>,
    /// Always under /data — a download never touches a raw partition.
    pub dest: Cow<'static, str>,
    pub total: u64,
    pub have: u64,
    /// Measured MiB/s, kept for the readout (0 = unknown).
    pub speed: u32,
    pub sha256: Cow<'static, str>,
    pub state: FetchState,
    /// Why it failed, when it did.
    pub error: Cow<'static, str>,
    /// Set only after the hash matched — the single line between
    /// "downloaded" and "safe to write".
    pub verified: bool,
}

impl Fetch {
    pub fn progress(&self) -> f32 {
        if self.total == 0 {
            0.0
        } else {
            (self.have as f64 / self.total as f64) as f32
        }
    }

    pub fn eta_secs(&self) -> u32 {
        let left = self.total.saturating_sub(self.have);
        if self.speed == 0 {
            return 0;
        }
        (left / (self.speed as u64 * 1024 * 1024)).min(9_999) as u32
    }
}

/// One network the radio can see.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WifiNetwork {
    pub ssid: String,
    /// dBm, as the supplicant reports it.
    pub signal: i32,
    /// 0..=4 bars.
    pub bars: u8,
    pub secured: bool,
}

#[derive(Clone, Debug)]
pub struct Wifi {
    /// False until something actually reads the network state.
    pub known: bool,
    pub enabled: bool,
    pub connected: bool,
    pub ssid: Txt,
    pub ip: Cow<'static, str>,
    /// 0..=4 bars.
    pub signal: u8,
    /// A radio and a supplicant were found. Without them nothing can connect,
    /// and `reason` says which piece is missing.
    pub available: bool,
    pub reason: Cow<'static, str>,
    /// What the last scan saw.
    pub networks: Vec<WifiNetwork>,
    pub scanning: bool,
    pub connecting: bool,
    /// Why the last attempt failed.
    pub error: Cow<'static, str>,
    /// Which network in the list is selected.
    pub selected: usize,
    /// The Wi-Fi page is open.
    pub show: bool,
    /// The password step is on screen for the selected network.
    pub typing: bool,
    /// The password being typed for the selected network.
    pub psk: String,
}

/// What Android's Dynamic System Updates knows about the guest system.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DsuState {
    #[default]
    Unknown,
    Absent,
    Installed,
    Running,
    Disabled,
}

#[derive(Clone, Debug)]
pub struct State {
    pub device: Cow<'static, str>,
    pub codename: Cow<'static, str>,
    pub soc: Cow<'static, str>,
    pub firmware: Cow<'static, str>,
    pub avb: bool,
    pub fbe: bool,
    pub dsu: DsuState,
    /// First tap armed a DSU wipe; the next tap actually runs it.
    pub dsu_wipe_confirm: bool,
    /// A background `gsi_tool install` is running.
    pub dsu_installing: bool,
    /// GSI file found in /data/vela/in, if any.
    pub dsu_image: Option<Cow<'static, str>>,
    pub slot: u8,
    pub battery: u8,
    pub charging: bool,
    pub temp_c: f32,
    pub temp_hist: [f32; 28],
    pub storage_used: u64,
    pub storage_total: u64,
    pub ram_used: u64,
    pub ram_total: u64,
    pub uptime: Cow<'static, str>,
    pub time: Cow<'static, str>,
    /// Install sources; the active one drives the package list.
    pub sources: Vec<Source>,
    pub source: usize,
    /// Bootable systems, newest first.
    pub systems: Vec<System>,
    pub log: Vec<LogLine>,
    pub tools: Vec<Tool>,
    /// Live recovery connection state and the read-only kernel log.
    pub adb_running: bool,
    pub usb_config: Cow<'static, str>,
    pub kernel_log: Vec<String>,
    pub show_kernel_log: bool,
    /// IANA zone for the clock; recovery cannot read Android's encrypted one,
    /// so Vela keeps its own choice in `/metadata/vela/timezone`.
    pub timezone: Cow<'static, str>,
    pub show_timezone: bool,
    /// Power panel opened from Settings: where the device boots next, or off.
    pub show_power: bool,
    /// Read-only file browser opened from Tools.
    pub show_files: bool,
    pub files_path: Cow<'static, str>,
    pub files: Vec<FileEntry>,
    pub files_error: Option<String>,
    /// Whether /data is actually decrypted and mounted in this recovery.
    pub data_mounted: bool,
    /// Lines from the `/data` unlock attempt, in the order the chain ran.
    pub fbe_lines: Vec<String>,
    /// Why the unlock stopped early, when it did.
    pub fbe_error: Option<String>,
    /// Terminal overlay opened from Tools.
    pub show_terminal: bool,
    /// Terminal output, oldest first.
    pub term_lines: Vec<String>,
    /// Command being typed on the on-screen keyboard.
    pub term_input: String,
    /// The keyboard is in upper case.
    pub term_caps: bool,
    /// A command is still running on the phone.
    pub term_busy: bool,
    /// Shell the phone-side runner found; empty when this recovery has none.
    pub term_shell: Cow<'static, str>,
    /// Filesystem check/repair overlay opened from Tools.
    pub show_fsck: bool,
    /// Where the last exported report landed, as the phone wrote it.
    pub export_path: Option<String>,
    /// Size of that file, so the page shows a real number.
    pub export_bytes: Option<u64>,
    /// Filesystems the phone reported, and whether each one is mounted.
    pub fsck_targets: Vec<FsckTarget>,
    pub fsck_selected: usize,
    /// A check or repair is running on the phone.
    pub fsck_running: bool,
    /// First tap armed a repair; the next tap actually writes to the disk.
    pub fsck_repair_confirm: bool,
    /// The last run was a repair rather than a read-only check.
    pub fsck_repair: bool,
    /// Output of the last run, oldest first.
    pub fsck_lines: Vec<String>,
    /// Exit code of the last run, once one has finished.
    pub fsck_exit: Option<i32>,
    pub fsck_error: Option<String>,

    /// `/data` unlock overlay opened from Tools.
    pub show_fbe: bool,

    /// Storage overview overlay opened from Tools.
    pub show_storage: bool,
    /// One row per volume worth showing, already ordered by the phone.
    pub storage: Vec<StorageRow>,
    pub storage_error: Option<String>,

    /// Backup / restore overlay opened from Tools.
    pub show_backup: bool,
    /// False dumps a partition into `/data/vela/backup`, true writes one back.
    pub backup_restore: bool,
    pub backup_parts: Vec<BackupPart>,
    pub backup_files: Vec<BackupFile>,
    /// Page of the list on screen; one page is `BACKUP_PAGE` rows.
    pub backup_page: usize,
    /// Index into the list of the current mode, not into the page.
    pub backup_selected: usize,
    /// First tap armed a restore; the next tap writes to the partition.
    pub backup_confirm: bool,
    pub backup_running: bool,
    pub backup_written: u64,
    pub backup_total: u64,
    /// What the last run printed, oldest first.
    pub backup_lines: Vec<String>,
    pub backup_error: Option<String>,
    /// USB / ADB overlay opened from Tools.
    pub show_usb: bool,
    /// Modes this phone's gadget can be asked for, e.g. `adb`, `mtp,adb`.
    pub usb_modes: Vec<String>,
    /// Mode the phone is on right now, as `sys.usb.state` reports it.
    pub usb_state: Cow<'static, str>,
    /// Whether init on this recovery knows an `adbd` service.
    pub usb_adb_service: bool,
    pub usb_selected: usize,
    pub usb_running: bool,
    /// What the last switch printed, oldest first.
    pub usb_lines: Vec<String>,
    pub usb_error: Option<String>,
    /// Rollback pool on the ledger page: what the writer copied aside.
    pub rollback_entries: Vec<RollbackEntry>,
    pub rollback_page: usize,
    pub rollback_selected: usize,
    /// First tap armed a rollback; the next tap writes the blocks back.
    pub rollback_confirm: bool,
    pub rollback_running: bool,
    /// What the last rollback printed, oldest first.
    pub rollback_lines: Vec<String>,
    pub rollback_error: Option<String>,
    pub settings: Vec<Setting>,
    pub progress: f32,
    pub progress_written: u64,
    pub progress_total: u64,
    pub progress_speed: &'static str,
    pub progress_eta_secs: u32,
    pub progress_parts: u32,
    /// Read-only diagnostic findings.
    pub triage: Vec<TriageCheck>,
    /// Boot chain, in boot order.
    pub chain: Vec<ChainLink>,
    /// Newest first.
    pub changes: Vec<Change>,
    /// Newest first.
    pub checkpoints: Vec<Checkpoint>,
    /// Pending install plan.
    pub plan: Vec<PlanStep>,
    /// Focused element index for the physical-key cursor (usize::MAX = none).
    pub focus: usize,
    /// The ring is for key navigation; a touch never shows it.
    pub focus_visible: bool,
    /// Package highlighted in the install list.
    pub selected_pkg: usize,
    /// "Verify SHA-256 after write" option.
    pub install_verify: bool,
    /// "Reboot when finished" option.
    pub install_reboot: bool,
    /// Slot the next reset boots into (0 = A, 1 = B).
    pub boot_target: u8,
    /// First tap on "switch system" armed the reboot; the next one runs it.
    pub boot_switch_confirm: bool,
    /// Space verdict for the selected package against the shared super budget.
    pub plan_risk: PlanRisk,
    /// Bytes of original data the plan keeps so it can be undone.
    pub plan_backup: u64,
    /// How long the plan is expected to take.
    pub plan_eta_secs: u32,
    /// Recipes available on the host side, or scanned from the phone.
    pub recipes: Vec<RecipeFile>,
    /// The phone scanned `/data/vela/recipes`; the bundled demo list is then
    /// not used.
    pub recipes_from_disk: bool,
    /// Which recipe is selected (0 when there is none).
    pub recipe: usize,
    /// `Some(state)` when the current plan came from a recipe file.
    pub plan_from_recipe: Option<SigState>,
    /// Real file, but this build only previews the plan; the UI must not write.
    pub plan_preview_only: bool,
    /// The preview is narrow enough for the first real write path: one raw
    /// image, one inactive-slot physical partition.
    pub plan_apply_allowed: bool,
    /// The plan touches super/logical partitions, which this build refuses.
    pub plan_super_locked: bool,
    /// Target partition shown on the confirmation button.
    pub plan_apply_target: Option<Cow<'static, str>>,
    /// Why the plan may not be written, in the gate's own words.
    pub plan_apply_refusal: Cow<'static, str>,
    /// First tap armed a real write; the next tap executes it.
    pub plan_apply_confirm: bool,
    /// Background physical write is running.
    pub apply_running: bool,
    /// Partition the background write is targeting.
    pub apply_target: Option<Cow<'static, str>>,
    /// Network state and what is coming in over it.
    pub wifi: Wifi,
    /// Newest first; `fetches[0]` is the active one.
    pub fetches: Vec<Fetch>,
    /// Which card carries the controls.
    pub fetch_selected: usize,
    /// The phone read the queue from disk; the demo simulation is then off.
    pub fetches_from_disk: bool,
    /// The "add a download" overlay is open.
    pub show_url: bool,
    /// The font families the interface is drawn with, for the About card.
    pub fonts_note: Cow<'static, str>,
    /// What the user typed: the URL, and the SHA-256 when they have one.
    pub url_input: String,
    pub url_sha: String,
    /// Which of the two fields the keyboard types into.
    pub url_field: u8,
    /// Name of the file that was downloaded and verified on this page, if any.
    /// The install page uses it to say where a package came from.
    pub fetched: Option<Cow<'static, str>>,
    /// Size picked for the second system's rootfs image, in GiB.
    pub rootfs_gb: u32,
    /// Lower bound the size control allows.
    pub rootfs_min_gb: u32,
    /// Upper bound the size control allows (bounded by `/data` free space).
    pub rootfs_max_gb: u32,
    /// Free space on `/data`, the only place a rootfs image is ever written.
    pub data_free: u64,
    pub super_free: u64,
    /// Transient message shown above the nav bar.
    pub toast: Option<Toast>,
}

impl State {
    /// Bytes the rootfs image will take once created.
    pub fn rootfs_bytes(&self) -> u64 {
        self.rootfs_gb as u64 * 1024 * 1024 * 1024
    }

    /// Where the size knob sits in its range, 0.0..=1.0.
    pub fn rootfs_frac(&self) -> f32 {
        let span = self.rootfs_max_gb.saturating_sub(self.rootfs_min_gb);
        if span == 0 {
            return 0.0;
        }
        let used = self.rootfs_gb.saturating_sub(self.rootfs_min_gb);
        used as f32 / span as f32
    }
}

/// Result of checking a package against what `super` can still take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanRisk {
    /// Fits with room to spare.
    Ok { free: u64 },
    /// Fits, but leaves the partition under its 2% reserve.
    Tight { free: u64, total: u64, size: u64 },
    /// Does not fit at all.
    NoSpace { free: u64, size: u64 },
    /// The rootfs image would not fit on /data.
    NoDataSpace { free: u64, size: u64 },
    /// The plan names a partition this device does not have.
    Missing,
    /// A delta payload: patches against an image that must already be there.
    Delta,
}

impl PlanRisk {
    /// True when the plan must not be run at all.
    pub fn blocked(self) -> bool {
        matches!(
            self,
            PlanRisk::NoSpace { .. }
                | PlanRisk::NoDataSpace { .. }
                | PlanRisk::Missing
                | PlanRisk::Delta
        )
    }
}

/// Short-lived message at the bottom of the screen.
#[derive(Clone, Debug)]
pub struct Toast {
    /// Already resolved to the language that was active when it appeared.
    pub text: String,
    pub level: Level,
    /// Remaining milliseconds before it disappears.
    pub ttl: f32,
}

impl Toast {
    pub fn new(text: String, level: Level) -> Self {
        Self {
            text,
            level,
            ttl: 2600.0,
        }
    }
}

impl State {
    pub fn mock() -> Self {
        let mut hist = [0f32; 28];
        let base = [
            33.0f32, 34.0, 35.5, 37.0, 36.2, 35.0, 34.4, 33.8, 34.6, 36.4, 38.1, 39.0, 37.6, 36.0,
            35.2, 34.8, 35.6, 36.9, 37.4, 36.1, 35.0, 34.2, 33.9, 34.7, 35.9, 36.6, 35.4, 34.1,
        ];
        hist.copy_from_slice(&base);

        Self {
            device: "Xiaomi 17 Ultra".into(),
            codename: "nezha".into(),
            soc: "SM8850".into(),
            firmware: "OS3.0.7.0.WOACNXM".into(),
            avb: false,
            fbe: true,
            dsu: DsuState::Unknown,
            dsu_wipe_confirm: false,
            dsu_installing: false,
            dsu_image: None,
            slot: 1,
            battery: 68,
            charging: true,
            temp_c: 34.1,
            temp_hist: hist,
            storage_used: 219_902_325_760,
            storage_total: 512_110_190_592,
            ram_used: 7_842_594_816,
            ram_total: 12_884_901_888,
            uptime: "00:04:12".into(),
            time: "09:41".into(),
            sources: vec![Source {
                id: "local",
                label: Txt::new("本地包", "Local"),
                hint: Txt::new(
                    "扫描 /data/vela/in · 当前只读预演",
                    "scan /data/vela/in · preview only",
                ),
                packages: Vec::new(),
            }],
            source: 0,
            systems: vec![
                System {
                    name: Txt::new("官方系统", "Stock system"),
                    sub: Txt::new("OS3.0.7.0 · slot a", "OS3.0.7.0 · slot a"),
                    size: "6.0 GiB".to_string(),
                    badge: "A",
                    note: Txt::new("只读 · 未改动", "read only · untouched"),
                    level: Level::Ok,
                    active: false,
                    kind: SystemKind::Slot,
                    slot: 0,
                    file_backed: false,
                },
                System {
                    name: Txt::new("LineageOS 22.1", "LineageOS 22.1"),
                    sub: Txt::new(
                        "/data/vela/rootfs/lineage.img · slot b",
                        "/data/vela/rootfs/lineage.img · slot b",
                    ),
                    size: "4.2 GB".to_string(),
                    badge: "L",
                    note: Txt::new("journal 正常 · 可回滚", "journal ok · reversible"),
                    level: Level::Ok,
                    active: true,
                    kind: SystemKind::File,
                    slot: 1,
                    file_backed: true,
                },
                System {
                    name: Txt::new("postmarketOS · Phosh", "postmarketOS · Phosh"),
                    sub: Txt::new(
                        "/data/vela/rootfs/pmos.img · slot b",
                        "/data/vela/rootfs/pmos.img · slot b",
                    ),
                    size: "4.4 GB".to_string(),
                    badge: "P",
                    note: Txt::new("未完成初始化（缺固件）", "init incomplete · firmware missing"),
                    level: Level::Warn,
                    active: false,
                    kind: SystemKind::File,
                    slot: 1,
                    file_backed: true,
                },
            ],
            log: vec![
                LogLine {
                    level: Level::Cmd,
                    text: Txt::new(
                        "vela install --slot b --verify sha256",
                        "vela install --slot b --verify sha256",
                    ),
                },
                LogLine {
                    level: Level::Info,
                    text: Txt::new(
                        "解析安装包 6.0 GiB / 14 个分区",
                        "parsing package · 6.0 GiB / 14 partitions",
                    ),
                },
                LogLine {
                    level: Level::Ok,
                    text: Txt::new("sha256 校验通过", "sha256 verified"),
                },
                LogLine {
                    level: Level::Info,
                    text: Txt::new("写入 boot_b 100.0 MiB", "writing boot_b · 100.0 MiB"),
                },
                LogLine {
                    level: Level::Info,
                    text: Txt::new(
                        "写入 super_b 2.8 GiB · 952 MiB/s",
                        "writing super_b · 2.8 GiB at 952 MiB/s",
                    ),
                },
                LogLine {
                    level: Level::Warn,
                    text: Txt::new(
                        "super_b 空闲 41 MiB, 已跳过 vbmeta",
                        "super_b only 41 MiB free, vbmeta skipped",
                    ),
                },
                LogLine {
                    level: Level::Info,
                    text: Txt::new("写入 userdata 1.9 GiB", "writing userdata · 1.9 GiB"),
                },
                LogLine {
                    level: Level::Ok,
                    text: Txt::new(
                        "product_b 写入完成 · 校验通过",
                        "product_b written · checksum ok",
                    ),
                },
                LogLine {
                    level: Level::Info,
                    text: Txt::new("同步缓存缓冲 · 等待落盘", "flushing buffers · waiting on disk"),
                },
            ],
            tools: vec![                Tool {
                    icon: Icon::Backup,
                    title: Txt::new("备份与恢复", "Backup"),
                    sub: Txt::new("镜像 + 校验", "image + checksum"),
                    badge: Txt::new("", ""),
                    accent: 0,
                },
                Tool {
                    icon: Icon::Files,
                    title: Txt::new("文件管理", "Files"),
                    sub: Txt::new("只读浏览", "read-only"),
                    badge: Txt::new("", ""),
                    accent: 1,
                },
                Tool {
                    icon: Icon::Terminal,
                    title: Txt::new("终端", "Terminal"),
                    sub: Txt::new("只读 shell", "read-only shell"),
                    badge: Txt::new("", ""),
                    accent: 2,
                },
                Tool {
                    icon: Icon::Usb,
                    title: Txt::new("USB 连接", "USB link"),
                    sub: Txt::new("ADB · 功能组合", "ADB, functions"),
                    badge: Txt::new("", ""),
                    accent: 0,
                },
                Tool {
                    icon: Icon::Shield,
                    title: Txt::new("FBE 解密", "FBE unlock"),
                    sub: Txt::new("加密诊断", "diagnose"),
                    badge: Txt::new("", ""),
                    accent: 1,
                },
                Tool {
                    icon: Icon::Wrench,
                    title: Txt::new("分区修复", "fsck"),
                    sub: Txt::new("先只读检查", "check, then repair"),
                    badge: Txt::new("", ""),
                    accent: 2,
                },
                Tool {
                    icon: Icon::Chip,
                    title: Txt::new("内核日志", "Kernel log"),
                    sub: Txt::new("只读 dmesg", "read-only dmesg"),
                    badge: Txt::new("", ""),
                    accent: 0,
                },
                Tool {
                    icon: Icon::Storage,
                    title: Txt::new("存储概览", "Storage"),
                    sub: Txt::new("容量 · 挂载点", "sizes, mounts"),
                    badge: Txt::new("", ""),
                    accent: 1,
                },
            ],
            adb_running: false,
            usb_config: "—".into(),
            kernel_log: Vec::new(),
            show_kernel_log: false,
            timezone: "UTC".into(),
            show_timezone: false,
            show_power: false,
            show_files: false,
            files_path: "/".into(),
            files: Vec::new(),
            files_error: None,
            data_mounted: false,
            fbe_lines: Vec::new(),
            fbe_error: None,
            show_terminal: false,
            term_lines: Vec::new(),
            term_input: String::new(),
            term_caps: false,
            term_busy: false,
            term_shell: "".into(),
            show_fsck: false,
            export_path: None,
            export_bytes: None,
            fsck_targets: Vec::new(),
            fsck_selected: 0,
            fsck_running: false,
            fsck_repair_confirm: false,
            fsck_repair: false,
            fsck_lines: Vec::new(),
            fsck_exit: None,
            fsck_error: None,
            show_fbe: false,
            show_storage: false,
            storage: Vec::new(),
            storage_error: None,
            show_backup: false,
            backup_restore: false,
            backup_parts: Vec::new(),
            backup_files: Vec::new(),
            backup_page: 0,
            backup_selected: 0,
            backup_confirm: false,
            backup_running: false,
            backup_written: 0,
            backup_total: 0,
            backup_lines: Vec::new(),
            backup_error: None,
            show_usb: false,
            usb_modes: Vec::new(),
            usb_state: "—".into(),
            usb_adb_service: false,
            usb_selected: 0,
            usb_running: false,
            usb_lines: Vec::new(),
            usb_error: None,
            rollback_entries: Vec::new(),
            rollback_page: 0,
            rollback_selected: 0,
            rollback_confirm: false,
            rollback_running: false,
            rollback_lines: Vec::new(),
            rollback_error: None,
            settings: vec![
                Setting {
                    icon: Icon::Shield,
                    title: Txt::new("语言 / Language", "Language"),
                    value: Txt::new("中文 / English", "Chinese / English"),
                    toggle: None,
                },
                Setting {
                    icon: Icon::Wifi,
                    title: Txt::new("无线网络", "Wireless"),
                    value: Txt::new("未读取", "not read"),
                    toggle: None,
                },
                Setting {
                    icon: Icon::Clock,
                    title: Txt::new("时区", "Time zone"),
                    value: Txt::new("UTC", "UTC"),
                    toggle: None,
                },
                Setting {
                    icon: Icon::Power,
                    title: Txt::new("重启设备", "Reboot device"),
                    value: Txt::new("系统 · 引导器 · 关机", "system, boot, off"),
                    toggle: None,
                },
            ],
            progress: 0.42,
            progress_written: 2_452_109_312,
            progress_total: 6_442_450_944,
            progress_speed: "912 MiB/s",
            progress_eta_secs: 72,
            progress_parts: 14,
            triage: vec![
                TriageCheck {
                    level: Level::Warn,
                    title: Txt::new("super_b 剩余空间不足", "super_b is nearly full"),
                    detail: Txt::new(
                        "动态分区只剩 41 MiB，下次整包更新会失败。",
                        "Only 41 MiB left in the dynamic partition; the next full update will fail.",
                    ),
                    evidence: Txt::new(
                        "super_b · 空闲 41 MiB / 4.0 GiB · 预留 2%",
                        "super_b · free 41 MiB / 4.0 GiB · reserve 2%",
                    ),
                },
                TriageCheck {
                    level: Level::Warn,
                    title: Txt::new("vbmeta 已关闭校验", "vbmeta verification is off"),
                    detail: Txt::new(
                        "为写入第三方补丁关闭了 AVB，OTA 前必须恢复。",
                        "AVB was turned off to flash a patched boot image; restore it before OTA.",
                    ),
                    evidence: Txt::new(
                        "vbmeta_b · flags 0x3 · 校验已关",
                        "vbmeta_b · flags 0x3 · verify off",
                    ),
                },
                TriageCheck {
                    level: Level::Ok,
                    title: Txt::new("槽位与启动计数一致", "slot and boot count agree"),
                    detail: Txt::new(
                        "当前 slot b，开机计数 3/5，未触发回退。",
                        "On slot b, boot count 3/5, rollback not triggered.",
                    ),
                    evidence: Txt::new(
                        "misc · bootcount 3 / max 5 · slot_suffix _b",
                        "misc · bootcount 3 / max 5 · slot_suffix _b",
                    ),
                },
            ],
            chain: vec![
                ChainLink {
                    name: "boot",
                    level: Level::Ok,
                    note: Txt::new("已签名", "signed"),
                },
                ChainLink {
                    name: "init_boot",
                    level: Level::Ok,
                    note: Txt::new("已修改", "patched"),
                },
                ChainLink {
                    name: "vbmeta",
                    level: Level::Warn,
                    note: Txt::new("校验关闭", "avb off"),
                },
                ChainLink {
                    name: "verity",
                    level: Level::Ok,
                    note: Txt::new("已映射", "mapped"),
                },
                ChainLink {
                    name: "system",
                    level: Level::Ok,
                    note: Txt::new("可挂载", "mountable"),
                },
            ],
            // the ledger is read from `/data/vela/ledger.log` on the phone; the
            // host preview fills it through `vela_core::parse_ledger_line`
            changes: Vec::new(),
            checkpoints: vec![
                Checkpoint {
                    time: "09:38",
                    label: Txt::new("写入补丁之后", "after patched boot"),
                    size: "96.5 MiB",
                    current: true,
                },
                Checkpoint {
                    time: "09:30",
                    label: Txt::new("写入补丁之前", "before patched boot"),
                    size: "96.5 MiB",
                    current: false,
                },
                Checkpoint {
                    time: "09:10",
                    label: Txt::new("导入安装包之前", "before package import"),
                    size: "—",
                    current: false,
                },
            ],
            plan: vec![
                PlanStep {
                    part: "boot_b".to_string(),
                    action: Txt::new("镜像写入", "write image"),
                    bytes: 100_663_296,
                    level: Level::Ok,
                    note: Txt::new("可回滚 · 已备份原块", "reversible · block backed up"),
                },
                PlanStep {
                    part: "super_b".to_string(),
                    action: Txt::new("镜像写入", "write image"),
                    bytes: 3_005_185_228,
                    level: Level::Warn,
                    note: Txt::new("空间紧 · 剩 41 MiB", "tight · 41 MiB left"),
                },
                PlanStep {
                    part: "userdata".to_string(),
                    action: Txt::new("解压覆盖", "extract over"),
                    bytes: 2_040_109_056,
                    level: Level::Ok,
                    note: Txt::new("保留 /data/vela", "keeps /data/vela"),
                },
            ],
            focus: usize::MAX,
            focus_visible: false,
            selected_pkg: 0,
            install_verify: true,
            install_reboot: false,
            boot_target: 1,
            boot_switch_confirm: false,
            plan_risk: PlanRisk::Ok { free: 0 },
            plan_backup: 0,
            plan_eta_secs: 0,
            recipes: Vec::new(),
            recipes_from_disk: false,
            recipe: 0,
            plan_from_recipe: None,
            plan_preview_only: false,
            plan_apply_allowed: false,
            plan_super_locked: false,
            plan_apply_target: None,
            plan_apply_refusal: Cow::Borrowed(""),
            plan_apply_confirm: false,
            apply_running: false,
            apply_target: None,
            wifi: Wifi {
                known: false,
                enabled: false,
                connected: false,
                ssid: Txt::new("未读取", "not read"),
                ip: "—".into(),
                available: false,
                reason: Cow::Borrowed(""),
                networks: Vec::new(),
                scanning: false,
                connecting: false,
                error: Cow::Borrowed(""),
                selected: 0,
                show: false,
                typing: false,
                psk: String::new(),
                signal: 0,
            },
            fetches: vec![
                Fetch {
                    name: Txt::new("OS3.0.7.0.WOACNXM.zip", "OS3.0.7.0.WOACNXM.zip"),
                    url: Cow::Borrowed("https://ota.example/nezha/OS3.0.7.0.zip"),
                    dest: Cow::Borrowed("/data/vela/in/OS3.0.7.0.zip"),
                    total: 6_442_450_944,
                    have: 2_147_483_648,
                    speed: 912,
                    sha256: Cow::Borrowed("6c672177b14e…"),
                    state: FetchState::Running,
                    error: Cow::Borrowed(""),
                    verified: false,
                },
                Fetch {
                    name: Txt::new("lineage-22.1-nezha.zip", "lineage-22.1-nezha.zip"),
                    url: Cow::Borrowed("https://mirror.example/lineage/nezha-22.1.zip"),
                    dest: Cow::Borrowed("/data/vela/in/lineage-22.1-nezha.zip"),
                    total: 2_040_109_056,
                    have: 2_040_109_056,
                    speed: 0,
                    sha256: Cow::Borrowed("3f9a…c21d"),
                    state: FetchState::Done,
                    error: Cow::Borrowed(""),
                    verified: true,
                },
            ],
            fetch_selected: 0,
            fetches_from_disk: false,
            show_url: false,
            fonts_note: Cow::Borrowed("MiSans · JetBrainsMono"),
            url_input: String::new(),
            url_sha: String::new(),
            url_field: 0,
            // the mock starts with nothing downloaded on this page
            fetched: None,
            // second system: 24 GiB picked out of the 96 GiB free on /data
            rootfs_gb: 24,
            rootfs_min_gb: 8,
            rootfs_max_gb: 96,
            data_free: 96 * 1024 * 1024 * 1024,
            super_free: 41 * 1024 * 1024,
            toast: None,
        }
    }

    /// Packages of the active install source.
    pub fn packages(&self) -> &[Package] {
        self.sources
            .get(self.source)
            .map(|s| s.packages.as_slice())
            .unwrap_or(&[])
    }

    /// Steps in the selected recipe (0 when there is none).
    pub fn recipe_steps(&self) -> usize {
        self.recipes.get(self.recipe).map(|r| r.steps).unwrap_or(0)
    }

    /// The source currently selected for install.
    pub fn source(&self) -> Option<&Source> {
        self.sources.get(self.source)
    }

    /// Storage used fraction, 0..1.
    pub fn storage_frac(&self) -> f32 {
        self.storage_used as f32 / self.storage_total as f32
    }

    pub fn ram_frac(&self) -> f32 {
        self.ram_used as f32 / self.ram_total as f32
    }
}

/// 1.5 GiB / 6.0 GiB style sizes, SI-ish (1024 based) with one decimal.
pub fn human_size(bytes: u64) -> String {
    const K: f64 = 1024.0;
    let b = bytes as f64;
    if b >= K * K * K {
        format!("{:.1} GiB", b / (K * K * K))
    } else if b >= K * K {
        format!("{:.0} MiB", b / (K * K))
    } else if b >= K {
        format!("{:.0} KiB", b / K)
    } else {
        format!("{} B", bytes)
    }
}

/// Byte count as a compact number, e.g. `128` (GiB implied).
pub fn gib(bytes: u64) -> u32 {
    (bytes as f64 / (1024.0 * 1024.0 * 1024.0)).round() as u32
}

/// Seconds as `MM:SS`, the only time format the panel ever shows.
pub fn mmss(secs: u32) -> String {
    format!("{:02}:{:02}", secs / 60, secs % 60)
}
