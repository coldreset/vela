//! The change ledger's on-disk format.
//!
//! The phone appends one tab-separated line per finished write to
//! `/data/vela/ledger.log`. The file stays language neutral: actions and
//! sources are keys, and the copy lives here so the two languages cannot drift
//! apart and a line written by an older build still reads.

use crate::i18n::Txt;
use crate::state::{human_size, Change};

/// `time \t action \t source \t target \t bytes \t hash \t reversible`
///
/// `bytes` is `-` when the operation has no meaningful size (a filesystem
/// repair, for instance).
pub fn ledger_line(
    time: &str,
    action: &str,
    source: &str,
    target: &str,
    bytes: Option<u64>,
    hash: &str,
    reversible: bool,
) -> String {
    let hash: String = hash
        .chars()
        .filter(|c| !c.is_whitespace())
        .take(12)
        .collect();
    let bytes = match bytes {
        Some(n) => n.to_string(),
        None => "-".to_string(),
    };
    format!(
        "{}\t{}\t{}\t{}\t{}\t{}\t{}",
        clean(time),
        clean(action),
        clean(source),
        clean(target),
        bytes,
        hash,
        if reversible { 1 } else { 0 }
    )
}

fn clean(field: &str) -> String {
    field.replace(['\t', '\n', '\r'], " ").trim().to_string()
}

/// Read one line back. Anything that is not a full record is skipped rather
/// than half-shown: a truncated tail must not become a fake change.
pub fn parse_ledger_line(line: &str) -> Option<Change> {
    let mut fields = line.split('\t');
    let time = fields.next()?.trim();
    let action = fields.next()?.trim();
    let source = fields.next()?.trim();
    let target = fields.next()?.trim();
    let bytes = fields.next()?.trim();
    let hash = fields.next().unwrap_or("").trim();
    let reversible = fields.next()?.trim() == "1";
    if time.is_empty() || action.is_empty() || target.is_empty() {
        return None;
    }
    let size = if bytes == "-" {
        "—".to_string()
    } else {
        human_size(bytes.parse().ok()?)
    };
    Some(Change {
        time: time.to_string(),
        action: ledger_action(action),
        target: target.to_string(),
        size,
        hash: hash.to_string(),
        source: ledger_source(source),
        reversible,
    })
}

/// Copy for a ledger action key. An unknown key is shown as written, so a line
/// from a newer build stays readable instead of turning into "unknown".
pub fn ledger_action(key: &str) -> Txt {
    match key {
        "write_image" => Txt::new("写入镜像", "write image"),
        "restore" => Txt::new("从备份恢复", "restore from backup"),
        "rollback" => Txt::new("写回原块", "roll back original blocks"),
        "fsck_repair" => Txt::new("修复文件系统", "repair filesystem"),
        "dsu_install" => Txt::new("安装 DSU 访客", "install DSU guest"),
        "dsu_wipe" => Txt::new("擦除 DSU 访客", "wipe DSU guest"),
        other => Txt::same(other.to_string()),
    }
}

/// Copy for a ledger source key.
pub fn ledger_source(key: &str) -> Txt {
    match key {
        "local" => Txt::new("本机包", "local package"),
        "package" => Txt::new("整包", "package"),
        "backup" => Txt::new("备份池", "backup pool"),
        "tool" => Txt::new("工具箱", "toolbox"),
        "dsu" => Txt::new("DSU", "DSU"),
        other => Txt::same(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::Lang;

    #[test]
    fn a_line_round_trips_with_its_copy() {
        let line = ledger_line(
            "09:41",
            "write_image",
            "local",
            "dtbo_b",
            Some(4096),
            "97ebd40c1234",
            true,
        );
        let change = parse_ledger_line(&line).expect("a full record parses");
        assert_eq!(change.time, "09:41");
        assert_eq!(change.action.get(Lang::Zh), "写入镜像");
        assert_eq!(change.action.get(Lang::En), "write image");
        assert_eq!(change.target, "dtbo_b");
        assert_eq!(change.size, "4 KiB");
        assert_eq!(change.hash, "97ebd40c1234");
        assert!(change.reversible);
    }

    #[test]
    fn an_operation_without_a_size_says_so() {
        let line = ledger_line("09:41", "fsck_repair", "tool", "userdata", None, "", false);
        let change = parse_ledger_line(&line).expect("a full record parses");
        assert_eq!(change.size, "—");
        assert!(change.hash.is_empty());
    }

    #[test]
    fn a_truncated_or_broken_line_is_skipped() {
        assert!(parse_ledger_line("09:41\twrite_image\tlocal\tdtbo_b").is_none());
        assert!(
            parse_ledger_line("09:41\twrite_image\tlocal\tdtbo_b\tnot-a-number\t\t1").is_none()
        );
        assert!(parse_ledger_line("").is_none());
    }

    #[test]
    fn tabs_and_newlines_in_a_target_cannot_break_the_format() {
        let line = ledger_line(
            "09:41",
            "restore",
            "backup",
            "boot\nb\t0",
            Some(1),
            "",
            false,
        );
        assert_eq!(line.lines().count(), 1);
        let change = parse_ledger_line(&line).expect("still one record");
        assert_eq!(change.target, "boot b 0");
        assert!(!change.reversible);
    }

    #[test]
    fn an_unknown_key_is_shown_as_written() {
        let change = parse_ledger_line("09:41\tshrink_super\tlocal\tsuper\t1024\t\t0")
            .expect("a full record parses");
        assert_eq!(change.action.get(Lang::En), "shrink_super");
        assert_eq!(change.source.get(Lang::Zh), "本机包");
    }
}
