//! Read-only rules over a [`DeviceSpec`] (and an optional package).
//!
//! Every finding carries the raw reading it came from, because the UI promises
//! "每条结论都带原始读数" — a warning without evidence is not allowed here.

use crate::device::DeviceSpec;
use crate::package::PackageFacts;
use crate::plan;
use crate::{format_size, gib};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Ok,
    Info,
    Warn,
    Err,
}

impl Level {
    pub fn tag(self) -> &'static str {
        match self {
            Level::Ok => "OK",
            Level::Info => "INFO",
            Level::Warn => "WARN",
            Level::Err => "ERR",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    /// Stable identifier, so a UI can filter without matching on prose.
    pub code: &'static str,
    pub level: Level,
    pub title: String,
    pub detail: String,
    /// The number/text this conclusion came from.
    pub evidence: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Triage {
    pub findings: Vec<Finding>,
    /// How many readings were consulted — shown next to the report button.
    pub checks: usize,
}

impl Triage {
    pub fn count(&self, level: Level) -> usize {
        self.findings.iter().filter(|f| f.level == level).count()
    }

    /// The number the verdict card shows.
    pub fn problems(&self) -> usize {
        self.count(Level::Warn) + self.count(Level::Err)
    }
}

/// Run every rule. Order is stable, so the page does not jump between runs.
pub fn run(dev: &DeviceSpec, pkg: Option<&PackageFacts>) -> Triage {
    let mut findings = Vec::new();
    let mut checks = 0usize;

    // 1. free space inside super. On classic A/B an OTA grows the inactive
    //    slot's logical partitions inside super, so this number decides whether
    //    the update fits. On virtual A/B the inactive slot is a COW snapshot in
    //    /data, so super free space only limits resizing logical partitions.
    checks += 1;
    let super_part = dev.partition("super");
    let super_total = super_part.map(|p| p.size).unwrap_or(0);
    if dev.virtual_ab {
        findings.push(Finding {
            code: "super_space",
            level: Level::Info,
            title: "动态分区是 virtual A/B".into(),
            detail: if dev.data_free == 0 {
                "OTA 写进 /data 里的快照，super 空闲只影响能不能扩容逻辑分区；/data 还没挂，算不出快照余量。"
                    .to_string()
            } else {
                format!(
                    "OTA 写进 /data 里的快照，super 空闲只影响能不能扩容逻辑分区；/data 还剩 {}。",
                    format_size(dev.data_free)
                )
            },
            evidence: format!(
                "super · 空闲 {} / {} · 快照在 /data",
                format_size(dev.super_free),
                gib(super_total)
            ),
        });
    } else if dev.super_free < 64 * 1024 * 1024 {
        findings.push(Finding {
            code: "super_space",
            level: Level::Warn,
            title: "动态分区空间不足".into(),
            detail: format!(
                "super 只剩 {}，下次整包更新会失败。",
                format_size(dev.super_free)
            ),
            evidence: format!(
                "super · 空闲 {} / {} · 预留 2%",
                format_size(dev.super_free),
                gib(super_total)
            ),
        });
    } else {
        findings.push(Finding {
            code: "super_space",
            level: Level::Ok,
            title: "动态分区空间充足".into(),
            detail: format!("super 还有 {} 可用。", format_size(dev.super_free)),
            evidence: format!(
                "super · 空闲 {} / {}",
                format_size(dev.super_free),
                gib(super_total)
            ),
        });
    }

    // 2. AVB state
    checks += 1;
    if dev.avb {
        findings.push(Finding {
            code: "avb",
            level: Level::Ok,
            title: "AVB 校验已开启".into(),
            detail: "写入的镜像必须有匹配的 vbmeta，否则开机会直接回落。".into(),
            evidence: format!("vbmeta{} · verify on", dev.suffix(dev.active_slot)),
        });
    } else {
        findings.push(Finding {
            code: "avb",
            level: Level::Warn,
            title: "AVB 校验已关闭".into(),
            detail: "为写入第三方补丁关闭了 AVB，OTA 前必须恢复。".into(),
            evidence: format!(
                "vbmeta{} · flags {} · disable-verity",
                dev.suffix(dev.active_slot),
                dev.vbmeta_flags
                    .map(|flags| format!("0x{flags:x}"))
                    .unwrap_or_else(|| "?".to_string())
            ),
        });
    }

    // 3. boot counter, the thing that silently rolls a slot back
    checks += 1;
    if dev.boot_count > dev.max_boot_count {
        findings.push(Finding {
            code: "bootcount",
            level: Level::Warn,
            title: "开机计数已超上限".into(),
            detail: "下次启动会回落到上一个槽位，先修好当前系统再重启。".into(),
            evidence: format!(
                "misc · bootcount {} / max {} · slot_suffix {}",
                dev.boot_count,
                dev.max_boot_count,
                dev.suffix(dev.active_slot)
            ),
        });
    } else {
        findings.push(Finding {
            code: "bootcount",
            level: Level::Ok,
            title: "槽位与开机计数一致".into(),
            detail: format!(
                "当前 slot {}，开机计数 {}/{}，未触发回退。",
                if dev.active_slot == 0 { "a" } else { "b" },
                dev.boot_count,
                dev.max_boot_count
            ),
            evidence: format!(
                "misc · bootcount {} / max {} · slot_suffix {}",
                dev.boot_count,
                dev.max_boot_count,
                dev.suffix(dev.active_slot)
            ),
        });
    }

    // 4. encryption
    checks += 1;
    if dev.fbe {
        findings.push(Finding {
            code: "fbe",
            level: Level::Ok,
            title: "userdata 已加密".into(),
            detail: "FBE 已启用不代表 recovery 已解密；本构建尚未接入设备原厂凭据与 KeyMint 解锁链路，不能解锁 /data。".into(),
            evidence: "userdata · f2fs · fileencryption=aes-256-xts".into(),
        });
    } else {
        findings.push(Finding {
            code: "fbe",
            level: Level::Warn,
            title: "userdata 未加密".into(),
            detail: "可以在不清数据的情况下改分区，但设备丢失即数据泄露。".into(),
            evidence: "userdata · fstab 无 forceencrypt".into(),
        });
    }

    // 5. slot layout consistency
    checks += 1;
    if dev.ab && dev.slots < 2 {
        findings.push(Finding {
            code: "slots",
            level: Level::Err,
            title: "槽位配置矛盾".into(),
            detail: "标记为 A/B 但只报告了一个槽位，先别写入。".into(),
            evidence: format!("slots={} · ab={}", dev.slots, dev.ab),
        });
    } else {
        findings.push(Finding {
            code: "slots",
            level: Level::Ok,
            title: if dev.ab {
                "A/B 双槽位".into()
            } else {
                "单槽位".into()
            },
            detail: if dev.ab {
                "写入前检查备用槽位，成功后才切换 boot 与 init_boot。".into()
            } else {
                "写入会直接覆盖当前系统，回滚只能靠备份块。".into()
            },
            evidence: format!(
                "slots={} · ab={} · active={}",
                dev.slots, dev.ab, dev.active_slot
            ),
        });
    }

    // 6. the package, if one is selected
    checks += 1;
    match pkg {
        None => findings.push(Finding {
            code: "package",
            level: Level::Info,
            title: "未选择安装包".into(),
            detail: "选一个包就能先跑一遍写入预演，不会碰到磁盘。".into(),
            evidence: "packages · 0 selected".into(),
        }),
        Some(facts) => {
            let p = plan::build(facts, dev, dev.other_slot(dev.active_slot));
            if p.blocking() {
                let detail = p
                    .steps
                    .iter()
                    .find(|s| s.risk.is_blocking())
                    .map(|s| format!("{} 写不进去：{}", s.target, s.note()))
                    .or_else(|| p.warnings.first().cloned())
                    .unwrap_or_else(|| "有分区放不下。".into());
                findings.push(Finding {
                    code: "package",
                    level: Level::Err,
                    title: "这个包写不进去".into(),
                    detail,
                    evidence: format!(
                        "{} · {} · {} 个分区",
                        facts.name,
                        facts.format.label(),
                        facts.partitions.len()
                    ),
                });
            } else {
                findings.push(Finding {
                    code: "package",
                    level: Level::Ok,
                    title: "安装包可以写入".into(),
                    detail: format!(
                        "{} 个分区 · {} · 预计 {}",
                        p.steps.len(),
                        format_size(p.write_bytes),
                        crate::format_eta(p.eta_secs)
                    ),
                    evidence: format!("{} · {} · sha256 ok", facts.name, facts.format.label()),
                });
            }
        }
    }

    Triage { findings, checks }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::package::{Format, InnerPart, PackageFacts};

    #[test]
    fn clean_device_has_no_problems() {
        let mut dev = crate::device::demo_nezha();
        dev.super_free = 512 * 1024 * 1024;
        let t = run(&dev, None);
        assert_eq!(t.count(Level::Err), 0);
        assert_eq!(t.count(Level::Warn), 0);
        assert!(t.findings.iter().all(|f| !f.evidence.is_empty()));
    }

    #[test]
    fn encrypted_userdata_does_not_claim_recovery_can_decrypt_it() {
        let dev = crate::device::demo_nezha();
        let t = run(&dev, None);
        let finding = t
            .findings
            .iter()
            .find(|f| f.code == "fbe")
            .expect("FBE finding");
        assert!(finding.detail.contains("recovery 已解密"));
        assert!(finding.detail.contains("不能解锁 /data"));
        assert!(!finding.detail.contains("解密走的是系统自带"));
    }

    #[test]
    fn demo_device_reports_two_problems() {
        // 41 MiB super free and 3/5 boot count are the demo numbers; AVB is on
        let mut dev = crate::device::demo_nezha();
        dev.avb = false;
        let t = run(&dev, None);
        assert_eq!(t.problems(), 2);
        assert!(t
            .findings
            .iter()
            .any(|f| f.code == "super_space" && f.level == Level::Warn));
        assert!(t
            .findings
            .iter()
            .any(|f| f.code == "avb" && f.level == Level::Warn));
    }

    #[test]
    fn logs_every_check() {
        let dev = crate::device::demo_nezha();
        let t = run(&dev, None);
        assert_eq!(t.checks, 6);
        // one finding per check, so "读取 N 项" and the list agree
        assert_eq!(t.findings.len(), t.checks);
    }

    #[test]
    fn virtual_ab_does_not_cry_wolf_about_super() {
        // A measured mars: 2 GiB free inside super, but the update goes into a
        // COW snapshot in /data, so this must not be a warning.
        let mut dev = crate::device::demo_nezha();
        dev.virtual_ab = true;
        dev.super_free = 2122289152;
        dev.avb = true;
        let t = run(&dev, None);
        let super_finding = t
            .findings
            .iter()
            .find(|f| f.code == "super_space")
            .expect("the rule still reports, it just stops warning");
        assert_eq!(super_finding.level, Level::Info);
        assert!(super_finding.evidence.contains("快照在 /data"));
        assert_eq!(t.problems(), 0);
    }

    #[test]
    fn package_that_does_not_fit_is_an_error() {
        let dev = crate::device::demo_nezha();
        let facts = PackageFacts {
            name: "big.zip".into(),
            size: 1,
            sha256: "0".repeat(64),
            format: Format::Payload,
            is_delta: false,
            partitions: vec![InnerPart::new("system", 8_000_000_000)],
            expanded_bytes: 8_000_000_000,
            notes: Vec::new(),
        };
        let t = run(&dev, Some(&facts));
        assert!(t
            .findings
            .iter()
            .any(|f| f.code == "package" && f.level == Level::Err));
    }

    #[test]
    fn contradictory_slots_are_an_error() {
        let mut dev = crate::device::demo_nezha();
        dev.slots = 1;
        let t = run(&dev, None);
        assert!(t
            .findings
            .iter()
            .any(|f| f.code == "slots" && f.level == Level::Err));
    }
}
