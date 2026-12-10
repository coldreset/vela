//! Vela interaction: one small state machine that turns taps and key presses
//! into page changes, focus moves and an install that actually progresses.
//!
//! It owns nothing platform specific, so the same code drives the host preview, the
//! host preview and (later) the device build.

use std::borrow::Cow;

use vela_core::{
    BackupFile, BackupPart, Change, DsuState, Fetch, FetchState, FsckTarget, Lang, Level, Package,
    RecipeFile, RollbackEntry, SigState, State, StorageKind, StorageRow, SystemKind, Toast, Txt,
    WifiNetwork, BACKUP_PAGE, ROLLBACK_PAGE,
};
use vela_host::device::DeviceSpec;
use vela_host::package::PackageFacts;
use vela_ui::action::{hit_at, Act, Hit};
use vela_ui::keyboard::{self, Key as BoardKey};
use vela_ui::screens;

pub mod live;

/// Physical keys the recovery maps: volume up/down move the cursor, power
/// confirms, back leaves. The demo adds left/right for tabs and `l` for the
/// language.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    Enter,
    Lang,
}

/// What the phone must do with the radio.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WifiCmd {
    Scan,
    Connect { ssid: String, psk: String },
    Forget { ssid: String },
}

/// What the phone must do to the download queue.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FetchCmd {
    /// Put a new download in the queue file, with the name it will land under.
    Add {
        url: String,
        sha256: String,
        dest: String,
    },
    /// Start or resume the entry at this index.
    Start(usize),
    Pause(usize),
    /// Remove the entry and its `.part` file.
    Drop(usize),
}

/// Commands only the phone-side binary can carry out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SystemCmd {
    DsuEnableOnce,
    DsuBootOnce,
    /// Leave the DSU guest and boot the stock system again.
    BootStock,
    DsuDisable,
    DsuWipe,
    /// Background `gsi_tool install` from this file.
    DsuInstall(String),
    /// Write one raw image into the inactive slot's physical partition.
    ApplyPackage(String),
    /// Run a signed recipe file: every step writes an inactive-slot physical
    /// partition with its original blocks kept.
    ApplyRecipe(String),
    /// Persist the clock's IANA zone in `/metadata/vela/timezone`.
    SetTimezone(String),
    Reboot,
    /// Reboot or power off: `system`, `bootloader`, `recovery` or `off`.
    PowerTo(&'static str),
}

/// One report the phone-side runner has to write to disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Export {
    /// File stem: `triage` or `plan`.
    pub stem: String,
    pub text: String,
}

/// One filesystem check the phone-side runner has to carry out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FsckCmd {
    pub device: String,
    pub fs: String,
    /// Write to the disk; false is a read-only check.
    pub repair: bool,
}

/// One dump or restore the phone-side runner has to carry out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackupCmd {
    pub part: String,
    /// Block device to read when dumping.
    pub device: String,
    /// Image to write back when restoring.
    pub path: String,
    pub restore: bool,
}

pub struct App {
    pub st: State,
    /// The device this app describes; the phone replaces the fixture with a probe.
    pub device: DeviceSpec,
    /// Facts for the real files in the local source, parallel to its packages.
    facts: Vec<PackageFacts>,
    /// Absolute path of the GSI candidate, when one was found.
    dsu_path: Option<String>,
    /// Directory the scanned packages came from.
    package_dir: String,
    /// Real super layout from lpdump, when the phone provided one.
    layout: Option<vela_host::lp::SuperLayout>,
    pub lang: Lang,
    /// Current page id, one of [`screens::PAGES`].
    pub page: &'static str,
    /// Write progress in 0..1 while the progress page is running.
    pub install: Option<f32>,
    /// Set when the user asked for an export; the phone-side runner takes it,
    /// writes the file and reports the path back.
    pub export: Option<Export>,
    /// Milliseconds spent in the "verifying" step of the active download.
    pub verify_ms: f32,
    /// True on the phone build; the host preview can show the page but not run it.
    system_cmds: bool,
    pending: Option<SystemCmd>,
    /// A directory the phone-side probe should list for the file browser.
    list_dir: Option<String>,
    /// A command the phone-side runner should run in the terminal.
    term_cmd: Option<String>,
    /// The phone should re-scan the filesystems it can check.
    fsck_scan: bool,
    /// A check or repair waiting for the phone-side runner.
    fsck_cmd: Option<FsckCmd>,
    /// The phone should re-scan the partitions and the backup folder.
    backup_scan: bool,
    /// A dump or restore waiting for the phone-side runner.
    backup_cmd: Option<BackupCmd>,
    /// The phone should re-read what its USB gadget can do.
    usb_scan: bool,
    /// A USB mode waiting for the phone-side runner.
    usb_cmd: Option<String>,
    /// The phone should re-read the rollback pool.
    rollback_scan: bool,
    /// A rollback waiting for the phone-side runner.
    rollback_cmd: Option<RollbackCmd>,
    /// The phone should re-read the change ledger.
    ledger_scan: bool,
    recipes_scan: bool,
    fetch_scan: bool,
    fetch_cmd: Option<FetchCmd>,
    package_scan: bool,
    kernel_log_scan: bool,
    /// The phone should re-read the block devices and their mount points.
    storage_scan: bool,
    wifi_cmd: Option<WifiCmd>,
}

/// One region to put back, as the phone-side runner needs it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RollbackCmd {
    pub disk: String,
    pub offset: u64,
    pub len: u64,
    pub path: String,
    pub sha256: String,
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}

impl App {
    pub fn new() -> Self {
        Self::with_device(live::device())
    }

    /// Build against a device read from the running phone; the host preview and
    /// host preview keep `new()` and its measured fixture.
    pub fn with_device(device: DeviceSpec) -> Self {
        let mut st = State::mock();
        live::init(&mut st, &device);
        Self {
            st,
            device,
            facts: Vec::new(),
            dsu_path: None,
            package_dir: "/data/vela/in".to_string(),
            layout: None,
            lang: Lang::Zh,
            page: "home",
            install: None,
            export: None,
            verify_ms: 0.0,
            system_cmds: false,
            pending: None,
            list_dir: None,
            term_cmd: None,
            fsck_scan: false,
            fsck_cmd: None,
            backup_scan: false,
            backup_cmd: None,
            usb_scan: false,
            usb_cmd: None,
            rollback_scan: false,
            rollback_cmd: None,
            ledger_scan: false,
            recipes_scan: false,
            fetch_scan: false,
            fetch_cmd: None,
            package_scan: false,
            kernel_log_scan: false,
            storage_scan: false,
            wifi_cmd: None,
        }
    }

    /// Called by the phone binary; host previews leave this false.
    pub fn enable_system_commands(&mut self) {
        self.system_cmds = true;
    }

    pub fn take_system_cmd(&mut self) -> Option<SystemCmd> {
        self.pending.take()
    }

    /// Hand a report to the phone-side runner. The page keeps saying "tap to
    /// write a file" until the runner reports the real path back.
    fn start_export(&mut self, stem: &str, text: String) {
        if !self.system_cmds {
            self.toast_s(
                "导出只在手机上执行".to_string(),
                "exports only run on the phone".to_string(),
                Level::Warn,
            );
            return;
        }
        self.st.export_path = None;
        self.st.export_bytes = None;
        self.export = Some(Export {
            stem: stem.to_string(),
            text,
        });
    }

    pub fn take_export(&mut self) -> Option<Export> {
        self.export.take()
    }

    /// The file is on disk: show where, and how big it really is.
    pub fn set_export_saved(&mut self, path: String, bytes: u64) {
        self.toast_s(
            format!("报告已写入 {path}"),
            format!("report written to {path}"),
            Level::Ok,
        );
        self.st.export_path = Some(path);
        self.st.export_bytes = Some(bytes);
    }

    pub fn set_export_failed(&mut self, why: String) {
        self.st.export_path = None;
        self.st.export_bytes = None;
        self.toast_s(
            format!("写不进报告：{why}"),
            format!("could not write the report: {why}"),
            Level::Err,
        );
    }

    /// The phone binary lists this directory and feeds the result back through
    /// [`App::set_files`]; the host preview leaves it unread.
    pub fn take_list_dir(&mut self) -> Option<String> {
        self.list_dir.take()
    }

    pub fn set_files(&mut self, path: String, entries: Vec<vela_core::FileEntry>) {
        self.st.files_path = path.into();
        self.st.files = entries;
        self.st.files_error = None;
    }

    pub fn set_files_error(&mut self, error: String) {
        self.st.files_error = Some(error);
    }

    /// The phone-side runner executes this command and feeds the output back.
    pub fn take_term_cmd(&mut self) -> Option<String> {
        self.term_cmd.take()
    }

    pub fn set_term_output(&mut self, lines: Vec<String>) {
        self.st.term_lines.extend(lines);
        self.trim_term();
        self.st.term_busy = false;
    }

    pub fn set_term_error(&mut self, error: String) {
        self.st.term_lines.push(error);
        self.trim_term();
        self.st.term_busy = false;
    }

    fn trim_term(&mut self) {
        const KEEP: usize = 200;
        if self.st.term_lines.len() > KEEP {
            let drop = self.st.term_lines.len() - KEEP;
            self.st.term_lines.drain(..drop);
        }
    }

    fn submit_term(&mut self) {
        let command = self.st.term_input.trim().to_string();
        if command.is_empty() {
            return;
        }
        self.st.term_input.clear();
        self.st.term_lines.push(format!("> {command}"));
        // the terminal looks, it never writes: every write goes through a flow
        // that backs up first and asks twice
        if let Err(why) = vela_host::term::check_read_only(&command) {
            self.st.term_lines.push(why.clone());
            self.toast_s(
                why,
                "this terminal is read-only: look, do not change".to_string(),
                Level::Warn,
            );
            self.trim_term();
            return;
        }
        if self.system_cmds {
            self.st.term_busy = true;
            self.term_cmd = Some(command);
        } else {
            let note = match self.lang {
                Lang::Zh => "仅在手机上执行",
                Lang::En => "runs on the phone only",
            };
            self.st.term_lines.push(note.to_string());
        }
        self.trim_term();
    }

    /// The phone re-reads which filesystems it can check; the host leaves it.
    pub fn take_fsck_scan(&mut self) -> bool {
        std::mem::take(&mut self.fsck_scan)
    }

    pub fn set_fsck_targets(&mut self, targets: Vec<FsckTarget>) {
        self.st.fsck_targets = targets;
        if self.st.fsck_selected >= self.st.fsck_targets.len() {
            self.st.fsck_selected = 0;
        }
    }

    pub fn take_fsck_cmd(&mut self) -> Option<FsckCmd> {
        self.fsck_cmd.take()
    }

    pub fn set_fsck_output(&mut self, code: i32, lines: Vec<String>) {
        self.st.fsck_lines = lines;
        self.st.fsck_exit = Some(code);
        self.st.fsck_error = None;
        self.st.fsck_running = false;
        self.ledger_scan = true;
    }

    pub fn set_fsck_error(&mut self, error: String) {
        self.st.fsck_error = Some(error);
        self.st.fsck_running = false;
    }

    /// Queue a run on the selected filesystem, or say why it is refused.
    fn start_fsck(&mut self, repair: bool) {
        let Some(target) = self.st.fsck_targets.get(self.st.fsck_selected).cloned() else {
            self.toast_s(
                "没有可检查的文件系统".to_string(),
                "no filesystem to check".to_string(),
                Level::Warn,
            );
            return;
        };
        if target.mounted {
            self.toast_s(
                format!("{} 已挂载，不能检查或修复", target.name),
                format!("{} is mounted; nothing may touch it", target.name),
                Level::Warn,
            );
            return;
        }
        if !self.system_cmds {
            self.toast_s(
                "检查只在手机上执行".to_string(),
                "checks only run on the phone".to_string(),
                Level::Warn,
            );
            return;
        }
        self.st.fsck_lines.clear();
        self.st.fsck_error = None;
        self.st.fsck_exit = None;
        self.st.fsck_repair = repair;
        self.st.fsck_running = true;
        self.st.fsck_repair_confirm = false;
        self.fsck_cmd = Some(FsckCmd {
            device: target.device,
            fs: target.fs,
            repair,
        });
    }

    /// The phone re-reads the partitions and the backup folder.
    pub fn take_backup_scan(&mut self) -> bool {
        std::mem::take(&mut self.backup_scan)
    }

    pub fn set_backup_scan(&mut self, parts: Vec<BackupPart>, files: Vec<BackupFile>) {
        self.st.backup_parts = parts;
        self.st.backup_files = files;
        self.st.backup_page = 0;
        self.st.backup_selected = 0;
        self.st.backup_confirm = false;
    }

    pub fn take_backup_cmd(&mut self) -> Option<BackupCmd> {
        self.backup_cmd.take()
    }

    pub fn backup_running(&self) -> bool {
        self.st.backup_running
    }

    /// The phone re-reads what its USB gadget supports.
    pub fn take_usb_scan(&mut self) -> bool {
        std::mem::take(&mut self.usb_scan)
    }

    pub fn set_usb_scan(&mut self, modes: Vec<String>, state: String, adb_service: bool) {
        let current = modes.iter().position(|m| *m == state);
        self.st.usb_modes = modes;
        self.st.usb_state = state.clone().into();
        self.st.usb_config = state.into();
        self.st.usb_adb_service = adb_service;
        self.st.usb_selected = current.unwrap_or(0);
    }

    pub fn take_usb_cmd(&mut self) -> Option<String> {
        self.usb_cmd.take()
    }

    pub fn set_usb_done(&mut self, lines: Vec<String>) {
        self.st.usb_lines = lines;
        self.st.usb_error = None;
        self.st.usb_running = false;
        // the gadget re-enumerates, so ask the phone what it ended up on
        self.usb_scan = true;
    }

    pub fn set_usb_error(&mut self, error: String) {
        self.st.usb_error = Some(error);
        self.st.usb_running = false;
    }

    /// Queue a USB mode switch, or say why it is refused.
    fn start_usb(&mut self) {
        if !self.system_cmds {
            self.toast_s(
                "USB 切换只在手机上执行".to_string(),
                "USB switching only runs on the phone".to_string(),
                Level::Warn,
            );
            return;
        }
        let Some(mode) = self.st.usb_modes.get(self.st.usb_selected).cloned() else {
            self.toast_s(
                "没有可切换的模式".to_string(),
                "no mode to switch to".to_string(),
                Level::Warn,
            );
            return;
        };
        if mode == self.st.usb_state.as_ref() {
            self.toast_s(
                format!("USB 已经是 {mode}"),
                format!("USB is already {mode}"),
                Level::Info,
            );
            return;
        }
        self.st.usb_lines.clear();
        self.st.usb_error = None;
        self.st.usb_running = true;
        self.usb_cmd = Some(mode);
    }

    /// The phone re-reads the rollback pool.
    pub fn take_rollback_scan(&mut self) -> bool {
        std::mem::take(&mut self.rollback_scan)
    }

    pub fn set_rollback_pool(&mut self, entries: Vec<RollbackEntry>) {
        self.st.rollback_entries = entries;
        self.st.rollback_page = 0;
        self.st.rollback_selected = 0;
        self.st.rollback_confirm = false;
    }

    pub fn take_rollback_cmd(&mut self) -> Option<RollbackCmd> {
        self.rollback_cmd.take()
    }

    pub fn set_rollback_done(&mut self, lines: Vec<String>) {
        self.st.rollback_lines = lines;
        self.st.rollback_error = None;
        self.st.rollback_running = false;
        // the write just landed, so the ledger has a new line
        self.ledger_scan = true;
    }

    pub fn set_rollback_error(&mut self, error: String) {
        self.st.rollback_error = Some(error);
        self.st.rollback_running = false;
    }

    /// Queue a rollback of the selected region, or say why it is refused.
    fn start_rollback(&mut self) {
        if !self.system_cmds {
            self.toast_s(
                "回滚只在手机上执行".to_string(),
                "rollback only runs on the phone".to_string(),
                Level::Warn,
            );
            return;
        }
        let Some(entry) = self
            .st
            .rollback_entries
            .get(self.st.rollback_selected)
            .cloned()
        else {
            self.toast_s(
                "回滚池是空的".to_string(),
                "the rollback pool is empty".to_string(),
                Level::Warn,
            );
            return;
        };
        if entry.sha256.is_empty() {
            self.toast_s(
                format!("{} 没有校验值，拒绝写回", entry.name),
                format!("{} has no checksum; refusing to write it back", entry.name),
                Level::Warn,
            );
            return;
        }
        self.st.rollback_lines.clear();
        self.st.rollback_error = None;
        self.st.rollback_confirm = false;
        self.st.rollback_running = true;
        self.rollback_cmd = Some(RollbackCmd {
            disk: entry.disk,
            offset: entry.offset,
            len: entry.len,
            path: entry.path,
            sha256: entry.sha256,
        });
    }

    pub fn set_backup_progress(&mut self, written: u64, total: u64) {
        self.st.backup_written = written;
        self.st.backup_total = total;
    }

    pub fn set_backup_done(&mut self, lines: Vec<String>) {
        self.st.backup_lines = lines;
        self.st.backup_error = None;
        self.st.backup_running = false;
        self.ledger_scan = true;
    }

    pub fn set_backup_error(&mut self, error: String) {
        self.st.backup_error = Some(error);
        self.st.backup_running = false;
    }

    fn backup_list_len(&self) -> usize {
        if self.st.backup_restore {
            self.st.backup_files.len()
        } else {
            self.st.backup_parts.len()
        }
    }

    /// Queue a dump or a restore, or say why it is refused.
    fn start_backup(&mut self) {
        if !self.system_cmds {
            self.toast_s(
                "备份只在手机上执行".to_string(),
                "backups only run on the phone".to_string(),
                Level::Warn,
            );
            return;
        }
        if !self.st.data_mounted {
            self.toast_s(
                "/data 没有解密挂载，备份目录不可用".to_string(),
                "/data is not mounted, so the backup folder is unavailable".to_string(),
                Level::Warn,
            );
            return;
        }
        let cmd = if self.st.backup_restore {
            let Some(file) = self.st.backup_files.get(self.st.backup_selected).cloned() else {
                self.toast_s(
                    "没有可恢复的镜像".to_string(),
                    "no image to restore".to_string(),
                    Level::Warn,
                );
                return;
            };
            if !file.verified {
                self.toast_s(
                    format!("{} 没有 .sha256 校验文件，拒绝写回", file.name),
                    format!(
                        "{} has no .sha256 sidecar; refusing to write it back",
                        file.name
                    ),
                    Level::Warn,
                );
                return;
            }
            self.st.backup_total = file.size;
            BackupCmd {
                part: file.part,
                device: String::new(),
                path: file.path,
                restore: true,
            }
        } else {
            let Some(part) = self.st.backup_parts.get(self.st.backup_selected).cloned() else {
                self.toast_s(
                    "没有可备份的分区".to_string(),
                    "nothing to dump".to_string(),
                    Level::Warn,
                );
                return;
            };
            if part.mounted {
                self.toast_s(
                    format!("{} 已挂载，镜像会前后不一致", part.name),
                    format!("{} is mounted; the image would be torn", part.name),
                    Level::Warn,
                );
                return;
            }
            if !part.fits {
                self.toast_s(
                    format!("{} 放不下：/data 空间不够", part.name),
                    format!("{} does not fit in /data", part.name),
                    Level::Warn,
                );
                return;
            }
            self.st.backup_total = part.size;
            BackupCmd {
                part: part.name,
                device: part.device,
                path: String::new(),
                restore: false,
            }
        };
        self.st.backup_lines.clear();
        self.st.backup_error = None;
        self.st.backup_written = 0;
        self.st.backup_confirm = false;
        self.st.backup_running = true;
        self.backup_cmd = Some(cmd);
    }

    /// Phone-side scan found a GSI file to offer on the DSU page.
    pub fn set_dsu_candidate(&mut self, name: &str, path: String) {
        self.st.dsu_image = Some(Cow::Owned(name.to_string()));
        self.dsu_path = Some(path);
    }

    pub fn set_package_dir(&mut self, dir: &str) {
        self.package_dir = dir.to_string();
    }

    pub fn set_super_layout(&mut self, layout: Option<vela_host::lp::SuperLayout>) {
        self.layout = layout;
    }

    pub fn dsu_installing(&self) -> bool {
        self.st.dsu_installing
    }

    pub fn clear_dsu_installing(&mut self) {
        self.st.dsu_installing = false;
    }

    pub fn apply_running(&self) -> bool {
        self.st.apply_running
    }

    pub fn set_apply_progress(&mut self, written: u64, total: u64) {
        if total > 0 {
            self.st.progress = (written as f32 / total as f32).clamp(0.0, 1.0);
            self.install = Some(self.st.progress);
        }
        self.st.progress_written = written;
        self.st.progress_total = total;
    }

    pub fn finish_apply(&mut self, ok: bool) {
        self.st.apply_running = false;
        if ok {
            self.st.progress = 1.0;
            self.st.progress_written = self.st.progress_total;
            self.install = Some(1.0);
            self.ledger_scan = true;
        } else {
            // a failed write must not end with the timer's "finished" toast
            self.install = None;
        }
        self.st.plan_apply_confirm = false;
    }

    /// The phone re-reads the change ledger; the host preview leaves it empty.
    pub fn take_ledger_scan(&mut self) -> bool {
        std::mem::take(&mut self.ledger_scan)
    }

    /// Newest first, exactly as the phone read it.
    pub fn set_ledger(&mut self, changes: Vec<Change>) {
        self.st.changes = changes;
    }

    /// The phone re-reads `/data/vela/recipes`; the host preview keeps the
    /// bundled demo list.
    pub fn take_recipes_scan(&mut self) -> bool {
        std::mem::take(&mut self.recipes_scan)
    }

    /// The queue file changed, or the page opened: read it again.
    pub fn take_fetch_scan(&mut self) -> bool {
        std::mem::take(&mut self.fetch_scan)
    }

    /// The phone re-reads the install folder; a download that landed is a
    /// package like any other.
    pub fn take_package_scan(&mut self) -> bool {
        std::mem::take(&mut self.package_scan)
    }

    /// A download command for the phone to carry out.
    pub fn take_fetch_cmd(&mut self) -> Option<FetchCmd> {
        self.fetch_cmd.take()
    }

    /// The kernel log page asked for fresh lines.
    pub fn take_kernel_log_scan(&mut self) -> bool {
        std::mem::take(&mut self.kernel_log_scan)
    }

    /// The kernel log as the phone just read it.
    pub fn set_kernel_log(&mut self, lines: Vec<String>) {
        self.st.kernel_log = lines;
    }

    /// The storage overview asked for a fresh read of the block devices.
    pub fn take_storage_scan(&mut self) -> bool {
        std::mem::take(&mut self.storage_scan)
    }

    /// What the phone found, already in the order the overview shows.
    pub fn set_storage(&mut self, entries: Vec<vela_host::storage::Entry>) {
        self.st.storage = entries
            .into_iter()
            .map(|e| StorageRow {
                kind: match e.kind {
                    vela_host::storage::Kind::Data => StorageKind::Data,
                    vela_host::storage::Kind::Logical => StorageKind::Logical,
                    vela_host::storage::Kind::Physical => StorageKind::Physical,
                },
                name: e.name,
                fstype: e.fstype,
                size: e.size,
                used: e.used,
                mount: e.mount,
            })
            .collect();
        self.st.storage_error = None;
    }

    /// Why the phone could not read its own block devices.
    pub fn set_storage_error(&mut self, error: String) {
        self.st.storage = Vec::new();
        self.st.storage_error = Some(error);
    }

    /// A radio command for the phone to carry out.
    pub fn take_wifi_cmd(&mut self) -> Option<WifiCmd> {
        self.wifi_cmd.take()
    }

    /// What the phone found: a radio and a supplicant, or why it has neither.
    #[allow(clippy::too_many_arguments)]
    pub fn set_wifi_probe(
        &mut self,
        available: bool,
        reason: &str,
        enabled: bool,
        connected: bool,
        ssid: &str,
        ip: &str,
        signal: u8,
    ) {
        let wifi = &mut self.st.wifi;
        wifi.known = true;
        wifi.available = available;
        wifi.reason = Cow::Owned(reason.to_string());
        wifi.enabled = enabled;
        wifi.connected = connected;
        wifi.ssid = Txt::owned(ssid.to_string(), ssid.to_string());
        wifi.ip = Cow::Owned(ip.to_string());
        wifi.signal = signal;
    }

    /// The networks the last scan saw.
    pub fn set_wifi_networks(&mut self, networks: Vec<WifiNetwork>) {
        self.st.wifi.networks = networks;
        self.st.wifi.scanning = false;
        if self.st.wifi.selected >= self.st.wifi.networks.len() {
            self.st.wifi.selected = 0;
        }
    }

    /// The radio is doing something that takes a while.
    pub fn set_wifi_busy(&mut self, scanning: bool, connecting: bool) {
        self.st.wifi.scanning = scanning;
        self.st.wifi.connecting = connecting;
    }

    /// The last attempt failed; the reason goes on screen.
    pub fn set_wifi_error(&mut self, error: &str) {
        self.st.wifi.error = Cow::Owned(error.to_string());
        self.st.wifi.scanning = false;
        self.st.wifi.connecting = false;
    }

    /// The phone joined a network and got an address.
    pub fn set_wifi_joined(&mut self, ssid: &str, ip: &str) {
        let wifi = &mut self.st.wifi;
        wifi.connecting = false;
        wifi.scanning = false;
        wifi.connected = true;
        wifi.enabled = true;
        wifi.ssid = Txt::owned(ssid.to_string(), ssid.to_string());
        wifi.ip = Cow::Owned(ip.to_string());
        wifi.error = Cow::Borrowed("");
        wifi.psk.clear();
    }

    /// Ask the phone to read the queue file again.
    pub fn request_fetch_scan(&mut self) {
        self.fetch_scan = true;
    }

    /// The queue as it is on disk, newest state included.
    pub fn set_fetches(&mut self, fetches: Vec<Fetch>) {
        self.st.fetches_from_disk = true;
        self.st.fetches = fetches;
        if self.st.fetch_selected >= self.st.fetches.len() {
            self.st.fetch_selected = self.st.fetches.len().saturating_sub(1);
        }
    }

    /// Bytes the worker has written so far.
    pub fn set_fetch_progress(&mut self, index: usize, have: u64, total: u64) {
        if let Some(f) = self.st.fetches.get_mut(index) {
            f.have = have;
            if total > 0 {
                f.total = total;
            }
            if matches!(
                f.state,
                FetchState::Planning | FetchState::Paused | FetchState::Failed
            ) {
                f.state = FetchState::Running;
            }
        }
    }

    /// How a download ended, or that it is being checked right now.
    pub fn set_fetch_status(
        &mut self,
        index: usize,
        state: FetchState,
        error: &str,
        verified: bool,
    ) {
        let mut landed = false;
        if let Some(f) = self.st.fetches.get_mut(index) {
            f.state = state;
            f.error = Cow::Owned(error.to_string());
            f.verified = verified;
            if state == FetchState::Done {
                f.have = f.total;
                landed = true;
            }
        }
        if landed {
            self.package_scan = true;
        }
    }

    /// The folder as the phone found it, signatures already checked.
    pub fn set_recipes(&mut self, recipes: Vec<RecipeFile>) {
        self.st.recipes_from_disk = true;
        self.st.recipes = recipes;
        if self.st.recipe >= self.st.recipes.len() {
            self.st.recipe = 0;
        }
        live::refresh(&mut self.st, &self.device);
    }

    /// Phone-side scanner result: real files plus their identified facts. This
    /// only builds a preview; `plan_preview_only` keeps the executor away.
    pub fn load_packages(&mut self, packages: Vec<Package>, facts: Vec<PackageFacts>) {
        if let Some(source) = self.st.sources.iter_mut().find(|s| s.id == "local") {
            source.packages = packages;
            source.hint = Txt::new(
                "扫描本机包 · 当前只读预演",
                "scan local packages · preview only",
            );
        }
        self.facts = facts;
        self.st.selected_pkg = 0;
        if self.facts.is_empty() {
            self.st.plan.clear();
            self.st.plan_backup = 0;
            self.st.plan_eta_secs = 0;
            self.st.plan_preview_only = false;
            self.st.plan_apply_allowed = false;
            self.st.plan_super_locked = false;
            self.st.plan_apply_target = None;
            self.st.plan_apply_confirm = false;
            self.st.plan_risk = vela_core::PlanRisk::Ok { free: 0 };
            live::refresh(&mut self.st, &self.device);
            return;
        }
        self.apply_selected_plan();
    }

    fn apply_selected_plan(&mut self) {
        if let Some(facts) = self.facts.get(self.st.selected_pkg) {
            live::plan_from_package(&mut self.st, &self.device, facts, self.layout.as_ref());
        }
        live::refresh(&mut self.st, &self.device);
    }

    pub fn notify(&mut self, zh: String, en: String, level: Level) {
        self.toast_s(zh, en, level);
    }

    /// Overlay values the phone just read from `/proc` and sysfs.
    pub fn apply_runtime(&mut self, rt: &live::Runtime) {
        live::apply_runtime(&mut self.st, rt, &self.device);
        if self.st.dsu_installing && self.st.dsu == DsuState::Installed {
            self.st.dsu_installing = false;
        }
    }

    pub fn hits(&self) -> Vec<Hit> {
        screens::hits(self.page, &self.st, self.lang)
    }

    fn toast(&mut self, text: Txt, level: Level) {
        self.st.toast = Some(Toast::new(text.get(self.lang).to_string(), level));
    }

    /// Toast whose text is built at runtime (counts, names the state carries).
    fn toast_s(&mut self, zh: String, en: String, level: Level) {
        let text = match self.lang {
            Lang::Zh => zh,
            Lang::En => en,
        };
        self.st.toast = Some(Toast::new(text, level));
    }

    pub fn goto(&mut self, id: &'static str) {
        if screens::find(id).is_none() {
            return;
        }
        self.page = id;
        self.st.focus = usize::MAX;
        if id != "storage" {
            self.st.dsu_wipe_confirm = false;
        }
        if id != "plan" {
            self.st.plan_apply_confirm = false;
        }
        if id != "tools" {
            self.st.show_kernel_log = false;
            self.st.show_files = false;
            self.st.show_terminal = false;
            self.st.show_fsck = false;
            self.st.show_backup = false;
            self.st.show_usb = false;
            self.st.show_storage = false;
        }
        if id != "settings" {
            self.st.show_timezone = false;
            self.st.show_power = false;
        }
        if id != "boot" {
            self.st.boot_switch_confirm = false;
        }
        if id != "transfer" {
            self.st.show_url = false;
        }
        if id != "settings" {
            self.st.wifi.show = false;
            self.st.wifi.typing = false;
        }
        if id == "transfer" {
            // the queue is a file on disk, so it is read every time the page
            // opens
            self.fetch_scan = true;
        }
        if id == "install" {
            self.package_scan = true;
            // recipes live in a folder, so the list is read every time the
            // install page opens
            self.recipes_scan = true;
        }
        if id == "timeline" {
            // the pool and the ledger live on disk, so both are read every time
            // the page opens
            self.rollback_scan = true;
            self.ledger_scan = true;
            self.st.rollback_confirm = false;
        }
    }

    /// Move the cursor by `delta` controls, wrapping at the ends.
    pub fn step_focus(&mut self, delta: isize) {
        self.st.focus_visible = true;
        let n = self.hits().len();
        if n == 0 {
            return;
        }
        if self.st.focus == usize::MAX {
            self.st.focus = if delta > 0 { 0 } else { n - 1 };
            return;
        }
        let i = self.st.focus as isize + delta;
        self.st.focus = i.rem_euclid(n as isize) as usize;
    }

    /// Tap / click in dp coordinates. Returns true when the frame changed.
    pub fn tap(&mut self, x: f32, y: f32) -> bool {
        let areas = self.hits();
        let Some(i) = hit_at(&areas, x, y) else {
            // Tapping empty space clears the cursor, like pressing nothing.
            if self.st.focus != usize::MAX {
                self.st.focus = usize::MAX;
                return true;
            }
            return false;
        };
        self.st.focus = i;
        // a finger does not need a cursor: the ring is for the volume keys
        self.st.focus_visible = false;
        let act = areas[i].act.clone();
        self.activate(&act);
        true
    }

    pub fn key(&mut self, key: Key) -> bool {
        match key {
            Key::Up => {
                self.step_focus(-1);
                true
            }
            Key::Down => {
                self.step_focus(1);
                true
            }
            Key::Left => {
                self.tab(-1);
                true
            }
            Key::Right => {
                self.tab(1);
                true
            }
            Key::Enter => {
                let areas = self.hits();
                match areas.get(self.st.focus) {
                    Some(h) => {
                        let act = h.act.clone();
                        self.activate(&act);
                        true
                    }
                    None => {
                        self.st.focus = 0;
                        true
                    }
                }
            }
            Key::Lang => {
                self.toggle_lang();
                true
            }
        }
    }

    pub fn toggle_lang(&mut self) {
        self.lang = match self.lang {
            Lang::Zh => Lang::En,
            Lang::En => Lang::Zh,
        };
    }

    /// Cycle the five root tabs; sub-pages fall back to their nearest tab.
    pub fn tab(&mut self, delta: isize) {
        const TABS: [&str; 5] = ["home", "install", "boot", "tools", "settings"];
        let cur = TABS
            .iter()
            .position(|t| *t == self.page)
            .unwrap_or(match self.page {
                "progress" | "plan" | "transfer" => 1,
                "triage" | "timeline" => 0,
                _ => 0,
            });
        let next = (cur as isize + delta).rem_euclid(TABS.len() as isize) as usize;
        let id = TABS[next];
        self.goto(id);
    }

    pub fn activate(&mut self, act: &Act) {
        match act {
            Act::Go(id) => {
                let id = *id;
                self.goto(id);
                if id == "progress" && self.install.is_none() {
                    self.install = Some(self.st.progress);
                }
                if id != "progress" {
                    self.install = None;
                }
            }
            Act::SetSource(i) => {
                if let Some(s) = self.st.sources.get(*i) {
                    self.st.source = *i;
                    self.st.selected_pkg = 0;
                    let hint = s.hint.get(self.lang).to_string();
                    let label = s.label.get(self.lang).to_string();
                    self.toast_s(label, hint, Level::Info);
                }
                let local = self.st.source().map(|s| s.id) == Some("local");
                self.st.plan_preview_only = local && !self.facts.is_empty();
                if !self.st.plan_preview_only {
                    self.st.plan_apply_allowed = false;
                    self.st.plan_super_locked = false;
                    self.st.plan_apply_target = None;
                    self.st.plan_apply_confirm = false;
                }
                if self.st.plan_preview_only {
                    self.apply_selected_plan();
                } else {
                    live::refresh(&mut self.st, &self.device);
                }
            }
            Act::SetRecipe(i) => {
                if *i >= self.st.recipes.len() {
                    return;
                }
                self.st.recipe = *i;
                self.st.plan_apply_confirm = false;
                live::refresh(&mut self.st, &self.device);
                if let Some(file) = self.st.recipes.get(*i) {
                    let name = file.name.get(self.lang).to_string();
                    self.toast_s(
                        format!("配方 {name} · 计划按它重算"),
                        format!("recipe {name} · the plan follows it"),
                        Level::Info,
                    );
                }
            }
            Act::SetPackage(i) => {
                self.st.selected_pkg = *i;
                if let Some(p) = self.st.packages().get(*i) {
                    let name = p.name.to_string();
                    self.toast_s(name.clone(), name, Level::Ok);
                }
                if self.st.plan_preview_only {
                    self.apply_selected_plan();
                } else {
                    live::refresh(&mut self.st, &self.device);
                }
            }
            Act::ToggleVerify => {
                self.st.install_verify = !self.st.install_verify;
                let on = self.st.install_verify;
                self.toast(
                    if on {
                        Txt::new("写入后校验 SHA-256：开", "verify after write: on")
                    } else {
                        Txt::new("写入后校验 SHA-256：关", "verify after write: off")
                    },
                    if on { Level::Ok } else { Level::Warn },
                );
            }
            Act::ToggleReboot => {
                self.st.install_reboot = !self.st.install_reboot;
                let on = self.st.install_reboot;
                self.toast(
                    if on {
                        Txt::new("完成后自动重启：开", "reboot when finished: on")
                    } else {
                        Txt::new("完成后自动重启：关", "reboot when finished: off")
                    },
                    if on { Level::Ok } else { Level::Info },
                );
            }
            Act::StartInstall => {
                let on_recipe = self.st.source().map(|s| s.id) == Some("recipe");
                if on_recipe && self.st.recipes.is_empty() {
                    self.toast_s(
                        "配方目录是空的 · 放到 /data/vela/recipes".to_string(),
                        "no recipe · put one in /data/vela/recipes".to_string(),
                        Level::Warn,
                    );
                    return;
                }
                if !on_recipe && self.st.packages().is_empty() {
                    self.toast_s(
                        "没有可安装的包 · 先放入 /data/vela/in".to_string(),
                        "no package to install · put one in /data/vela/in".to_string(),
                        Level::Warn,
                    );
                    return;
                }
                self.goto("plan");
                if on_recipe {
                    self.toast_s(
                        "先看预演；只有签名校验通过的配方才能执行".to_string(),
                        "read the plan first; only a verified recipe can run".to_string(),
                        Level::Info,
                    );
                    return;
                }
                if self.st.plan_preview_only {
                    self.toast(
                        Txt::new(
                            "只读预演：这一版不会写入任何分区",
                            "preview only: this build writes no partition",
                        ),
                        Level::Info,
                    );
                } else {
                    self.toast(
                        Txt::new("先看预演，再决定写不写", "read the plan before writing"),
                        Level::Info,
                    );
                }
            }
            Act::RunPlan => {
                if self.st.source().map(|s| s.id) == Some("recipe") {
                    self.run_recipe();
                    return;
                }
                if self.st.plan_preview_only {
                    if self.st.plan_apply_allowed {
                        if !self.system_cmds {
                            self.toast_s(
                                "真实写入只在手机上可执行".to_string(),
                                "real writes only run on the phone".to_string(),
                                Level::Warn,
                            );
                            return;
                        }
                        let target = self
                            .st
                            .plan_apply_target
                            .clone()
                            .unwrap_or(Cow::Borrowed("目标分区"));
                        if !self.st.plan_apply_confirm {
                            self.st.plan_apply_confirm = true;
                            self.toast_s(
                                format!("再点一次确认写入 {target}（会自动备份原块）"),
                                format!(
                                    "tap again to write {target} (original blocks are backed up)"
                                ),
                                Level::Warn,
                            );
                            return;
                        }
                        let Some(facts) = self.facts.get(self.st.selected_pkg) else {
                            self.toast_s(
                                "没有可写入的包".to_string(),
                                "no package to write".to_string(),
                                Level::Warn,
                            );
                            return;
                        };
                        let path = format!("{}/{}", self.package_dir, facts.name);
                        self.st.plan_apply_confirm = false;
                        self.st.apply_running = true;
                        self.st.apply_target = Some(target.clone());
                        self.st.progress = 0.0;
                        self.st.progress_written = 0;
                        // a package may write several partitions; the ring
                        // counts all of them
                        self.st.progress_total = self.st.plan.iter().map(|row| row.bytes).sum();
                        self.st.progress_parts = self.st.plan.len() as u32;
                        self.st.progress_speed = "后台写入";
                        self.install = Some(0.0);
                        self.pending = Some(SystemCmd::ApplyPackage(path));
                        self.goto("progress");
                        self.toast_s(
                            format!("后台写入 {target} · 原块备份到 /data/vela/backup"),
                            format!("writing {target} in the background · original blocks go to /data/vela/backup"),
                            Level::Info,
                        );
                        return;
                    }
                    // the gate already said why; repeat its words, not a guess
                    let why = self.st.plan_apply_refusal.to_string();
                    self.toast_s(
                        if why.is_empty() {
                            "只读预演：这个包不满足安全写入条件".to_string()
                        } else {
                            why
                        },
                        "preview only: this package is outside the safe write path".to_string(),
                        Level::Warn,
                    );
                    return;
                }
                if self.st.plan_risk.blocked() {
                    // refuse before touching anything, and say which wall it is
                    match self.st.plan_risk {
                        vela_core::PlanRisk::Delta => self.toast(
                            Txt::new(
                                "增量包要旧镜像才能重建，先用完整包",
                                "a delta needs the old image; use a full package",
                            ),
                            Level::Warn,
                        ),
                        vela_core::PlanRisk::Missing => self.toast(
                            Txt::new(
                                "这个设备上没有计划里的分区",
                                "the plan names a partition this device lacks",
                            ),
                            Level::Err,
                        ),
                        vela_core::PlanRisk::NoSpace { free, .. } => {
                            let size = vela_core::human_size(free);
                            self.toast_s(
                                format!("super 只剩 {size}，放不下这个计划"),
                                format!("only {size} left in super, the plan does not fit"),
                                Level::Err,
                            );
                        }
                        _ => {}
                    }
                    return;
                }
                self.goto("progress");
                self.install = Some(0.0);
                self.st.progress = 0.0;
                self.st.progress_written = 0;
                self.toast(
                    Txt::new("开始写入 · 可随时回滚", "writing · rollback ready"),
                    Level::Info,
                );
            }
            Act::SelectSystem(i) => {
                let selected = self
                    .st
                    .systems
                    .get(*i)
                    .map(|s| (s.name.get(self.lang).to_string(), s.kind, s.active));
                let Some((name, kind, active)) = selected else {
                    return;
                };
                if active {
                    self.toast_s(
                        format!("{name} 已经是当前系统"),
                        format!("{name} is already running"),
                        Level::Info,
                    );
                    return;
                }
                self.st.boot_target = *i as u8;
                self.st.boot_switch_confirm = false;
                let (zh, en) = match kind {
                    SystemKind::Dsu => (
                        format!("下次启动设为 {name} · 点「切换系统」进入并重启"),
                        format!("{name} is next · tap Switch to boot it and reboot"),
                    ),
                    SystemKind::Slot | SystemKind::File => (
                        format!("下次启动设为 {name} · 点「切换系统」回到它并重启"),
                        format!("{name} is next · tap Switch to return to it and reboot"),
                    ),
                };
                self.toast_s(zh, en, Level::Info);
            }
            Act::SwitchSystem => {
                let target = self.st.boot_target as usize;
                let selected = self
                    .st
                    .systems
                    .get(target)
                    .map(|s| (s.name.get(self.lang).to_string(), s.kind, s.active));
                let Some((name, kind, active)) = selected else {
                    return;
                };
                if active {
                    self.toast_s(
                        format!("{name} 已经是当前系统"),
                        format!("{name} is already running"),
                        Level::Info,
                    );
                    return;
                }
                if !self.system_cmds {
                    self.toast_s(
                        "切换系统只在手机上执行".to_string(),
                        "switching systems only runs on the phone".to_string(),
                        Level::Warn,
                    );
                    return;
                }
                let cmd = match kind {
                    SystemKind::Dsu => {
                        if !matches!(self.st.dsu, DsuState::Installed | DsuState::Disabled) {
                            self.toast_s(
                                "还没有 DSU 访客 · 先在 DSU 页安装一个 GSI".to_string(),
                                "no DSU guest yet · install a GSI on the DSU page first"
                                    .to_string(),
                                Level::Warn,
                            );
                            return;
                        }
                        SystemCmd::DsuBootOnce
                    }
                    SystemKind::Slot => SystemCmd::BootStock,
                    SystemKind::File => {
                        self.toast_s(
                            "文件型系统不支持切换".to_string(),
                            "file-backed systems cannot be switched".to_string(),
                            Level::Warn,
                        );
                        return;
                    }
                };
                // switching reboots the phone, so it takes two taps
                if !self.st.boot_switch_confirm {
                    self.st.boot_switch_confirm = true;
                    self.toast_s(
                        format!("再点一次：重启并进入 {name}"),
                        format!("tap again to reboot into {name}"),
                        Level::Warn,
                    );
                    return;
                }
                self.st.boot_switch_confirm = false;
                self.pending = Some(cmd);
                self.toast_s(
                    format!("正在重启进入 {name}…"),
                    format!("rebooting into {name}…"),
                    Level::Info,
                );
            }
            Act::DsuEnableOnce => {
                self.st.dsu_wipe_confirm = false;
                if !self.system_cmds {
                    self.toast_s(
                        "DSU 切换只在手机上可执行".to_string(),
                        "DSU switching only runs on the phone".to_string(),
                        Level::Warn,
                    );
                    return;
                }
                match self.st.dsu {
                    DsuState::Installed | DsuState::Disabled => {
                        self.pending = Some(SystemCmd::DsuEnableOnce);
                        self.toast_s(
                            "已请求启用单次启动 · 重启后进入 DSU".to_string(),
                            "single-boot DSU requested · reboot to enter it".to_string(),
                            Level::Info,
                        );
                    }
                    DsuState::Running => self.toast_s(
                        "DSU 已经在运行".to_string(),
                        "the DSU guest is already running".to_string(),
                        Level::Info,
                    ),
                    DsuState::Absent => self.toast_s(
                        "DSU 还没有安装".to_string(),
                        "no DSU guest is installed".to_string(),
                        Level::Warn,
                    ),
                    DsuState::Unknown => self.toast_s(
                        "DSU 状态未知 · 只在手机上可读".to_string(),
                        "DSU state unknown · read it on the phone".to_string(),
                        Level::Warn,
                    ),
                }
            }
            Act::DsuBootOnce => {
                self.st.dsu_wipe_confirm = false;
                if !self.system_cmds {
                    self.toast_s(
                        "DSU 切换只在手机上可执行".to_string(),
                        "DSU switching only runs on the phone".to_string(),
                        Level::Warn,
                    );
                    return;
                }
                match self.st.dsu {
                    DsuState::Installed | DsuState::Disabled => {
                        self.pending = Some(SystemCmd::DsuBootOnce);
                        self.toast_s(
                            "正在启用单次启动并重启…".to_string(),
                            "enabling single-boot DSU and rebooting…".to_string(),
                            Level::Info,
                        );
                    }
                    DsuState::Running => self.toast_s(
                        "DSU 已经在运行".to_string(),
                        "the DSU guest is already running".to_string(),
                        Level::Info,
                    ),
                    DsuState::Absent => self.toast_s(
                        "DSU 还没有安装".to_string(),
                        "no DSU guest is installed".to_string(),
                        Level::Warn,
                    ),
                    DsuState::Unknown => self.toast_s(
                        "DSU 状态未知 · 只在手机上可读".to_string(),
                        "DSU state unknown · read it on the phone".to_string(),
                        Level::Warn,
                    ),
                }
            }
            Act::DsuDisable => {
                self.st.dsu_wipe_confirm = false;
                if !self.system_cmds {
                    self.toast_s(
                        "DSU 切换只在手机上可执行".to_string(),
                        "DSU switching only runs on the phone".to_string(),
                        Level::Warn,
                    );
                    return;
                }
                match self.st.dsu {
                    DsuState::Installed | DsuState::Running => {
                        self.pending = Some(SystemCmd::DsuDisable);
                        self.toast_s(
                            "已请求停用 · 重启后回原厂".to_string(),
                            "disable requested · reboot back to stock".to_string(),
                            Level::Info,
                        );
                    }
                    DsuState::Disabled => self.toast_s(
                        "DSU 已经是停用状态".to_string(),
                        "the DSU guest is already disabled".to_string(),
                        Level::Info,
                    ),
                    DsuState::Absent => self.toast_s(
                        "DSU 还没有安装".to_string(),
                        "no DSU guest is installed".to_string(),
                        Level::Warn,
                    ),
                    DsuState::Unknown => self.toast_s(
                        "DSU 状态未知 · 只在手机上可读".to_string(),
                        "DSU state unknown · read it on the phone".to_string(),
                        Level::Warn,
                    ),
                }
            }
            Act::DsuInstall => {
                if !self.system_cmds {
                    self.toast_s(
                        "安装只在手机上可执行".to_string(),
                        "installing only runs on the phone".to_string(),
                        Level::Warn,
                    );
                    return;
                }
                if self.st.dsu_installing {
                    self.toast_s(
                        "DSU 正在后台安装".to_string(),
                        "a DSU install is already running".to_string(),
                        Level::Info,
                    );
                    return;
                }
                if self.st.dsu != DsuState::Absent {
                    self.toast_s(
                        "先擦除现有 DSU 访客，再安装新 GSI".to_string(),
                        "wipe the existing DSU guest before installing a new GSI".to_string(),
                        Level::Warn,
                    );
                    return;
                }
                let Some(path) = self.dsu_path.clone() else {
                    self.toast_s(
                        "没有找到 GSI 文件 · 放进 /data/vela/in".to_string(),
                        "no GSI file found · put one in /data/vela/in".to_string(),
                        Level::Warn,
                    );
                    return;
                };
                self.pending = Some(SystemCmd::DsuInstall(path));
                self.st.dsu_installing = true;
                self.toast_s(
                    "后台安装已开始 · 日志 /data/vela/logs/dsu-install.log".to_string(),
                    "background install started · log /data/vela/logs/dsu-install.log".to_string(),
                    Level::Info,
                );
            }
            Act::DsuWipe => {
                if self.st.dsu_installing {
                    self.toast_s(
                        "DSU 正在后台安装，先等它结束".to_string(),
                        "a DSU install is running; let it finish first".to_string(),
                        Level::Warn,
                    );
                    return;
                }
                if !self.system_cmds {
                    self.toast_s(
                        "擦除只在手机上可执行".to_string(),
                        "wiping only runs on the phone".to_string(),
                        Level::Warn,
                    );
                    return;
                }
                match self.st.dsu {
                    DsuState::Installed | DsuState::Disabled => {
                        if !self.st.dsu_wipe_confirm {
                            self.st.dsu_wipe_confirm = true;
                            self.toast_s(
                                "再点一次确认：只擦除 DSU 访客和它的 userdata".to_string(),
                                "tap again to confirm: wipes the DSU guest and its userdata"
                                    .to_string(),
                                Level::Warn,
                            );
                            return;
                        }
                        self.st.dsu_wipe_confirm = false;
                        self.pending = Some(SystemCmd::DsuWipe);
                        self.toast_s(
                            "正在擦除 DSU 访客…".to_string(),
                            "wiping the DSU guest…".to_string(),
                            Level::Info,
                        );
                    }
                    DsuState::Running => self.toast_s(
                        "DSU 正在运行 · 先停用并重启回原厂再擦除".to_string(),
                        "the DSU is running: disable it and reboot to stock first".to_string(),
                        Level::Warn,
                    ),
                    DsuState::Absent => self.toast_s(
                        "没有 DSU 访客可擦除".to_string(),
                        "no DSU guest to wipe".to_string(),
                        Level::Info,
                    ),
                    DsuState::Unknown => self.toast_s(
                        "DSU 状态未知 · 只在手机上可读".to_string(),
                        "DSU state unknown · read it on the phone".to_string(),
                        Level::Warn,
                    ),
                }
            }
            Act::Reboot => {
                if self.system_cmds {
                    self.pending = Some(SystemCmd::Reboot);
                    self.toast_s(
                        "正在重启设备…".to_string(),
                        "rebooting the device…".to_string(),
                        Level::Info,
                    );
                } else {
                    self.toast_s(
                        "重启只在手机上可执行".to_string(),
                        "reboot only runs on the phone".to_string(),
                        Level::Warn,
                    );
                }
            }
            Act::OpenPower => {
                self.st.show_power = true;
                self.st.focus = usize::MAX;
            }
            Act::ClosePower => {
                self.st.show_power = false;
                self.st.focus = usize::MAX;
            }
            Act::Power(which) => {
                // a reboot is never destructive, so one tap is enough; only
                // writes to a partition ask twice
                let (target, zh, en) = match which {
                    0 => ("system", "正在重启到系统…", "rebooting to the system…"),
                    1 => (
                        "bootloader",
                        "正在重启到 bootloader…",
                        "rebooting to the bootloader…",
                    ),
                    2 => ("recovery", "正在重启到 recovery…", "rebooting to recovery…"),
                    _ => ("off", "正在关机…", "powering off…"),
                };
                if !self.system_cmds {
                    self.toast_s(
                        "重启只在手机上可执行".to_string(),
                        "reboot only runs on the phone".to_string(),
                        Level::Warn,
                    );
                    return;
                }
                self.st.show_power = false;
                self.pending = Some(SystemCmd::PowerTo(target));
                self.toast_s(zh.to_string(), en.to_string(), Level::Info);
            }
            Act::Rollback(i) => {
                if self.st.rollback_running {
                    self.toast_s(
                        "上一次还没结束".to_string(),
                        "the last rollback is still going".to_string(),
                        Level::Warn,
                    );
                    return;
                }
                let Some(entry) = self.st.rollback_entries.get(*i) else {
                    return;
                };
                // an entry without a checksum is never armed for writing: the
                // refusal has to be the first thing the user sees
                let writable = !entry.sha256.is_empty();
                if writable && (!self.st.rollback_confirm || self.st.rollback_selected != *i) {
                    let name = entry.name.clone();
                    self.st.rollback_selected = *i;
                    self.st.rollback_confirm = true;
                    self.toast_s(
                        format!("再点一次把 {name} 写回分区"),
                        format!("tap again to write {name} back"),
                        Level::Warn,
                    );
                    return;
                }
                self.st.rollback_selected = *i;
                self.start_rollback();
            }
            Act::RollbackPage(delta) => {
                let pages = self
                    .st
                    .rollback_entries
                    .len()
                    .div_ceil(ROLLBACK_PAGE)
                    .max(1);
                let next = self.st.rollback_page as i32 + delta.signum();
                self.st.rollback_page = next.clamp(0, pages as i32 - 1) as usize;
                self.st.rollback_confirm = false;
            }
            Act::Tool(i) => {
                // the home quick cards open a tool straight from another page
                if self.page != "tools" {
                    self.goto("tools");
                }
                if *i == 2 {
                    self.st.show_terminal = true;
                    self.st.focus = usize::MAX;
                    return;
                }
                if *i == 1 {
                    self.st.show_files = true;
                    self.st.files_path = "/".into();
                    self.st.files_error = None;
                    self.st.focus = usize::MAX;
                    self.list_dir = Some("/".to_string());
                    return;
                }
                if *i == 5 {
                    self.st.show_fsck = true;
                    self.st.fsck_repair_confirm = false;
                    self.st.focus = usize::MAX;
                    self.fsck_scan = true;
                    return;
                }
                if *i == 6 {
                    // the log is read when the page opens, so it is never stale
                    // and never depends on what the start-up probe happened to see
                    self.st.show_kernel_log = true;
                    self.st.focus = usize::MAX;
                    self.kernel_log_scan = true;
                    return;
                }
                if *i == 7 {
                    // the overview is read when it opens, so a number on the
                    // screen is never older than the tap that asked for it
                    self.st.show_storage = true;
                    self.st.storage_error = None;
                    self.st.focus = usize::MAX;
                    self.storage_scan = true;
                    return;
                }
                if *i == 3 {
                    self.st.show_usb = true;
                    self.st.usb_lines.clear();
                    self.st.usb_error = None;
                    self.st.focus = usize::MAX;
                    self.usb_scan = true;
                    return;
                }
                if *i == 0 {
                    // One panel at a time: a leftover FBE view would otherwise
                    // be drawn on top of the backup panel the user just opened.
                    self.st.show_fbe = false;
                    self.st.show_fsck = false;
                    self.st.show_storage = false;
                    self.st.show_backup = true;
                    self.st.backup_restore = false;
                    self.st.backup_page = 0;
                    self.st.backup_selected = 0;
                    self.st.backup_confirm = false;
                    self.st.backup_lines.clear();
                    self.st.backup_error = None;
                    self.st.focus = usize::MAX;
                    self.backup_scan = true;
                    return;
                }
                if *i == 4 {
                    // 解密是真做过的，面板只负责把每一步的结果摆出来，不假装能重试。
                    self.st.show_backup = false;
                    self.st.show_fsck = false;
                    self.st.show_storage = false;
                    self.st.show_fbe = true;
                    self.st.focus = usize::MAX;
                    return;
                }
                if self.st.tools.get(*i).is_some() {
                    self.toast_s(
                        "该工具尚未接入".to_string(),
                        "this tool is not wired yet".to_string(),
                        Level::Warn,
                    );
                } else {
                    self.toast_s(
                        "连接尚未接入".to_string(),
                        "connection is not wired yet".to_string(),
                        Level::Warn,
                    );
                }
            }
            Act::CloseLog => {
                self.st.show_kernel_log = false;
                self.st.focus = usize::MAX;
            }
            Act::CloseStorage => {
                self.st.show_storage = false;
                self.st.focus = usize::MAX;
            }
            Act::StorageScan => {
                self.st.storage_error = None;
                self.storage_scan = true;
            }
            Act::OpenWifi => {
                if self.page != "settings" {
                    self.goto("settings");
                }
                self.st.wifi.show = true;
                self.st.focus = usize::MAX;
                if self.st.wifi.available {
                    self.wifi_cmd = Some(WifiCmd::Scan);
                    self.st.wifi.scanning = true;
                }
            }
            Act::CloseWifi => {
                self.st.wifi.show = false;
                self.st.wifi.typing = false;
                self.st.focus = usize::MAX;
            }
            Act::WifiBack => {
                self.st.wifi.typing = false;
                self.st.wifi.psk.clear();
            }
            Act::ScanWifi => {
                if !self.st.wifi.available {
                    self.toast_s(
                        "这台 recovery 没有可用的 Wi-Fi".to_string(),
                        "this recovery has no usable Wi-Fi".to_string(),
                        Level::Warn,
                    );
                    return;
                }
                self.wifi_cmd = Some(WifiCmd::Scan);
                self.st.wifi.scanning = true;
                self.st.wifi.error = Cow::Borrowed("");
            }
            Act::SelectWifi(i) => {
                let Some(network) = self.st.wifi.networks.get(*i) else {
                    return;
                };
                let secured = network.secured;
                self.st.wifi.selected = *i;
                self.st.wifi.psk.clear();
                // an open network joins straight away; a secured one asks first
                if secured {
                    self.st.wifi.typing = true;
                } else {
                    self.connect_wifi();
                }
            }
            Act::WifiKey(i) => {
                let Some(key) = keyboard::keys().get(*i).copied() else {
                    return;
                };
                match key {
                    BoardKey::Char(lower, upper) => {
                        if self.st.wifi.psk.len() < 64 {
                            self.st
                                .wifi
                                .psk
                                .push(if self.st.term_caps { upper } else { lower });
                        }
                    }
                    BoardKey::Space => {
                        if self.st.wifi.psk.len() < 64 {
                            self.st.wifi.psk.push(' ');
                        }
                    }
                    BoardKey::Backspace => {
                        self.st.wifi.psk.pop();
                    }
                    BoardKey::Caps => self.st.term_caps = !self.st.term_caps,
                    BoardKey::Enter => self.connect_wifi(),
                }
            }
            Act::WifiConnect => self.connect_wifi(),
            Act::WifiForget => {
                let Some(network) = self.st.wifi.networks.get(self.st.wifi.selected) else {
                    return;
                };
                let ssid = network.ssid.clone();
                self.wifi_cmd = Some(WifiCmd::Forget { ssid: ssid.clone() });
                self.st.wifi.psk.clear();
                self.toast_s(
                    format!("已忘记 {ssid}"),
                    format!("forgot {ssid}"),
                    Level::Info,
                );
            }
            Act::Setting(i) => {
                if *i == 1 {
                    self.activate(&Act::OpenWifi);
                    return;
                }
                if *i == 2 {
                    self.st.show_timezone = true;
                    self.st.focus = usize::MAX;
                    return;
                }
                self.toast_s(
                    "该项尚未接入".to_string(),
                    "this setting is not wired yet".to_string(),
                    Level::Warn,
                );
            }
            Act::SetTimezone(i) => {
                let Some(zone) = vela_core::TIMEZONES.get(*i) else {
                    return;
                };
                self.st.timezone = (*zone).into();
                self.st.show_timezone = false;
                self.st.focus = usize::MAX;
                if self.system_cmds {
                    self.pending = Some(SystemCmd::SetTimezone((*zone).to_string()));
                }
                let label = vela_core::timezone_label(zone, self.lang);
                self.toast(
                    Txt::owned(
                        format!("时区已设为 {label}"),
                        format!("time zone set to {label}"),
                    ),
                    Level::Ok,
                );
            }
            Act::CloseTimezone => {
                self.st.show_timezone = false;
                self.st.focus = usize::MAX;
            }
            Act::OpenEntry(i) => {
                let Some(entry) = self.st.files.get(*i).cloned() else {
                    return;
                };
                if entry.dir {
                    let path = join_path(self.st.files_path.as_ref(), &entry.name);
                    self.st.files_path = path.clone().into();
                    self.st.files_error = None;
                    self.st.focus = usize::MAX;
                    self.list_dir = Some(path);
                } else {
                    let text = format!("{} · {}", entry.name, vela_core::human_size(entry.size));
                    self.toast_s(text.clone(), text, Level::Info);
                }
            }
            Act::FilesUp => {
                let path = parent_path(self.st.files_path.as_ref());
                self.st.files_path = path.clone().into();
                self.st.files_error = None;
                self.st.focus = usize::MAX;
                self.list_dir = Some(path);
            }
            Act::CloseFiles => {
                self.st.show_files = false;
                self.st.focus = usize::MAX;
            }
            Act::TermKey(i) => {
                let Some(key) = keyboard::keys().get(*i).copied() else {
                    return;
                };
                match key {
                    BoardKey::Char(lower, upper) => {
                        if self.st.term_input.len() < 160 {
                            self.st
                                .term_input
                                .push(if self.st.term_caps { upper } else { lower });
                        }
                    }
                    BoardKey::Space => {
                        if self.st.term_input.len() < 160 {
                            self.st.term_input.push(' ');
                        }
                    }
                    BoardKey::Backspace => {
                        self.st.term_input.pop();
                    }
                    BoardKey::Caps => self.st.term_caps = !self.st.term_caps,
                    BoardKey::Enter => self.submit_term(),
                }
            }
            Act::TermSubmit => self.submit_term(),
            Act::CloseTerminal => {
                self.st.show_terminal = false;
                self.st.focus = usize::MAX;
            }
            Act::FsckSelect(i) => {
                if *i < self.st.fsck_targets.len() {
                    self.st.fsck_selected = *i;
                    self.st.fsck_repair_confirm = false;
                    self.st.fsck_lines.clear();
                    self.st.fsck_exit = None;
                    self.st.fsck_error = None;
                }
            }
            Act::FsckCheck => self.start_fsck(false),
            Act::FsckRepair => {
                if self.st.fsck_running {
                    self.toast_s(
                        "上一次运行还没结束".to_string(),
                        "the last run is still going".to_string(),
                        Level::Warn,
                    );
                    return;
                }
                if !self.st.fsck_repair_confirm {
                    let name = self
                        .st
                        .fsck_targets
                        .get(self.st.fsck_selected)
                        .map(|t| t.name.clone())
                        .unwrap_or_default();
                    self.st.fsck_repair_confirm = true;
                    self.toast_s(
                        format!("再点一次确认修复 {name} · 会写入磁盘"),
                        format!("tap again to repair {name} · this writes to disk"),
                        Level::Warn,
                    );
                    return;
                }
                self.start_fsck(true);
            }
            Act::CloseFbe => {
                self.st.show_fbe = false;
                self.st.focus = usize::MAX;
            }
            Act::CloseFsck => {
                self.st.show_fsck = false;
                self.st.fsck_repair_confirm = false;
                self.st.focus = usize::MAX;
            }
            Act::BackupTab(i) => {
                self.st.backup_restore = *i == 1;
                self.st.backup_page = 0;
                self.st.backup_selected = 0;
                self.st.backup_confirm = false;
                self.st.backup_lines.clear();
                self.st.backup_error = None;
            }
            Act::BackupSelect(i) => {
                if *i < self.backup_list_len() {
                    self.st.backup_selected = *i;
                    self.st.backup_confirm = false;
                }
            }
            Act::BackupPage(delta) => {
                let pages = self.backup_list_len().div_ceil(BACKUP_PAGE).max(1);
                let next = self.st.backup_page as i32 + delta.signum();
                self.st.backup_page = next.clamp(0, pages as i32 - 1) as usize;
                self.st.backup_confirm = false;
            }
            Act::BackupRun => {
                if self.st.backup_running {
                    self.toast_s(
                        "上一次还没结束".to_string(),
                        "the last run is still going".to_string(),
                        Level::Warn,
                    );
                    return;
                }
                // an image without a checksum is never armed for writing: the
                // refusal has to be the first thing the user sees
                let writable = self
                    .st
                    .backup_files
                    .get(self.st.backup_selected)
                    .map(|f| f.verified)
                    .unwrap_or(false);
                if self.st.backup_restore && !self.st.backup_confirm && writable {
                    let name = self
                        .st
                        .backup_files
                        .get(self.st.backup_selected)
                        .map(|f| f.part.clone())
                        .unwrap_or_default();
                    self.st.backup_confirm = true;
                    self.toast_s(
                        format!("再点一次确认写回 {name} · 会覆盖整个分区"),
                        format!("tap again to write {name} back · this overwrites the partition"),
                        Level::Warn,
                    );
                    return;
                }
                self.start_backup();
            }
            Act::CloseBackup => {
                self.st.show_backup = false;
                self.st.backup_confirm = false;
                self.st.focus = usize::MAX;
            }
            Act::UsbSelect(i) => {
                if *i < self.st.usb_modes.len() {
                    self.st.usb_selected = *i;
                }
            }
            Act::UsbApply => {
                if self.st.usb_running {
                    self.toast_s(
                        "上一次还没结束".to_string(),
                        "the last switch is still going".to_string(),
                        Level::Warn,
                    );
                    return;
                }
                self.start_usb();
            }
            Act::CloseUsb => {
                self.st.show_usb = false;
                self.st.focus = usize::MAX;
            }
            Act::OpenUsb => {
                self.goto("tools");
                self.st.show_usb = true;
                self.st.usb_lines.clear();
                self.st.usb_error = None;
                self.st.focus = usize::MAX;
                self.usb_scan = true;
            }
            Act::SelectFetch(i) => {
                if *i < self.st.fetches.len() {
                    self.st.fetch_selected = *i;
                }
            }
            Act::AddFetch => {
                self.st.show_url = true;
                self.st.url_field = 0;
                self.st.focus = usize::MAX;
            }
            Act::CloseUrl => {
                self.st.show_url = false;
                self.st.focus = usize::MAX;
            }
            Act::UrlField(which) => {
                self.st.url_field = *which;
            }
            Act::UrlKey(i) => {
                let Some(key) = keyboard::keys().get(*i).copied() else {
                    return;
                };
                let field = if self.st.url_field == 0 {
                    &mut self.st.url_input
                } else {
                    &mut self.st.url_sha
                };
                match key {
                    BoardKey::Char(lower, upper) => {
                        if field.len() < 200 {
                            field.push(if self.st.term_caps { upper } else { lower });
                        }
                    }
                    BoardKey::Space => {
                        if field.len() < 200 {
                            field.push(' ');
                        }
                    }
                    BoardKey::Backspace => {
                        field.pop();
                    }
                    BoardKey::Caps => self.st.term_caps = !self.st.term_caps,
                    BoardKey::Enter => self.submit_url(),
                }
            }
            Act::UrlSubmit => self.submit_url(),
            Act::StartFetch => {
                let i = self.st.fetch_selected;
                let Some(f) = self.st.fetches.get(i) else {
                    return;
                };
                if f.state == FetchState::Done {
                    self.toast_s(
                        "这个已经下完了".to_string(),
                        "this one is already on disk".to_string(),
                        Level::Info,
                    );
                    return;
                }
                if self.st.fetches_from_disk {
                    self.fetch_cmd = Some(FetchCmd::Start(i));
                } else {
                    self.verify_ms = 0.0;
                    if let Some(f) = self.st.fetches.get_mut(i) {
                        f.state = FetchState::Running;
                        f.speed = f.speed.max(64);
                        f.error = Cow::Borrowed("");
                    }
                }
                self.toast(
                    Txt::new("开始下载 · 只落到 /data", "downloading · lands in /data"),
                    Level::Info,
                );
            }
            Act::PauseFetch => {
                let i = self.st.fetch_selected;
                if self.st.fetches_from_disk {
                    self.fetch_cmd = Some(FetchCmd::Pause(i));
                } else if let Some(f) = self.st.fetches.get_mut(i) {
                    f.state = FetchState::Paused;
                }
                self.toast(
                    Txt::new(
                        "已暂停 · 保留 .part，可以续传",
                        "paused · .part kept for resume",
                    ),
                    Level::Warn,
                );
            }
            Act::DropFetch => {
                let i = self.st.fetch_selected;
                if self.st.fetches_from_disk {
                    // the phone owns the queue file and the .part; it answers
                    // with the queue as it is afterwards
                    self.fetch_cmd = Some(FetchCmd::Drop(i));
                    self.fetch_scan = true;
                } else {
                    self.verify_ms = 0.0;
                    if let Some(f) = self.st.fetches.get_mut(i) {
                        f.state = FetchState::Planning;
                        f.have = 0;
                        f.verified = false;
                        f.error = Cow::Borrowed("");
                    }
                }
                self.toast(
                    Txt::new(
                        "已取消 · 部分文件已删除",
                        "cancelled · partial file removed",
                    ),
                    Level::Info,
                );
            }
            Act::OpenFetched => {
                // only a verified file may go on: the hash is the line between
                // "downloaded" and "safe to look at as a package"
                let picked = self
                    .st
                    .fetches
                    .get(self.st.fetch_selected)
                    .filter(|f| f.state == FetchState::Done && f.verified)
                    .or_else(|| {
                        self.st
                            .fetches
                            .iter()
                            .find(|f| f.state == FetchState::Done && f.verified)
                    })
                    .map(|f| f.dest.clone());
                let Some(dest) = picked else {
                    self.toast_s(
                        "只有 sha256 校验通过的文件才能进入安装".to_string(),
                        "only a file whose sha256 matched can go to install".to_string(),
                        Level::Warn,
                    );
                    return;
                };
                // the verified file is now an ordinary package: select it and
                // let the normal preview decide whether it can be written
                if let Some(src) = self.st.sources.iter().position(|s| s.id == "local") {
                    self.st.source = src;
                }
                self.st.selected_pkg = 0;
                // remember where it came from, so the install page can say so
                self.st.fetched = Some(dest);
                self.package_scan = true;
                live::refresh(&mut self.st, &self.device);
                self.goto("install");
                self.toast(
                    Txt::new(
                        "已选中刚下好的包 · 先看预演",
                        "picked the downloaded file · preview first",
                    ),
                    Level::Ok,
                );
            }
            Act::NudgeRootfs(dir) => {
                let step = 2i32;
                let min = self.st.rootfs_min_gb as i32;
                let max = self.st.rootfs_max_gb as i32;
                let next = (self.st.rootfs_gb as i32 + dir.signum() * step).clamp(min, max);
                self.st.rootfs_gb = next as u32;
                live::refresh(&mut self.st, &self.device);
            }
            Act::SetRootfsFrac(pct) => {
                let span = self.st.rootfs_max_gb.saturating_sub(self.st.rootfs_min_gb) as f32;
                let want = self.st.rootfs_min_gb as f32 + span * (*pct as f32 / 100.0);
                // snap to the 2 GB grid so the number never reads "23 GB"
                let snapped = (want / 2.0).round() * 2.0;
                self.st.rootfs_gb =
                    (snapped as u32).clamp(self.st.rootfs_min_gb, self.st.rootfs_max_gb);
                live::refresh(&mut self.st, &self.device);
            }
            Act::ApplyRootfs => {
                live::refresh(&mut self.st, &self.device);
                if self.st.plan_risk.blocked() {
                    let free = self.st.data_free;
                    self.toast_s(
                        format!("放不下：/data 只剩 {}", vela_core::human_size(free)),
                        format!("does not fit: only {} free", vela_core::human_size(free)),
                        Level::Err,
                    );
                } else {
                    let gb = self.st.rootfs_gb;
                    self.toast_s(
                        format!("已设为 {gb} GB · 计划按新大小重算"),
                        format!("set to {gb} GB · the plan is recomputed"),
                        Level::Ok,
                    );
                    self.goto("boot");
                }
            }
            Act::ToggleLang => self.toggle_lang(),
            Act::ExportTriage => {
                let text = live::triage_markdown(&self.st, self.lang);
                self.start_export("triage", text);
            }
            Act::Export => {
                let text = live::plan_markdown(&self.st, self.lang);
                self.start_export("plan", text);
                self.toast(
                    Txt::new(
                        "计划已生成 · 可以存成文件",
                        "plan generated · ready to save",
                    ),
                    Level::Ok,
                );
            }
            Act::Note(t) => {
                let t = t.clone();
                self.toast(t, Level::Info);
            }
        }
    }

    /// Queue what was typed in the add-download overlay.
    fn submit_url(&mut self) {
        let url = self.st.url_input.trim().to_string();
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            self.toast_s(
                "只接受 http:// 或 https:// 链接".to_string(),
                "only http:// or https:// links".to_string(),
                Level::Warn,
            );
            return;
        }
        let sha = self.st.url_sha.trim().to_ascii_lowercase();
        if !sha.is_empty() && (sha.len() != 64 || !sha.chars().all(|c| c.is_ascii_hexdigit())) {
            self.toast_s(
                "SHA-256 要么留空，要么是 64 位十六进制".to_string(),
                "SHA-256 is either empty or 64 hex digits".to_string(),
                Level::Warn,
            );
            return;
        }
        // the file name comes from the link, without the query string
        let base = url.split('?').next().unwrap_or(&url);
        let mut name = base.rsplit('/').next().unwrap_or("").to_string();
        if name.is_empty() || !name.contains('.') {
            name = "download.bin".to_string();
        }
        let dest = format!("{}/{}", self.package_dir, name);
        let dest_cmd = dest.clone();
        self.st.fetches.push(Fetch {
            name: Txt::owned(name.clone(), name),
            url: Cow::Owned(url.clone()),
            dest: Cow::Owned(dest),
            total: 0,
            have: 0,
            speed: 0,
            sha256: Cow::Owned(sha.clone()),
            state: FetchState::Planning,
            error: Cow::Borrowed(""),
            verified: false,
        });
        self.st.fetch_selected = self.st.fetches.len() - 1;
        self.st.show_url = false;
        self.st.url_input.clear();
        self.st.url_sha.clear();
        self.st.focus = usize::MAX;
        self.fetch_cmd = Some(FetchCmd::Add {
            url,
            sha256: sha,
            dest: dest_cmd,
        });
        self.fetch_scan = true;
        self.toast_s(
            "已加入队列 · 点「继续下载」开始".to_string(),
            "queued · tap Resume to start".to_string(),
            Level::Info,
        );
    }

    /// Join the selected network with whatever password was typed.
    fn connect_wifi(&mut self) {
        let Some(network) = self.st.wifi.networks.get(self.st.wifi.selected) else {
            return;
        };
        let ssid = network.ssid.clone();
        let secured = network.secured;
        let psk = self.st.wifi.psk.clone();
        if secured && psk.len() < 8 {
            self.toast_s(
                "WPA 密码至少 8 位".to_string(),
                "a WPA password is at least 8 characters".to_string(),
                Level::Warn,
            );
            return;
        }
        self.wifi_cmd = Some(WifiCmd::Connect { ssid, psk });
        self.st.wifi.connecting = true;
        self.st.wifi.typing = false;
        self.st.wifi.error = Cow::Borrowed("");
        self.toast_s(
            "正在连接 · 拿到地址才算连上".to_string(),
            "connecting · it counts once an address arrives".to_string(),
            Level::Info,
        );
    }

    /// A recipe runs only when its signature checked out against the built-in
    /// key; unsigned and mismatched files stay a preview.
    fn run_recipe(&mut self) {
        let Some(file) = self.st.recipes.get(self.st.recipe) else {
            return;
        };
        let name = file.name.get(self.lang).to_string();
        match file.sig {
            SigState::Unsigned => {
                self.toast_s(
                    format!("配方 {name} 没有签名 · 只会预演，不会执行"),
                    format!("recipe {name} is unsigned · preview only, it never runs"),
                    Level::Warn,
                );
                return;
            }
            SigState::Bad => {
                self.toast_s(
                    format!("配方 {name} 的签名与内容不符 · 不会执行"),
                    format!("recipe {name} does not match its signature · it never runs"),
                    Level::Err,
                );
                return;
            }
            SigState::Verified => {}
        }
        if !self.system_cmds {
            self.toast_s(
                "真实写入只在手机上可执行".to_string(),
                "real writes only run on the phone".to_string(),
                Level::Warn,
            );
            return;
        }
        let Ok(recipe) = vela_host::recipe::Recipe::parse(&file.text) else {
            self.toast_s(
                format!("配方 {name} 解析失败 · 不会执行"),
                format!("recipe {name} does not parse · it never runs"),
                Level::Err,
            );
            return;
        };
        // a recipe without its own slot goes to the slot that is not running
        let slot = self.device.other_slot(self.device.active_slot);
        let run = match recipe.runnable(&self.device, slot) {
            Ok(run) => run,
            Err(why) => {
                self.toast_s(
                    format!("{name} 不能在这台设备上执行：{why}"),
                    format!("recipe {name} cannot run on this device"),
                    Level::Err,
                );
                return;
            }
        };
        let path = file.file.to_string();
        if !self.st.plan_apply_confirm {
            self.st.plan_apply_confirm = true;
            self.toast_s(
                format!(
                    "再点一次：按配方写入 {} 步（原块都会备份）",
                    run.plan.steps.len()
                ),
                format!(
                    "tap again to run {} steps (original blocks are backed up)",
                    run.plan.steps.len()
                ),
                Level::Warn,
            );
            return;
        }
        self.st.plan_apply_confirm = false;
        self.st.apply_running = true;
        self.st.apply_target = Some(Cow::Owned(name.clone()));
        self.st.progress = 0.0;
        self.st.progress_written = 0;
        self.st.progress_total = run.plan.write_bytes;
        self.st.progress_parts = run.plan.steps.len() as u32;
        self.st.progress_speed = "后台写入";
        self.install = Some(0.0);
        self.pending = Some(SystemCmd::ApplyRecipe(path));
        self.goto("progress");
        self.toast_s(
            format!("后台按配方 {name} 写入 · 原块备份到 /data/vela/backup"),
            format!("running recipe {name} · original blocks go to /data/vela/backup"),
            Level::Info,
        );
    }

    /// Advance animations. Returns true when the frame changed.
    pub fn tick(&mut self, ms: f32) -> bool {
        let mut changed = false;

        if let Some(p) = self.install {
            // while the phone is really writing, its own numbers drive the ring;
            // the clock must never finish a write that is still going
            if !self.st.apply_running {
                let np = (p + ms / 9000.0).min(1.0);
                self.install = Some(np);
                self.st.progress = np;
                self.st.progress_written = (self.st.progress_total as f32 * np) as u64;
                changed = true;
                if np >= 1.0 {
                    self.install = None;
                    self.toast(
                        Txt::new("写入完成 · 可回滚", "write finished · rollback ready"),
                        Level::Ok,
                    );
                }
            }
        }

        // the demo download is simulated the way the writer is: deterministic,
        // driven only by elapsed milliseconds. On a phone the worker reports
        // real bytes instead, so nothing here runs.
        let active = self.st.fetch_selected;
        if !self.st.fetches_from_disk {
            if let Some(fetch) = self.st.fetches.get_mut(active) {
                match fetch.state {
                    FetchState::Running => {
                        let rate = fetch.speed.max(1) as f32 * 1024.0 * 1024.0;
                        let next = fetch.have as f32 + rate * (ms / 1000.0);
                        fetch.have = (next as u64).min(fetch.total);
                        changed = true;
                        if fetch.have >= fetch.total {
                            // bytes are here; trust is not — hash first
                            fetch.state = FetchState::Verifying;
                            fetch.have = fetch.total;
                        }
                    }
                    FetchState::Verifying => {
                        fetch.have = fetch.total;
                        // a short, visible pause so the check never looks instant
                        self.verify_ms += ms;
                        changed = true;
                        if self.verify_ms >= 900.0 {
                            fetch.state = FetchState::Done;
                            fetch.verified = true;
                            self.toast(
                                Txt::new(
                                    "已落盘 · 校验通过，还什么都没写",
                                    "landed · hash matched, nothing written yet",
                                ),
                                Level::Ok,
                            );
                        }
                    }
                    _ => {}
                }
            }
        }

        if let Some(t) = self.st.toast.as_mut() {
            t.ttl -= ms;
            if t.ttl <= 0.0 {
                self.st.toast = None;
            }
            changed = true;
        }

        changed
    }
}

fn join_path(base: &str, name: &str) -> String {
    if base.ends_with('/') {
        format!("{base}{name}")
    } else {
        format!("{base}/{name}")
    }
}

fn parent_path(path: &str) -> String {
    match path.trim_end_matches('/').rsplit_once('/') {
        Some((parent, _)) if !parent.is_empty() => parent.to_string(),
        _ => "/".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vela_core::DsuState;

    fn on_dsu_page(dsu: DsuState, phone: bool) -> App {
        let mut app = App::new();
        app.st.dsu = dsu;
        if phone {
            app.enable_system_commands();
        }
        app.goto("storage");
        // the first control is the DSU action when one is available
        app.key(Key::Down);
        app
    }

    #[test]
    fn file_browser_lists_opens_and_goes_up() {
        let mut app = App::new();
        app.enable_system_commands();
        app.goto("tools");
        // tile 1 is Files
        app.tap(200.0, 150.0);
        assert!(app.st.show_files);
        assert_eq!(app.take_list_dir().as_deref(), Some("/"));
        app.set_files(
            "/tmp".into(),
            vec![
                vela_core::FileEntry {
                    name: "a".into(),
                    dir: true,
                    size: 0,
                },
                vela_core::FileEntry {
                    name: "b.bin".into(),
                    dir: false,
                    size: 2048,
                },
            ],
        );
        // up row is first, then the directory, then the file
        app.tap(100.0, 156.0 + 26.0 + 13.0);
        assert_eq!(app.take_list_dir().as_deref(), Some("/tmp/a"));
        app.tap(100.0, 156.0 + 13.0);
        assert_eq!(app.take_list_dir().as_deref(), Some("/tmp"));
        // the file row only describes the file
        app.tap(100.0, 156.0 + 26.0 * 2.0 + 13.0);
        assert!(app
            .st
            .toast
            .as_ref()
            .map(|t| t.text.contains("b.bin"))
            .unwrap_or(false));
    }

    #[test]
    fn toolbox_status_tiles_use_live_facts() {
        let mut app = App::new();
        app.goto("tools");
        // backup now opens the dump/restore overlay and asks for a scan
        app.tap(100.0, 150.0);
        assert!(app.st.show_backup);
        assert!(app.take_backup_scan());
        app.st.show_backup = false;

        // the FBE tile opens the unlock report instead of a one-line toast
        app.tap(100.0, 400.0);
        assert!(app.st.show_fbe);
        assert!(app.st.fbe_lines.is_empty());
        app.activate(&Act::CloseFbe);
        assert!(!app.st.show_fbe);

        // with a report in hand the overlay lists the steps, and closing it
        // leaves the page where it was
        app.st.fbe_lines = vec!["a".into(), "b".into()];
        app.st.data_mounted = true;
        app.tap(100.0, 400.0);
        assert!(app.st.show_fbe);
        app.activate(&Act::CloseFbe);
        assert!(!app.st.show_fbe);

        // the USB tile now opens the connection overlay and asks for a scan
        app.st.usb_config = "adb".into();
        app.tap(200.0, 280.0);
        assert!(app.st.show_usb);
        assert!(app.take_usb_scan());
        app.activate(&Act::CloseUsb);

        // and the tile that used to be the second USB card shows storage
        app.tap(200.0, 500.0);
        assert!(app.st.show_storage);
        assert!(app.take_storage_scan());
    }

    #[test]
    fn the_power_panel_reboots_to_the_target_that_was_tapped() {
        let mut app = App::new();
        app.enable_system_commands();
        app.goto("settings");
        app.activate(&Act::OpenPower);
        assert!(app.st.show_power);

        // the panel closes on the tap that fires, so it never stays behind a
        // reboot that is already on its way
        app.activate(&Act::Power(1));
        assert!(!app.st.show_power);
        assert!(matches!(
            app.take_system_cmd(),
            Some(SystemCmd::PowerTo("bootloader"))
        ));

        app.activate(&Act::OpenPower);
        app.activate(&Act::Power(3));
        assert!(matches!(
            app.take_system_cmd(),
            Some(SystemCmd::PowerTo("off"))
        ));

        // closing it without choosing leaves the device alone
        app.activate(&Act::OpenPower);
        app.activate(&Act::ClosePower);
        assert!(!app.st.show_power);
        assert!(app.take_system_cmd().is_none());

        // leaving the page closes it too
        app.activate(&Act::OpenPower);
        app.goto("home");
        assert!(!app.st.show_power);
    }

    #[test]
    fn a_power_target_is_refused_on_the_host() {
        let mut app = App::new();
        app.goto("settings");
        app.activate(&Act::OpenPower);
        app.activate(&Act::Power(0));
        assert!(app.take_system_cmd().is_none());
        // the panel stays up: the toast says why, and the target is still there
        // to pick once the app runs on a phone
        assert!(app.st.show_power);
    }

    #[test]
    fn terminal_types_runs_and_closes() {
        let mut app = App::new();
        app.enable_system_commands();
        app.goto("tools");
        // tile 2 is Terminal
        app.activate(&Act::Tool(2));
        assert!(app.st.show_terminal);

        let keys = keyboard::keys();
        let index = |key: BoardKey| keys.iter().position(|k| *k == key).expect("key exists");
        for ch in ['l', 's'] {
            app.activate(&Act::TermKey(index(BoardKey::Char(
                ch,
                ch.to_ascii_uppercase(),
            ))));
        }
        assert_eq!(app.st.term_input, "ls");

        app.activate(&Act::TermKey(index(BoardKey::Caps)));
        app.activate(&Act::TermKey(index(BoardKey::Char('a', 'A'))));
        assert_eq!(app.st.term_input, "lsA");
        app.activate(&Act::TermKey(index(BoardKey::Caps)));
        app.activate(&Act::TermKey(index(BoardKey::Backspace)));
        assert_eq!(app.st.term_input, "ls");

        app.activate(&Act::TermSubmit);
        assert_eq!(app.st.term_input, "");
        assert_eq!(app.take_term_cmd().as_deref(), Some("ls"));
        assert!(app.st.term_busy);
        assert_eq!(app.st.term_lines.last().map(String::as_str), Some("> ls"));

        app.set_term_output(vec!["bootstat".into()]);
        assert!(!app.st.term_busy);
        assert_eq!(
            app.st.term_lines.last().map(String::as_str),
            Some("bootstat")
        );

        app.activate(&Act::CloseTerminal);
        assert!(!app.st.show_terminal);

        app.activate(&Act::Tool(2));
        app.goto("home");
        assert!(!app.st.show_terminal);
    }

    #[test]
    fn fsck_checks_read_only_then_repairs_on_the_second_tap() {
        let mut app = App::new();
        app.enable_system_commands();
        app.goto("tools");
        // tile 5 is the filesystem check
        app.activate(&Act::Tool(5));
        assert!(app.st.show_fsck);
        assert!(app.take_fsck_scan());

        app.set_fsck_targets(vec![
            FsckTarget {
                name: "metadata".into(),
                device: "/dev/block/by-name/metadata".into(),
                fs: "ext4".into(),
                size: 1024,
                mounted: true,
            },
            FsckTarget {
                name: "userdata".into(),
                device: "/dev/block/by-name/userdata".into(),
                fs: "f2fs".into(),
                size: 4096,
                mounted: false,
            },
        ]);

        // a mounted filesystem is never touched, not even read-only
        app.activate(&Act::FsckSelect(0));
        app.activate(&Act::FsckCheck);
        assert_eq!(app.take_fsck_cmd(), None);
        assert!(!app.st.fsck_running);

        app.activate(&Act::FsckSelect(1));
        app.activate(&Act::FsckCheck);
        assert_eq!(
            app.take_fsck_cmd(),
            Some(FsckCmd {
                device: "/dev/block/by-name/userdata".into(),
                fs: "f2fs".into(),
                repair: false,
            })
        );
        assert!(app.st.fsck_running);

        app.set_fsck_output(1, vec!["corrupted".into()]);
        assert!(!app.st.fsck_running);
        assert_eq!(app.st.fsck_exit, Some(1));
        assert_eq!(app.st.fsck_lines, vec!["corrupted".to_string()]);

        // repairing writes to the disk, so the first tap only arms it
        app.activate(&Act::FsckRepair);
        assert!(app.st.fsck_repair_confirm);
        assert_eq!(app.take_fsck_cmd(), None);
        app.activate(&Act::FsckRepair);
        assert!(!app.st.fsck_repair_confirm);
        assert_eq!(
            app.take_fsck_cmd(),
            Some(FsckCmd {
                device: "/dev/block/by-name/userdata".into(),
                fs: "f2fs".into(),
                repair: true,
            })
        );
        assert!(app.st.fsck_repair);

        app.set_fsck_error("this recovery ships no f2fs checker".into());
        assert!(!app.st.fsck_running);
        assert_eq!(
            app.st.fsck_error.as_deref(),
            Some("this recovery ships no f2fs checker")
        );

        app.activate(&Act::CloseFsck);
        assert!(!app.st.show_fsck);
        app.activate(&Act::Tool(5));
        app.goto("home");
        assert!(!app.st.show_fsck);
    }

    /// The triage page's button is not the plan page's button: it must hand the
    /// runner a triage document, and the page must keep saying "tap to write"
    /// until the runner reports a real path back.
    #[test]
    fn the_triage_button_writes_a_triage_report_not_a_plan() {
        let mut app = App::new();
        app.enable_system_commands();
        app.goto("triage");
        assert!(app.st.export_bytes.is_none());

        app.activate(&Act::ExportTriage);
        let export = app.take_export().expect("a report was handed over");
        assert_eq!(export.stem, "triage");
        assert!(
            export.text.starts_with("# Vela · 诊断报告"),
            "{}",
            export.text
        );
        assert!(export.text.contains("## 诊断结果"));
        // still nothing on disk, so the page cannot claim a size
        assert!(app.st.export_bytes.is_none());

        app.set_export_saved("/tmp/vela-logs/triage-20261211-0612.md".into(), 4096);
        assert_eq!(app.st.export_bytes, Some(4096));
        assert_eq!(
            app.st.export_path.as_deref(),
            Some("/tmp/vela-logs/triage-20261211-0612.md")
        );
    }

    /// The plan page keeps its own document; the two must not be swapped.
    #[test]
    fn the_plan_button_still_exports_the_plan() {
        let mut app = App::new();
        app.enable_system_commands();
        app.goto("plan");
        app.activate(&Act::Export);
        let export = app.take_export().expect("a plan was handed over");
        assert_eq!(export.stem, "plan");
        assert!(export.text.contains("写入预演"), "{}", export.text);
    }

    /// A host preview has no disk to write to and no runner to do it.
    #[test]
    fn an_export_is_refused_on_the_host() {
        let mut app = App::new();
        app.goto("triage");
        app.activate(&Act::ExportTriage);
        assert!(app.take_export().is_none());
        assert!(app.st.export_bytes.is_none());
    }

    fn backup_app() -> App {
        let mut app = App::new();
        app.enable_system_commands();
        app.st.data_mounted = true;
        app.goto("tools");
        app.activate(&Act::Tool(0));
        assert!(app.st.show_backup);
        assert!(app.take_backup_scan());
        app.set_backup_scan(
            vec![
                BackupPart {
                    name: "boot".into(),
                    device: "/dev/block/by-name/boot".into(),
                    size: 4096,
                    logical: false,
                    mounted: false,
                    fits: true,
                },
                BackupPart {
                    name: "metadata".into(),
                    device: "/dev/block/by-name/metadata".into(),
                    size: 1024,
                    logical: false,
                    mounted: true,
                    fits: true,
                },
                BackupPart {
                    name: "super".into(),
                    device: "/dev/block/by-name/super".into(),
                    size: 1 << 30,
                    logical: false,
                    mounted: false,
                    fits: false,
                },
            ],
            vec![
                BackupFile {
                    name: "boot.img".into(),
                    part: "boot".into(),
                    path: "/data/vela/backup/boot.img".into(),
                    size: 4096,
                    verified: true,
                },
                BackupFile {
                    name: "vendor.img".into(),
                    part: "vendor".into(),
                    path: "/data/vela/backup/vendor.img".into(),
                    size: 8192,
                    verified: false,
                },
            ],
        );
        app
    }

    #[test]
    fn backup_dumps_an_unmounted_partition_and_refuses_the_rest() {
        let mut app = backup_app();

        // a mounted partition would give a torn image
        app.activate(&Act::BackupSelect(1));
        app.activate(&Act::BackupRun);
        assert_eq!(app.take_backup_cmd(), None);
        assert!(!app.st.backup_running);

        // one that does not fit in /data is refused before anything is written
        app.activate(&Act::BackupSelect(2));
        app.activate(&Act::BackupRun);
        assert_eq!(app.take_backup_cmd(), None);

        // dumping reads the device only, so one tap is enough
        app.activate(&Act::BackupSelect(0));
        app.activate(&Act::BackupRun);
        assert_eq!(
            app.take_backup_cmd(),
            Some(BackupCmd {
                part: "boot".into(),
                device: "/dev/block/by-name/boot".into(),
                path: String::new(),
                restore: false,
            })
        );
        assert!(app.st.backup_running);
        assert_eq!(app.st.backup_total, 4096);

        app.set_backup_progress(1024, 4096);
        assert_eq!(app.st.backup_written, 1024);
        app.set_backup_done(vec!["sha256 0".into()]);
        assert!(!app.st.backup_running);
        assert_eq!(app.st.backup_lines, vec!["sha256 0".to_string()]);
        assert_eq!(app.st.backup_error, None);
    }

    #[test]
    fn restore_refuses_an_unverified_image_and_writes_on_the_second_tap() {
        let mut app = backup_app();
        app.activate(&Act::BackupTab(1));
        assert!(app.st.backup_restore);

        // no sidecar checksum means the image is never written back
        app.activate(&Act::BackupSelect(1));
        app.activate(&Act::BackupRun);
        assert_eq!(app.take_backup_cmd(), None);
        assert!(!app.st.backup_confirm);

        app.activate(&Act::BackupSelect(0));
        app.activate(&Act::BackupRun);
        assert!(app.st.backup_confirm);
        assert_eq!(app.take_backup_cmd(), None);
        app.activate(&Act::BackupRun);
        assert!(!app.st.backup_confirm);
        assert_eq!(
            app.take_backup_cmd(),
            Some(BackupCmd {
                part: "boot".into(),
                device: String::new(),
                path: "/data/vela/backup/boot.img".into(),
                restore: true,
            })
        );
        assert!(app.st.backup_running);

        app.set_backup_error("/dev/block/by-name/boot is mounted".into());
        assert!(!app.st.backup_running);
        assert_eq!(
            app.st.backup_error.as_deref(),
            Some("/dev/block/by-name/boot is mounted")
        );

        app.activate(&Act::CloseBackup);
        assert!(!app.st.show_backup);
        app.activate(&Act::Tool(0));
        app.goto("home");
        assert!(!app.st.show_backup);
    }

    #[test]
    fn backup_list_pages_and_resets_on_a_tab_switch() {
        let mut app = backup_app();
        let parts: Vec<BackupPart> = (0..BACKUP_PAGE + 2)
            .map(|i| BackupPart {
                name: format!("part{i:02}"),
                device: format!("/dev/block/by-name/part{i:02}"),
                size: 4096,
                logical: false,
                mounted: false,
                fits: true,
            })
            .collect();
        app.set_backup_scan(parts, Vec::new());
        assert_eq!(app.st.backup_page, 0);

        app.activate(&Act::BackupPage(1));
        assert_eq!(app.st.backup_page, 1);
        // a page that does not exist is not a wrap-around
        app.activate(&Act::BackupPage(1));
        assert_eq!(app.st.backup_page, 1);
        app.activate(&Act::BackupPage(-1));
        assert_eq!(app.st.backup_page, 0);

        app.activate(&Act::BackupSelect(1));
        assert_eq!(app.st.backup_selected, 1);
        // switching tabs starts again at the top of the other list
        app.activate(&Act::BackupTab(1));
        assert!(app.st.backup_restore);
        assert_eq!(app.st.backup_page, 0);
        assert_eq!(app.st.backup_selected, 0);
    }

    #[test]
    fn backup_refuses_to_run_without_a_mounted_data_partition() {
        let mut app = backup_app();
        app.st.data_mounted = false;
        app.activate(&Act::BackupRun);
        assert_eq!(app.take_backup_cmd(), None);
        assert!(!app.st.backup_running);
    }

    #[test]
    fn usb_overlay_switches_mode_and_reports_what_the_phone_did() {
        let mut app = App::new();
        app.enable_system_commands();
        app.goto("tools");
        // both the ADB tile and the USB tile open the same overlay
        app.activate(&Act::Tool(3));
        assert!(app.st.show_usb);
        assert!(app.take_usb_scan());

        app.set_usb_scan(
            vec!["none".into(), "adb".into(), "mtp,adb".into()],
            "adb".into(),
            true,
        );
        // the scan points the cursor at the mode the phone is on
        assert_eq!(app.st.usb_selected, 1);

        // asking for the mode it is already on does nothing
        app.activate(&Act::UsbApply);
        assert_eq!(app.take_usb_cmd(), None);
        assert!(!app.st.usb_running);

        app.activate(&Act::UsbSelect(2));
        app.activate(&Act::UsbApply);
        assert_eq!(app.take_usb_cmd().as_deref(), Some("mtp,adb"));
        assert!(app.st.usb_running);
        // a second tap while it is switching is refused
        app.activate(&Act::UsbApply);
        assert_eq!(app.take_usb_cmd(), None);

        app.set_usb_done(vec!["sys.usb.state = mtp,adb".into()]);
        assert!(!app.st.usb_running);
        assert_eq!(app.st.usb_error, None);
        // the gadget re-enumerated, so the phone is asked what it ended up on
        assert!(app.take_usb_scan());

        app.set_usb_error("asked for mtp,adb, the gadget reports 'adb'".into());
        assert_eq!(
            app.st.usb_error.as_deref(),
            Some("asked for mtp,adb, the gadget reports 'adb'")
        );

        app.activate(&Act::CloseUsb);
        assert!(!app.st.show_usb);
        app.activate(&Act::Tool(3));
        app.goto("home");
        assert!(!app.st.show_usb);
    }

    #[test]
    fn the_storage_tile_opens_the_overview_and_asks_for_fresh_numbers() {
        let mut app = App::new();
        app.goto("tools");
        app.activate(&Act::Tool(7));
        assert!(app.st.show_storage);
        assert!(app.take_storage_scan());

        app.set_storage(vec![vela_host::storage::Entry {
            kind: vela_host::storage::Kind::Data,
            name: "userdata".into(),
            fstype: "f2fs".into(),
            size: 238_446_161_920,
            used: Some(1024),
            mount: Some("/data".into()),
        }]);
        assert_eq!(app.st.storage.len(), 1);
        assert_eq!(app.st.storage[0].kind, StorageKind::Data);
        assert_eq!(app.st.storage[0].mount.as_deref(), Some("/data"));
        assert!(app.st.storage_error.is_none());

        app.activate(&Act::CloseStorage);
        assert!(!app.st.show_storage);

        // leaving the page closes the overlay, so it never reappears stale
        app.activate(&Act::Tool(7));
        app.goto("home");
        assert!(!app.st.show_storage);
    }

    #[test]
    fn a_storage_read_that_failed_says_why_and_shows_no_rows() {
        let mut app = App::new();
        app.goto("tools");
        app.activate(&Act::Tool(7));
        app.set_storage_error("no /proc/mounts".into());
        assert!(app.st.storage.is_empty());
        assert_eq!(app.st.storage_error.as_deref(), Some("no /proc/mounts"));

        // asking again clears the error before the phone answers
        app.activate(&Act::StorageScan);
        assert!(app.st.storage_error.is_none());
        assert!(app.take_storage_scan());
    }

    #[test]
    fn usb_switch_is_refused_on_the_host_and_without_a_mode() {
        let mut app = App::new();
        app.goto("tools");
        app.activate(&Act::Tool(3));
        app.set_usb_scan(vec!["adb".into()], "none".into(), false);
        app.activate(&Act::UsbApply);
        assert_eq!(app.take_usb_cmd(), None);
        assert!(!app.st.usb_running);

        let mut app = App::new();
        app.enable_system_commands();
        app.goto("tools");
        app.activate(&Act::Tool(3));
        app.set_usb_scan(Vec::new(), "none".into(), false);
        app.activate(&Act::UsbApply);
        assert_eq!(app.take_usb_cmd(), None);
        assert!(!app.st.usb_running);
    }

    #[test]
    fn the_transfer_page_opens_the_usb_overlay_on_tools() {
        let mut app = App::new();
        app.goto("transfer");
        app.activate(&Act::OpenUsb);
        assert_eq!(app.page, "tools");
        assert!(app.st.show_usb);
        assert!(app.take_usb_scan());
    }

    #[test]
    fn the_ledger_rolls_a_saved_region_back_on_the_second_tap() {
        let mut app = App::new();
        app.enable_system_commands();
        // opening the ledger asks the phone for the pool
        app.goto("timeline");
        assert!(app.take_rollback_scan());

        app.set_rollback_pool(vec![
            RollbackEntry {
                name: "00-boot.bak".into(),
                disk: "boot".into(),
                offset: 4096,
                len: 8192,
                path: "/data/vela/backup/00-boot.bak".into(),
                sha256: "a".repeat(64),
                image: false,
            },
            RollbackEntry {
                name: "vendor.img".into(),
                disk: "vendor".into(),
                offset: 0,
                len: 1 << 20,
                path: "/data/vela/backup/vendor.img".into(),
                sha256: String::new(),
                image: true,
            },
        ]);

        // an entry without a checksum is never armed
        app.activate(&Act::Rollback(1));
        assert!(!app.st.rollback_confirm);
        assert_eq!(app.take_rollback_cmd(), None);

        app.activate(&Act::Rollback(0));
        assert!(app.st.rollback_confirm);
        assert_eq!(app.take_rollback_cmd(), None);
        app.activate(&Act::Rollback(0));
        assert!(!app.st.rollback_confirm);
        assert_eq!(
            app.take_rollback_cmd(),
            Some(RollbackCmd {
                disk: "boot".into(),
                offset: 4096,
                len: 8192,
                path: "/data/vela/backup/00-boot.bak".into(),
                sha256: "a".repeat(64),
            })
        );
        assert!(app.st.rollback_running);

        app.set_rollback_done(vec!["8192 bytes at offset 4096".into()]);
        assert!(!app.st.rollback_running);
        assert_eq!(app.st.rollback_error, None);

        app.set_rollback_error("/dev/block/by-name/boot is mounted".into());
        assert!(!app.st.rollback_running);
        assert_eq!(
            app.st.rollback_error.as_deref(),
            Some("/dev/block/by-name/boot is mounted")
        );
    }

    #[test]
    fn the_rollback_pool_pages_without_wrapping() {
        let mut app = App::new();
        app.goto("timeline");
        let entries: Vec<RollbackEntry> = (0..ROLLBACK_PAGE + 2)
            .map(|i| RollbackEntry {
                name: format!("{i:02}-boot.bak"),
                disk: "boot".into(),
                offset: 0,
                len: 4096,
                path: format!("/data/vela/backup/{i:02}-boot.bak"),
                sha256: "b".repeat(64),
                image: false,
            })
            .collect();
        app.set_rollback_pool(entries);
        assert_eq!(app.st.rollback_page, 0);

        app.activate(&Act::RollbackPage(1));
        assert_eq!(app.st.rollback_page, 1);
        app.activate(&Act::RollbackPage(1));
        assert_eq!(app.st.rollback_page, 1);
        app.activate(&Act::RollbackPage(-1));
        assert_eq!(app.st.rollback_page, 0);
        app.activate(&Act::RollbackPage(-1));
        assert_eq!(app.st.rollback_page, 0);
    }

    #[test]
    fn the_ledger_shows_what_the_phone_recorded() {
        let mut app = App::new();
        assert!(app.st.changes.is_empty());
        // opening the page asks the phone for the pool and the ledger
        app.goto("timeline");
        assert!(app.take_ledger_scan());
        assert!(!app.take_ledger_scan());

        let lines = [
            vela_core::ledger_line(
                "09:41",
                "write_image",
                "local",
                "dtbo_b",
                Some(4096),
                "97ebd40c",
                true,
            ),
            vela_core::ledger_line(
                "09:44",
                "rollback",
                "backup",
                "boot@4096",
                Some(8192),
                "3a71",
                false,
            ),
        ];
        app.set_ledger(
            lines
                .iter()
                .filter_map(|l| vela_core::parse_ledger_line(l))
                .collect(),
        );
        assert_eq!(app.st.changes.len(), 2);
        assert_eq!(app.st.changes[0].action.get(Lang::En), "write image");
        assert!(app.st.changes[0].reversible);
        assert_eq!(app.st.changes[1].target, "boot@4096");

        // a finished rollback is a new ledger line, so the page re-reads it
        app.set_rollback_done(vec!["8192 bytes at offset 4096".into()]);
        assert!(app.take_ledger_scan());
    }

    /// A recipe the phone could run: one write into the inactive slot.
    const RECIPE: &str = "[recipe]\nname = \"t\"\n\n[[step]]\nid = \"w\"\naction = \"write\"\ntarget = \"boot_{slot}\"\nsource = \"boot.img\"\nbytes = \"1MiB\"\n";

    fn recipe_app(sig: SigState) -> App {
        let mut app = App::new();
        app.enable_system_commands();
        app.set_recipes(vec![RecipeFile {
            name: Txt::new("t", "t"),
            file: std::borrow::Cow::Borrowed("/data/vela/recipes/t.toml"),
            steps: 1,
            sig,
            summary: Txt::new("", ""),
            text: RECIPE.to_string(),
        }]);
        // pick the recipe source
        let index = app
            .st
            .sources
            .iter()
            .position(|s| s.id == "recipe")
            .expect("recipe source exists");
        app.activate(&Act::SetSource(index));
        app
    }

    #[test]
    fn an_unsigned_recipe_never_runs() {
        let mut app = recipe_app(SigState::Unsigned);
        app.activate(&Act::RunPlan);
        assert!(!app.st.plan_apply_confirm);
        assert_eq!(app.take_system_cmd(), None);
        assert!(app
            .st
            .toast
            .as_ref()
            .map(|t| t.text.contains("没有签名"))
            .unwrap_or(false));
    }

    #[test]
    fn a_recipe_whose_signature_does_not_match_never_runs() {
        let mut app = recipe_app(SigState::Bad);
        app.activate(&Act::RunPlan);
        assert_eq!(app.take_system_cmd(), None);
        assert!(app
            .st
            .toast
            .as_ref()
            .map(|t| t.text.contains("签名与内容不符"))
            .unwrap_or(false));
    }

    #[test]
    fn a_verified_recipe_takes_two_taps_and_then_runs() {
        let mut app = recipe_app(SigState::Verified);
        app.activate(&Act::RunPlan);
        assert!(app.st.plan_apply_confirm);
        assert_eq!(app.take_system_cmd(), None);
        app.activate(&Act::RunPlan);
        assert_eq!(
            app.take_system_cmd(),
            Some(SystemCmd::ApplyRecipe(
                "/data/vela/recipes/t.toml".to_string()
            ))
        );
    }

    #[test]
    fn a_verified_recipe_still_waits_for_the_phone() {
        let mut app = App::new();
        app.set_recipes(vec![RecipeFile {
            name: Txt::new("t", "t"),
            file: std::borrow::Cow::Borrowed("/data/vela/recipes/t.toml"),
            steps: 1,
            sig: SigState::Verified,
            summary: Txt::new("", ""),
            text: RECIPE.to_string(),
        }]);
        let index = app
            .st
            .sources
            .iter()
            .position(|s| s.id == "recipe")
            .unwrap();
        app.activate(&Act::SetSource(index));
        app.activate(&Act::RunPlan);
        assert_eq!(app.take_system_cmd(), None);
        assert!(app
            .st
            .toast
            .as_ref()
            .map(|t| t.text.contains("只在手机上"))
            .unwrap_or(false));
    }

    fn queue_entry(state: FetchState, verified: bool) -> Fetch {
        Fetch {
            name: Txt::new("a.img", "a.img"),
            url: Cow::Borrowed("http://example.com/a.img"),
            dest: Cow::Borrowed("/data/vela/in/a.img"),
            total: 100,
            have: 40,
            speed: 0,
            sha256: Cow::Borrowed(""),
            state,
            error: Cow::Borrowed(""),
            verified,
        }
    }

    #[test]
    fn a_typed_link_must_be_http_and_lands_under_the_package_folder() {
        let mut app = App::new();
        app.goto("transfer");
        app.activate(&Act::AddFetch);
        assert!(app.st.show_url);

        app.st.url_input = "ftp://example.com/a.img".to_string();
        app.activate(&Act::UrlSubmit);
        assert!(
            app.st.show_url,
            "a link that is not http keeps the overlay open"
        );
        assert_eq!(app.take_fetch_cmd(), None);

        app.st.url_input = "http://example.com/boot.img?token=1".to_string();
        app.st.url_sha = "abc".to_string();
        app.activate(&Act::UrlSubmit);
        assert!(
            app.st.show_url,
            "a hash that is not 64 hex digits is refused"
        );

        app.st.url_sha = "a".repeat(64);
        app.activate(&Act::UrlSubmit);
        assert!(!app.st.show_url);
        let last = app.st.fetches.last().expect("queued");
        assert_eq!(last.dest.as_ref(), "/data/vela/in/boot.img");
        assert_eq!(last.state, FetchState::Planning);
        assert_eq!(
            app.take_fetch_cmd(),
            Some(FetchCmd::Add {
                url: "http://example.com/boot.img?token=1".to_string(),
                sha256: "a".repeat(64),
                dest: "/data/vela/in/boot.img".to_string(),
            })
        );
    }

    #[test]
    fn once_the_phone_has_read_the_queue_the_commands_go_to_the_phone() {
        let mut app = App::new();
        app.goto("transfer");
        app.set_fetches(vec![queue_entry(FetchState::Paused, false)]);
        assert!(app.st.fetches_from_disk);

        app.activate(&Act::StartFetch);
        assert_eq!(app.take_fetch_cmd(), Some(FetchCmd::Start(0)));
        app.activate(&Act::PauseFetch);
        assert_eq!(app.take_fetch_cmd(), Some(FetchCmd::Pause(0)));
        app.activate(&Act::DropFetch);
        assert_eq!(app.take_fetch_cmd(), Some(FetchCmd::Drop(0)));
        assert!(app.take_fetch_scan(), "the phone answers with the queue");
    }

    #[test]
    fn only_a_verified_file_may_go_to_install() {
        let mut app = App::new();
        app.goto("transfer");
        app.set_fetches(vec![queue_entry(FetchState::Done, false)]);
        app.activate(&Act::OpenFetched);
        assert_eq!(app.page, "transfer");
        assert!(app.st.fetched.is_none());

        app.set_fetches(vec![queue_entry(FetchState::Done, true)]);
        app.activate(&Act::OpenFetched);
        assert_eq!(app.page, "install");
        assert_eq!(app.st.fetched.as_deref(), Some("/data/vela/in/a.img"));
        assert!(app.take_package_scan());
    }

    #[test]
    fn a_landed_download_asks_for_a_package_rescan() {
        let mut app = App::new();
        app.set_fetches(vec![queue_entry(FetchState::Planning, false)]);
        assert!(!app.take_package_scan());
        app.set_fetch_status(0, FetchState::Done, "", true);
        assert!(app.take_package_scan());
        assert_eq!(app.st.fetches[0].state, FetchState::Done);
        assert!(app.st.fetches[0].verified);
    }

    #[test]
    fn a_failed_download_keeps_its_reason() {
        let mut app = App::new();
        app.set_fetches(vec![queue_entry(FetchState::Planning, false)]);
        app.set_fetch_status(0, FetchState::Failed, "sha256 不符", false);
        assert_eq!(app.st.fetches[0].state, FetchState::Failed);
        assert_eq!(app.st.fetches[0].error.as_ref(), "sha256 不符");
        assert!(!app.take_package_scan());
    }

    #[test]
    fn the_demo_still_simulates_when_no_phone_queue_exists() {
        let mut app = App::new();
        app.goto("transfer");
        assert!(
            app.st.fetches.is_empty(),
            "a phone starts with an empty queue"
        );
        assert!(!app.st.fetches_from_disk);

        app.activate(&Act::AddFetch);
        app.st.url_input = "http://example.com/a.img".to_string();
        app.activate(&Act::UrlSubmit);
        // nothing on disk knows how big it is, so the demo gives it a size
        app.st.fetches[0].total = 64 * 1024 * 1024;

        app.activate(&Act::StartFetch);
        assert_eq!(app.st.fetches[0].state, FetchState::Running);
        app.tick(500.0);
        assert!(app.st.fetches[0].have > 0);
    }

    fn wifi_app(available: bool) -> App {
        let mut app = App::new();
        app.set_wifi_probe(
            available,
            if available { "" } else { "没有 wlan0" },
            available,
            false,
            "",
            "—",
            0,
        );
        app.set_wifi_networks(vec![
            WifiNetwork {
                ssid: "Open".to_string(),
                signal: -40,
                bars: 4,
                secured: false,
            },
            WifiNetwork {
                ssid: "Home".to_string(),
                signal: -60,
                bars: 3,
                secured: true,
            },
        ]);
        app
    }

    #[test]
    fn opening_wifi_scans_when_a_radio_exists() {
        let mut app = wifi_app(true);
        app.goto("settings");
        app.activate(&Act::OpenWifi);
        assert!(app.st.wifi.show);
        assert_eq!(app.take_wifi_cmd(), Some(WifiCmd::Scan));
        assert!(app.st.wifi.scanning);
    }

    #[test]
    fn without_a_radio_the_page_says_why_and_never_scans() {
        let mut app = wifi_app(false);
        app.activate(&Act::OpenWifi);
        assert!(app.st.wifi.show);
        assert_eq!(app.take_wifi_cmd(), None);
        app.activate(&Act::ScanWifi);
        assert_eq!(app.take_wifi_cmd(), None);
        assert_eq!(app.st.wifi.reason.as_ref(), "没有 wlan0");
    }

    #[test]
    fn an_open_network_joins_without_a_password() {
        let mut app = wifi_app(true);
        app.activate(&Act::OpenWifi);
        let _ = app.take_wifi_cmd();
        app.activate(&Act::SelectWifi(0));
        assert!(!app.st.wifi.typing);
        assert_eq!(
            app.take_wifi_cmd(),
            Some(WifiCmd::Connect {
                ssid: "Open".to_string(),
                psk: String::new(),
            })
        );
        assert!(app.st.wifi.connecting);
    }

    #[test]
    fn a_secured_network_asks_for_a_password_and_refuses_a_short_one() {
        let mut app = wifi_app(true);
        app.activate(&Act::OpenWifi);
        let _ = app.take_wifi_cmd();
        app.activate(&Act::SelectWifi(1));
        assert!(app.st.wifi.typing);

        app.st.wifi.psk = "short".to_string();
        app.activate(&Act::WifiConnect);
        assert_eq!(app.take_wifi_cmd(), None);
        assert!(app.st.wifi.typing, "it stays on the password step");

        app.st.wifi.psk = "longenough".to_string();
        app.activate(&Act::WifiConnect);
        assert_eq!(
            app.take_wifi_cmd(),
            Some(WifiCmd::Connect {
                ssid: "Home".to_string(),
                psk: "longenough".to_string(),
            })
        );
        assert!(!app.st.wifi.typing);
    }

    #[test]
    fn forgetting_a_network_tells_the_phone() {
        let mut app = wifi_app(true);
        app.activate(&Act::OpenWifi);
        let _ = app.take_wifi_cmd();
        app.activate(&Act::SelectWifi(1));
        app.activate(&Act::WifiForget);
        assert_eq!(
            app.take_wifi_cmd(),
            Some(WifiCmd::Forget {
                ssid: "Home".to_string(),
            })
        );
    }

    #[test]
    fn joining_reports_the_address_and_clears_the_password() {
        let mut app = wifi_app(true);
        app.st.wifi.psk = "longenough".to_string();
        app.set_wifi_joined("Home", "192.0.2.20");
        assert!(app.st.wifi.connected);
        assert_eq!(app.st.wifi.ip.as_ref(), "192.0.2.20");
        assert!(app.st.wifi.psk.is_empty());
        assert!(app.st.wifi.error.is_empty());
    }

    #[test]
    fn a_failure_keeps_its_reason_on_screen() {
        let mut app = wifi_app(true);
        app.set_wifi_busy(false, true);
        app.set_wifi_error("没有 DHCP 客户端");
        assert!(!app.st.wifi.connecting);
        assert_eq!(app.st.wifi.error.as_ref(), "没有 DHCP 客户端");
    }

    fn package_facts(name: &str, part: &str, bytes: u64) -> PackageFacts {
        PackageFacts {
            name: name.to_string(),
            size: bytes,
            sha256: String::new(),
            format: vela_host::package::Format::Unknown,
            is_delta: false,
            partitions: vec![vela_host::package::InnerPart::new(part, bytes)],
            expanded_bytes: bytes,
            notes: Vec::new(),
        }
    }

    fn package_row(name: &'static str, bytes: u64) -> Package {
        Package {
            name: Cow::Borrowed(name),
            kind: "IMG",
            size: bytes,
            verified: false,
            note: Txt::new("raw image", "raw image"),
        }
    }

    #[test]
    fn a_logical_partition_on_a_vabc_phone_is_refused_with_the_reason() {
        // the bundled device is VABC: slot b exists only as a COW snapshot
        let mut app = App::new();
        app.enable_system_commands();
        app.load_packages(
            vec![package_row("system.img", 4096)],
            vec![package_facts("system.img", "system", 4096)],
        );
        assert!(!app.st.plan_apply_allowed);
        let why = app.st.plan_apply_refusal.to_string();
        assert!(why.contains("VABC") || why.contains("super"), "{why}");
        app.activate(&Act::RunPlan);
        assert_eq!(app.take_system_cmd(), None);
    }

    #[test]
    fn a_physical_inactive_slot_image_is_still_writable() {
        let mut app = App::new();
        app.enable_system_commands();
        app.load_packages(
            vec![package_row("dtbo_a.img", 4096)],
            vec![package_facts("dtbo_a.img", "dtbo", 4096)],
        );
        assert!(app.st.plan_apply_allowed, "{}", app.st.plan_apply_refusal);
        assert!(app.st.plan_apply_refusal.is_empty());
        app.activate(&Act::RunPlan);
        assert!(app.st.plan_apply_confirm);
        assert_eq!(app.take_system_cmd(), None);
        app.activate(&Act::RunPlan);
        assert_eq!(
            app.take_system_cmd(),
            Some(SystemCmd::ApplyPackage(
                "/data/vela/in/dtbo_a.img".to_string()
            ))
        );
    }

    #[test]
    fn the_terminal_refuses_a_writing_command() {
        let mut app = App::new();
        app.enable_system_commands();
        app.goto("tools");
        app.activate(&Act::Tool(2));
        assert!(app.st.show_terminal);

        app.st.term_input = "rm -rf /data/vela".to_string();
        app.activate(&Act::TermSubmit);
        assert_eq!(app.take_term_cmd(), None, "nothing is queued for the phone");
        assert!(app.st.term_lines.iter().any(|line| line.contains("只读")));

        app.st.term_input = "dmesg | tail -5".to_string();
        app.activate(&Act::TermSubmit);
        assert_eq!(app.take_term_cmd().as_deref(), Some("dmesg | tail -5"));
    }

    #[test]
    fn tapping_the_space_key_inserts_a_space() {
        let mut app = App::new();
        app.goto("tools");
        app.activate(&Act::Tool(2));
        assert!(app.st.show_terminal);

        let space = keyboard::keys()
            .iter()
            .position(|key| matches!(key, BoardKey::Space))
            .expect("the keyboard has a space key");
        let hits = app.hits();
        let hit = hits
            .iter()
            .find(|h| matches!(h.act, Act::TermKey(i) if i == space))
            .expect("the space key is on screen")
            .clone();
        app.tap(hit.x + hit.w * 0.5, hit.y + hit.h * 0.5);
        assert_eq!(app.st.term_input, " ");

        // a tap that lands low, in what used to be a dead gap, still reaches it
        app.st.term_input.clear();
        app.tap(hit.x + hit.w * 0.5, hit.y + hit.h - 6.0);
        assert_eq!(app.st.term_input, " ");
    }

    #[test]
    fn every_key_hit_sits_where_the_keyboard_is_drawn() {
        let mut app = App::new();
        app.goto("tools");
        app.activate(&Act::Tool(2));
        let hits = app.hits();
        let keys: Vec<&Hit> = hits
            .iter()
            .filter(|h| matches!(h.act, Act::TermKey(_)))
            .collect();
        assert_eq!(keys.len(), keyboard::keys().len(), "one hit per key");

        let top = keys.iter().map(|h| h.y).fold(f32::MAX, f32::min);
        let bottom = keys.iter().map(|h| h.y + h.h).fold(f32::MIN, f32::max);
        let nav_top = vela_core::SCREEN_H - 14.0 - 60.0;
        assert!(
            top >= 400.0,
            "the keyboard must start below the output area, not at {top}"
        );
        assert!(
            bottom <= nav_top + 0.5,
            "the keyboard must not reach into the nav bar ({bottom} > {nav_top})"
        );
        // and no key may be taller than the row it belongs to plus the gap
        for hit in &keys {
            assert!(
                hit.h <= keyboard::height() / 6.0 + 30.0,
                "a key hit is {} tall at y={}",
                hit.h,
                hit.y
            );
        }
    }

    #[test]
    fn the_home_quick_cards_open_the_tools_overlays() {
        let mut app = App::new();
        assert_eq!(app.page, "home");

        app.activate(&Act::Tool(0));
        assert_eq!(app.page, "tools");
        assert!(app.st.show_backup);
        assert!(app.take_backup_scan());

        app.activate(&Act::CloseBackup);
        app.goto("home");
        assert!(!app.st.show_backup);

        app.activate(&Act::Tool(2));
        assert_eq!(app.page, "tools");
        assert!(app.st.show_terminal);
    }

    #[test]
    fn timezone_picker_queues_the_zone() {
        let mut app = App::new();
        app.enable_system_commands();
        app.goto("settings");
        app.tap(100.0, 265.0);
        assert!(app.st.show_timezone);
        app.tap(100.0, 156.0 + 27.0 * 5.0 + 13.0);
        assert!(!app.st.show_timezone);
        assert_eq!(app.st.timezone.as_ref(), "Asia/Shanghai");
        assert_eq!(
            app.take_system_cmd(),
            Some(SystemCmd::SetTimezone("Asia/Shanghai".into()))
        );
    }

    #[test]
    fn dsu_enable_button_queues_enable_and_reboot() {
        let mut app = on_dsu_page(DsuState::Disabled, true);
        app.key(Key::Enter);
        assert_eq!(app.take_system_cmd(), Some(SystemCmd::DsuBootOnce));
    }

    #[test]
    fn dsu_wipe_needs_two_taps_and_queues_once() {
        let mut app = on_dsu_page(DsuState::Disabled, true);
        // primary (enable) then wipe
        app.st.focus = 1;
        app.key(Key::Enter);
        assert!(app.st.dsu_wipe_confirm);
        assert_eq!(app.take_system_cmd(), None);
        app.key(Key::Enter);
        assert!(!app.st.dsu_wipe_confirm);
        assert_eq!(app.take_system_cmd(), Some(SystemCmd::DsuWipe));
    }

    #[test]
    fn dsu_install_queues_the_scanned_image() {
        let mut app = App::new();
        app.enable_system_commands();
        app.st.dsu = DsuState::Absent;
        app.set_dsu_candidate("gsi.img.gz", "/data/vela/in/gsi.img.gz".into());
        app.goto("storage");
        app.st.focus = 0;
        app.key(Key::Enter);
        assert!(app.st.dsu_installing);
        assert_eq!(
            app.take_system_cmd(),
            Some(SystemCmd::DsuInstall("/data/vela/in/gsi.img.gz".into()))
        );
    }

    #[test]
    fn physical_write_needs_two_taps_and_queues_the_package() {
        let mut app = App::new();
        app.enable_system_commands();
        app.set_package_dir("/data/vela/in");
        let package = Package {
            name: Cow::Borrowed("dtbo_a.img"),
            kind: "IMG",
            size: 4096,
            verified: false,
            note: Txt::new("raw image", "raw image"),
        };
        let facts = PackageFacts {
            name: "dtbo_a.img".into(),
            size: 4096,
            sha256: String::new(),
            format: vela_host::package::Format::Unknown,
            is_delta: false,
            partitions: vec![vela_host::package::InnerPart::new("dtbo", 4096)],
            expanded_bytes: 4096,
            notes: Vec::new(),
        };
        app.load_packages(vec![package], vec![facts]);
        assert!(app.st.plan_apply_allowed);
        assert_eq!(app.st.plan_apply_target.as_deref(), Some("dtbo_b"));

        app.activate(&Act::RunPlan);
        assert!(app.st.plan_apply_confirm);
        assert_eq!(app.take_system_cmd(), None);
        app.activate(&Act::RunPlan);
        assert!(!app.st.plan_apply_confirm);
        assert!(app.st.apply_running);
        assert_eq!(app.st.apply_target.as_deref(), Some("dtbo_b"));
        assert_eq!(
            app.take_system_cmd(),
            Some(SystemCmd::ApplyPackage("/data/vela/in/dtbo_a.img".into()))
        );
    }

    #[test]
    fn boot_page_reboot_queues_a_reboot() {
        let mut app = App::new();
        app.enable_system_commands();
        app.goto("boot");
        // two system cards + the DSU chevron -> next-boot card -> switch -> reboot
        app.st.focus = 5;
        app.key(Key::Enter);
        assert_eq!(app.take_system_cmd(), Some(SystemCmd::Reboot));
    }

    #[test]
    fn switching_to_the_dsu_guest_takes_two_taps() {
        let mut app = App::new();
        app.enable_system_commands();
        app.st.dsu = DsuState::Installed;
        app.goto("boot");
        app.activate(&Act::SelectSystem(1));
        assert_eq!(app.st.boot_target, 1);
        app.activate(&Act::SwitchSystem);
        assert!(app.st.boot_switch_confirm);
        assert_eq!(app.take_system_cmd(), None);
        app.activate(&Act::SwitchSystem);
        assert!(!app.st.boot_switch_confirm);
        assert_eq!(app.take_system_cmd(), Some(SystemCmd::DsuBootOnce));
    }

    #[test]
    fn switching_back_to_stock_disables_the_guest() {
        let mut app = App::new();
        app.enable_system_commands();
        app.st.systems[0].active = false;
        app.st.boot_target = 0;
        app.goto("boot");
        app.activate(&Act::SwitchSystem);
        app.activate(&Act::SwitchSystem);
        assert_eq!(app.take_system_cmd(), Some(SystemCmd::BootStock));
    }

    #[test]
    fn switching_is_refused_off_the_phone_or_without_a_guest() {
        let mut host = App::new();
        host.goto("boot");
        host.activate(&Act::SelectSystem(1));
        host.activate(&Act::SwitchSystem);
        assert!(!host.st.boot_switch_confirm);
        assert_eq!(host.take_system_cmd(), None);

        let mut phone = App::new();
        phone.enable_system_commands();
        phone.st.dsu = DsuState::Absent;
        phone.goto("boot");
        phone.activate(&Act::SelectSystem(1));
        phone.activate(&Act::SwitchSystem);
        assert_eq!(phone.take_system_cmd(), None);
    }

    #[test]
    fn leaving_the_boot_page_drops_the_pending_confirm() {
        let mut app = App::new();
        app.enable_system_commands();
        app.st.dsu = DsuState::Installed;
        app.goto("boot");
        app.activate(&Act::SelectSystem(1));
        app.activate(&Act::SwitchSystem);
        assert!(app.st.boot_switch_confirm);
        app.goto("home");
        app.goto("boot");
        assert!(!app.st.boot_switch_confirm);
    }

    #[test]
    fn a_real_write_is_never_finished_by_the_clock() {
        let mut app = App::new();
        app.enable_system_commands();
        app.st.apply_running = true;
        app.install = Some(0.0);
        app.tick(60_000.0);
        assert!(app.st.apply_running);
        assert_eq!(app.install, Some(0.0));
        assert!(app.st.toast.is_none());
    }

    #[test]
    fn a_failed_write_does_not_end_with_a_finish_toast() {
        let mut app = App::new();
        app.enable_system_commands();
        app.st.apply_running = true;
        app.install = Some(0.4);
        app.finish_apply(false);
        app.tick(60_000.0);
        assert_eq!(app.install, None);
        assert!(app.st.toast.is_none());
    }

    #[test]
    fn a_finished_write_still_reports_once() {
        let mut app = App::new();
        app.enable_system_commands();
        app.st.apply_running = true;
        app.install = Some(0.4);
        app.finish_apply(true);
        app.tick(1_000.0);
        assert_eq!(app.install, None);
        assert!(app.st.toast.is_some());
    }

    #[test]
    fn dsu_disable_button_queues_the_command() {
        let mut app = on_dsu_page(DsuState::Installed, true);
        app.key(Key::Enter);
        assert_eq!(app.take_system_cmd(), Some(SystemCmd::DsuDisable));
    }

    #[test]
    fn host_does_not_queue_dsu_commands() {
        let mut app = on_dsu_page(DsuState::Disabled, false);
        app.key(Key::Enter);
        assert_eq!(app.take_system_cmd(), None);
        assert!(app
            .st
            .toast
            .as_ref()
            .map(|t| t.text.contains("只在手机上"))
            .unwrap_or(false));
    }
}
