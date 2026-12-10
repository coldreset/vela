//! The part of Vela that does not need a phone.
//!
//! ```text
//! device spec  ──►  package inspection  ──►  write plan  ──►  triage findings
//! (text file)       (magic bytes, sha256)    (bytes, risk)     (rules + evidence)
//! ```
//!
//! * [`device`] — model a phone from `/proc`, GPT and `androidboot.*`, or from a
//!   text fixture on the host so the rest can be tested.
//! * [`payload`] — decode a `payload.bin` manifest with a 60-line protobuf walker.
//! * [`package`] — recognise formats, stream a SHA-256, list what gets written.
//! * [`plan`] — ordered writes with free-space checks, backup size and ETA.
//! * [`triage`] — read-only rules, each finding carrying its raw evidence.
//!
//! Everything is deterministic and side-effect free: `vela-cli` is the only place
//! that touches the filesystem, and it only ever reads.

pub mod aes_gcm;
pub mod apply;
#[cfg(unix)]
pub mod binder;
pub mod data_mount;
pub mod device;
#[cfg(unix)]
pub mod dm;
pub mod fbe;
pub mod fetch;
pub mod hidl;
pub mod http;
pub mod keymaster;
#[cfg(unix)]
pub mod km41;
pub mod lp;
pub mod metadata;
pub mod package;
pub mod payload;
pub mod plan;
pub mod probe;
pub mod proto;
pub mod recipe;
pub mod release;
pub mod sha256;
pub mod sha512;
pub mod sig;
pub mod storage;
pub mod term;
pub mod triage;
pub mod wifi;

pub use device::{DeviceSpec, Partition};
pub use fetch::{fetch_to, verify, FetchPlan, Transport, Verified};
pub use package::{Format, InnerPart, PackageFacts};
pub use plan::{Action, Plan, PlanStep, Risk};
pub use recipe::{Op, Recipe, RecipeError, Step};
pub use release::{is_newer, Artifact, Release, ReleaseError};
pub use sha256::{sha256_hex, Sha256};
pub use triage::{Finding, Level, Triage};

/// `41 MiB`, `6.0 GiB`, `512 B` — the same strings the UI renders.
pub fn format_size(bytes: u64) -> String {
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    const KIB: f64 = 1024.0;
    let b = bytes as f64;
    if b >= GIB {
        format!("{:.1} GiB", b / GIB)
    } else if b >= MIB {
        format!("{:.0} MiB", b / MIB)
    } else if b >= KIB {
        format!("{:.0} KiB", b / KIB)
    } else {
        format!("{bytes} B")
    }
}

/// Always in GiB with one decimal — used where a total is compared to a total.
pub fn gib(bytes: u64) -> String {
    format!("{:.1} GiB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
}

/// `01:40` for 100 seconds; hours are folded into the leading field.
pub fn format_eta(secs: u32) -> String {
    let m = secs / 60;
    let s = secs % 60;
    format!("{m:02}:{s:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_like_the_ui() {
        assert_eq!(format_size(512), "512 B");
        assert_eq!(format_size(41 * 1024 * 1024), "41 MiB");
        assert_eq!(format_size(6 * 1024 * 1024 * 1024), "6.0 GiB");
        assert_eq!(gib(4 * 1024 * 1024 * 1024 + 200 * 1024 * 1024), "4.2 GiB");
    }

    #[test]
    fn eta_pads() {
        assert_eq!(format_eta(100), "01:40");
        assert_eq!(format_eta(3), "00:03");
        assert_eq!(format_eta(600), "10:00");
    }
}
