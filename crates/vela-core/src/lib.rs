//! Vela core: design tokens, copy and the interface view-model.
//!
//! This crate is dependency free and platform independent so it can be shared
//! by the host preview, the on-device renderer and any future test harness.

pub mod i18n;
pub mod ledger;
pub mod profile;
pub mod state;
pub mod tokens;

pub use i18n::{familiar_model, pick, timezone_label, Lang, Txt};
pub use ledger::{ledger_line, parse_ledger_line};
pub use state::{
    gib, human_size, mmss, BackupFile, BackupPart, ChainLink, Change, Checkpoint, DsuState, Fetch,
    FetchState, FileEntry, FsckTarget, Icon, Level, LogLine, Package, PlanRisk, PlanStep,
    RecipeFile, RollbackEntry, Setting, SigState, Source, State, StorageKind, StorageRow, System,
    SystemKind, Toast, Tool, TriageCheck, Wifi, WifiNetwork, BACKUP_PAGE, ROLLBACK_PAGE, TIMEZONES,
};
pub use tokens::*;
