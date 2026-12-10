//! Interaction model: every page publishes where its controls live and what
//! tapping one of them means.
//!
//! Layout lives once: `draw()` paints the pixels, `hits()` returns the same
//! rectangles for the pointer and the physical-key cursor. The renderer draws
//! the focus ring from this list, so a page can never disagree with itself about
//! where a control is.

use vela_core::{Txt, SCREEN_W};

use crate::widgets;

/// A control rectangle in dp plus the action it triggers.
#[derive(Clone, Debug)]
pub struct Hit {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// Corner radius used when the focus ring is drawn.
    pub radius: f32,
    pub act: Act,
}

impl Hit {
    pub fn new(x: f32, y: f32, w: f32, h: f32, radius: f32, act: Act) -> Self {
        Self {
            x,
            y,
            w,
            h,
            radius,
            act,
        }
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

/// What a tap or an Enter press does.
#[derive(Clone, Debug)]
pub enum Act {
    /// Switch to another page.
    Go(&'static str),
    /// Pick the install source at this index.
    SetSource(usize),
    /// Pick the package at this index.
    SetPackage(usize),
    /// Pick the recipe at this index.
    SetRecipe(usize),
    ToggleVerify,
    ToggleReboot,
    /// Leave the install page for the write plan.
    StartInstall,
    /// Commit the plan and start writing.
    RunPlan,
    /// Make this system the next boot target.
    SelectSystem(usize),
    /// Boot the selected system on the next reset.
    SwitchSystem,
    /// Enable the DSU guest for a single boot.
    DsuEnableOnce,
    /// Enable the DSU guest and reboot into it.
    DsuBootOnce,
    /// Disable the DSU guest so the next boot goes back to stock.
    DsuDisable,
    /// Wipe the DSU guest and its separate userdata.
    DsuWipe,
    /// Install a GSI found in /data/vela/in into the DSU.
    DsuInstall,
    Reboot,
    /// Roll back to checkpoint `i`.
    Rollback(usize),
    /// Turn the rollback pool one page back or forward.
    RollbackPage(i32),
    /// Start or resume the selected download.
    StartFetch,
    /// Make this card the one the controls act on.
    SelectFetch(usize),
    /// Open the "add a download" overlay.
    AddFetch,
    /// Press the on-screen keyboard key at this index while adding a download.
    UrlKey(usize),
    /// Type into this field of the add-download overlay (0 = URL, 1 = SHA-256).
    UrlField(u8),
    /// Queue what was typed.
    UrlSubmit,
    /// Close the add-download overlay.
    CloseUrl,
    /// Pause it; the partial file stays for the next try.
    PauseFetch,
    /// Throw the partial file away and go back to "ready".
    DropFetch,
    /// Close the read-only kernel-log overlay.
    CloseLog,
    /// Close the storage overview.
    CloseStorage,
    /// Re-read the block devices and their mount points.
    StorageScan,
    /// Open the power panel: where the device boots next, or off.
    OpenPower,
    /// Close the power panel without rebooting.
    ClosePower,
    /// Reboot to the target at this index: system, bootloader, recovery, off.
    Power(u8),
    /// Adopt the zone at this index and persist it for the next boot.
    SetTimezone(usize),
    /// Close the timezone picker without changing anything.
    CloseTimezone,
    /// Enter a directory or describe a file from the read-only browser.
    OpenEntry(usize),
    /// Move one directory up in the browser.
    FilesUp,
    /// Close the file browser.
    CloseFiles,
    /// Press the on-screen keyboard key at this index.
    TermKey(usize),
    /// Run the command typed in the terminal.
    TermSubmit,
    /// Close the terminal overlay.
    CloseTerminal,
    /// Pick the filesystem at this index in the repair overlay.
    FsckSelect(usize),
    /// Run the read-only check on the selected filesystem.
    FsckCheck,
    /// Arm, then confirm, a repair of the selected filesystem.
    FsckRepair,
    /// Close the filesystem overlay.
    CloseFsck,
    /// Close the `/data` unlock overlay.
    CloseFbe,
    /// Switch the backup overlay between dumping and restoring.
    BackupTab(usize),
    /// Pick the partition or image at this index in the current list.
    BackupSelect(usize),
    /// Turn the backup list one page back or forward.
    BackupPage(i32),
    /// Dump the selected partition, or arm and then confirm a restore.
    BackupRun,
    /// Close the backup overlay.
    CloseBackup,
    /// Pick the USB mode at this index.
    UsbSelect(usize),
    /// Ask the phone to switch the USB gadget to the selected mode.
    UsbApply,
    /// Close the USB overlay.
    CloseUsb,
    /// Jump to Tools and open the USB overlay, from another page.
    OpenUsb,
    /// Open the freshly verified file in the install page.
    OpenFetched,
    /// Grow or shrink the second system's image by one step.
    NudgeRootfs(i32),
    /// Jump to a position in the size range, in percent of the span.
    SetRootfsFrac(u16),
    /// Adopt the picked size for the pending plan.
    ApplyRootfs,
    /// Open the Wi-Fi page (from settings, transfer or tools).
    OpenWifi,
    CloseWifi,
    /// Ask the radio for the networks around it.
    ScanWifi,
    /// Pick a network from the scan list.
    SelectWifi(usize),
    /// Press the on-screen keyboard key at this index while typing a password.
    WifiKey(usize),
    /// Join the selected network with what was typed.
    WifiConnect,
    /// Leave the password step and go back to the list.
    WifiBack,
    /// Forget the selected network.
    WifiForget,
    Tool(usize),
    Setting(usize),
    ToggleLang,
    /// Export the current report / plan.
    Export,
    /// Write the triage verdict to a file; `Export` is the plan.
    ExportTriage,
    /// Pure feedback: nothing changes on disk.
    Note(Txt),
}

/// The five bottom-tab rectangles, in `NAV_ITEMS` order.
pub fn nav_hits() -> Vec<Hit> {
    let bar_w = SCREEN_W - 16.0 * 2.0;
    let cell = bar_w / widgets::NAV_ITEMS.len() as f32;
    widgets::NAV_ITEMS
        .iter()
        .enumerate()
        .map(|(i, (_, _, _))| {
            let page = match i {
                0 => "home",
                1 => "install",
                2 => "boot",
                3 => "tools",
                _ => "settings",
            };
            Hit::new(
                16.0 + cell * i as f32,
                800.0 - 14.0 - 60.0,
                cell,
                60.0,
                18.0,
                Act::Go(page),
            )
        })
        .collect()
}

/// Append the nav bar to a page's own controls.
pub fn with_nav(mut hits: Vec<Hit>) -> Vec<Hit> {
    hits.extend(nav_hits());
    hits
}

/// Index of the control under `(x, y)`, last one wins (later = on top).
pub fn hit_at(hits: &[Hit], x: f32, y: f32) -> Option<usize> {
    hits.iter()
        .rposition(|h| h.contains(x, y))
        .or_else(|| hits.iter().position(|h| h.contains(x, y)))
}
