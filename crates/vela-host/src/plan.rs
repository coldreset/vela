//! Turn "this package, this device, this slot" into an ordered list of writes,
//! with the numbers a person needs before agreeing to it: bytes, free space,
//! risk, how much gets backed up, and how long it should take.
//!
//! This is the same computation the write-plan page renders — see
//! `vela-cli plan` for the text version.

use crate::device::DeviceSpec;
use crate::package::{Format, PackageFacts};

/// What a step does with the bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    WriteImage,
    WriteSparse,
    ExtractRootfs,
    WriteFromManifest,
    /// Wipe a partition without writing anything into it.
    Erase,
    /// Move the active slot (only meaningful on A/B).
    SetSlot,
}

impl Action {
    pub fn label(self) -> &'static str {
        match self {
            Action::WriteImage => "写入镜像",
            Action::WriteSparse => "展开 sparse",
            Action::ExtractRootfs => "解压到 /data",
            Action::WriteFromManifest => "按 manifest 写入",
            Action::Erase => "擦除分区",
            Action::SetSlot => "切换启动槽",
        }
    }
}

/// How comfortable the write is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Risk {
    Ok,
    /// Fits, but leaves less than 2% headroom.
    Tight {
        free: u64,
    },
    /// Does not fit at all.
    NoSpace {
        free: u64,
    },
    /// The device has no such partition (wrong codename, or a slot mismatch).
    Missing,
}

impl Risk {
    pub fn is_blocking(self) -> bool {
        matches!(self, Risk::NoSpace { .. } | Risk::Missing)
    }

    pub fn note(self) -> String {
        match self {
            Risk::Ok => "可回滚 · 已备份原块".to_string(),
            Risk::Tight { free } => format!("空间紧 · 剩 {}", crate::format_size(free)),
            Risk::NoSpace { free } => format!("空间不足 · 只有 {}", crate::format_size(free)),
            Risk::Missing => "设备上没有这个分区".to_string(),
        }
    }
}

/// One destination range for a step. A physical partition has one; a logical
/// partition may be split across several extents inside `super`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WriteSegment {
    /// Offset inside the source image.
    pub src_offset: u64,
    /// Offset inside the destination disk.
    pub dst_offset: u64,
    pub len: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanStep {
    /// Bare partition name, e.g. `super`.
    pub part: String,
    /// Concrete target on the device, e.g. `boot_b` or `/data/vela/rootfs`.
    pub target: String,
    pub action: Action,
    pub bytes: u64,
    pub risk: Risk,
    pub reversible: bool,
    /// Disk the bytes go to; `None` means the bare `part` name.
    pub disk: Option<String>,
    /// Empty means one segment from offset 0.
    pub segments: Vec<WriteSegment>,
}

impl PlanStep {
    /// One line a person can read: what happens if it goes wrong.
    pub fn note(&self) -> String {
        // a slot switch writes one field in misc and an erase writes nothing at
        // all, so the backup/space wording would be a lie for both
        match self.action {
            Action::SetSlot => return "只改 misc · 不动分区".to_string(),
            Action::Erase => return "擦除后不可回滚".to_string(),
            _ => {}
        }
        match self.risk {
            Risk::Ok if self.reversible => "可回滚 · 已备份原块".to_string(),
            Risk::Ok => "可写 · 未备份".to_string(),
            Risk::Tight { free } if self.reversible => {
                format!("空间紧 · 剩 {}", crate::format_size(free))
            }
            Risk::Tight { free } => {
                format!("空间紧 · 剩 {} · 未备份", crate::format_size(free))
            }
            other => other.note(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub package: String,
    pub package_bytes: u64,
    pub slot: u8,
    pub steps: Vec<PlanStep>,
    /// Bytes of original data kept so the write can be undone.
    pub backup_bytes: u64,
    pub write_bytes: u64,
    pub eta_secs: u32,
    pub warnings: Vec<String>,
    /// A delta payload carries patches, not whole partitions: it needs the old
    /// image already on the device, so this build refuses it.
    pub delta: bool,
    /// Always true until a real block device is behind this.
    pub dry_run: bool,
}

impl Plan {
    pub fn blocking(&self) -> bool {
        self.delta || self.steps.iter().any(|s| s.risk.is_blocking())
    }

    pub fn reversible(&self) -> bool {
        self.steps.iter().all(|s| s.reversible)
    }
}

/// 912 MiB/s is the number the mock device shows; the real one comes from a
/// rolling average once there is a block device to write to.
/// Streaming rate measured on the demo phone; used for every estimate.
pub const ASSUMED_BYTES_PER_SEC: u64 = 912 * 1024 * 1024;

pub fn build(facts: &PackageFacts, dev: &DeviceSpec, slot: u8) -> Plan {
    build_impl(facts, dev, slot, None)
}

/// The same plan, but logical partitions are placed at their real extents
/// inside `super` instead of being treated as whole physical disks.
pub fn build_with_super(
    facts: &PackageFacts,
    dev: &DeviceSpec,
    slot: u8,
    layout: &crate::lp::SuperLayout,
) -> Plan {
    build_impl(facts, dev, slot, Some(layout))
}

fn build_impl(
    facts: &PackageFacts,
    dev: &DeviceSpec,
    slot: u8,
    layout: Option<&crate::lp::SuperLayout>,
) -> Plan {
    let slot = if dev.ab { slot.min(1) } else { 0 };
    let mut steps = Vec::new();
    let mut warnings = Vec::new();

    if facts.format == Format::TarGz || facts.format == Format::TarZst {
        steps.push(PlanStep {
            part: "rootfs".to_string(),
            target: "/data/vela/rootfs".to_string(),
            action: Action::ExtractRootfs,
            bytes: facts.size,
            risk: if dev.data_free >= facts.size {
                Risk::Ok
            } else {
                Risk::NoSpace {
                    free: dev.data_free,
                }
            },
            reversible: false,
            disk: None,
            segments: Vec::new(),
        });
    } else {
        // Logical partitions share one `super` budget, so it has to be spent
        // down across steps instead of being compared per partition.
        let super_total = dev.partition("super").map(|p| p.size).unwrap_or(0);
        let super_reserve = super_total / 50;
        let mut super_budget = dev.super_free;

        for part in &facts.partitions {
            let slotted = dev.slotted(&part.name, slot);
            if let Some(lp) = layout
                .and_then(|l| l.partition(&slotted))
                .filter(|p| p.is_mapped())
            {
                let action = match facts.format {
                    Format::Payload => Action::WriteFromManifest,
                    Format::Sparse => Action::WriteSparse,
                    _ => Action::WriteImage,
                };
                let segments = clip_segments(lp, part.bytes);
                let mapped: u64 = segments.iter().map(|s| s.len).sum();
                let psize = lp.size_bytes();
                let risk = if part.bytes > psize {
                    Risk::NoSpace { free: psize }
                } else if mapped < part.bytes {
                    Risk::Missing
                } else {
                    Risk::Ok
                };
                steps.push(PlanStep {
                    part: part.name.clone(),
                    target: slotted,
                    action,
                    bytes: part.bytes,
                    risk,
                    reversible: true,
                    disk: Some("super".to_string()),
                    segments,
                });
                continue;
            }

            let target = if dev.partition(&dev.slotted(&part.name, slot)).is_some() {
                dev.slotted(&part.name, slot)
            } else if dev.partition(&part.name).is_some() {
                part.name.clone()
            } else {
                dev.slotted(&part.name, slot)
            };
            let entry = dev.partition(&target);
            let known = entry.is_some();
            let in_super = entry.map(|p| p.logical).unwrap_or(false);
            let risk = if !known {
                Risk::Missing
            } else if in_super {
                if part.bytes > super_budget {
                    Risk::NoSpace { free: super_budget }
                } else {
                    super_budget -= part.bytes;
                    if super_budget < super_reserve {
                        Risk::Tight { free: super_budget }
                    } else {
                        Risk::Ok
                    }
                }
            } else {
                Risk::Ok
            };
            let action = match facts.format {
                Format::Payload => Action::WriteFromManifest,
                Format::Sparse => Action::WriteSparse,
                _ => Action::WriteImage,
            };
            steps.push(PlanStep {
                part: part.name.clone(),
                target,
                action,
                bytes: part.bytes,
                risk,
                reversible: known,
                disk: None,
                segments: Vec::new(),
            });
        }
    }

    if facts.is_delta {
        warnings.push("增量包：源分区必须与包里的校验值一致，否则会在写之前中止".to_string());
    }
    if !dev.avb {
        warnings.push("设备 AVB 已关闭：写完后校验仍不会恢复，OTA 前需要重新打开".to_string());
    }
    for step in &steps {
        match step.risk {
            Risk::NoSpace { free } => warnings.push(format!(
                "{} 需要 {}，但只剩 {}",
                step.target,
                crate::format_size(step.bytes),
                crate::format_size(free)
            )),
            Risk::Tight { free } => warnings.push(format!(
                "{} 写完后只剩 {}（低于 2% 预留）",
                step.target,
                crate::format_size(free)
            )),
            Risk::Missing => warnings.push(format!(
                "{} 在设备上不存在：机型和包可能不匹配",
                step.target
            )),
            Risk::Ok => {}
        }
    }

    let write_bytes: u64 = steps.iter().map(|s| s.bytes).sum();
    let backup_bytes: u64 = steps.iter().filter(|s| s.reversible).map(|s| s.bytes).sum();
    let eta_secs = (write_bytes / ASSUMED_BYTES_PER_SEC) as u32 + steps.len() as u32;

    Plan {
        package: facts.name.clone(),
        package_bytes: facts.size,
        slot,
        steps,
        backup_bytes,
        write_bytes,
        eta_secs,
        warnings,
        delta: facts.is_delta,
        dry_run: true,
    }
}

fn clip_segments(lp: &crate::lp::LogicalPartition, bytes: u64) -> Vec<WriteSegment> {
    let mut left = bytes;
    let mut out = Vec::new();
    for s in lp.segments() {
        if left == 0 {
            break;
        }
        let len = s.len.min(left);
        out.push(WriteSegment {
            src_offset: s.logical_offset,
            dst_offset: s.physical_offset,
            len,
        });
        left -= len;
    }
    out
}

/// Does this step mean to write inside `super`? A step can say so directly, or
/// by naming a partition this device keeps in `super` for either slot.
fn wants_super(dev: &DeviceSpec, step: &PlanStep) -> bool {
    if step.disk.as_deref() == Some("super") || dev.is_in_super(&step.target) {
        return true;
    }
    let bare = crate::device::strip_slot(&step.part);
    dev.partitions
        .iter()
        .any(|p| p.logical && crate::device::strip_slot(&p.name) == bare)
}

/// What a plan is allowed to do, once every rule has been checked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApplyKind {
    /// Physical partitions of the inactive slot, one image each.
    Physical,
    /// Logical partitions inside `super`, refilled in place: the extents
    /// already exist, so the partition table is never rewritten.
    SuperRefill,
}

/// May this plan be written? Every refusal names the rule it broke.
///
/// The rules are the ones the writer has always followed, now in one place:
/// only the inactive slot, only partitions that exist, only images that fit,
/// and for `super` only a refill of extents that are already mapped — on a
/// device that is not VABC and whose AVB verification is off, because an
/// in-place refill cannot update a hashtree and a VABC slot exists only as a
/// COW snapshot.
pub fn apply_gate(
    plan: &Plan,
    dev: &DeviceSpec,
    layout: Option<&crate::lp::SuperLayout>,
    slot: u8,
) -> Result<ApplyKind, String> {
    if plan.steps.is_empty() {
        return Err("计划里没有可写的分区".to_string());
    }
    if plan.delta {
        return Err("增量包要旧镜像才能重建，先用完整包".to_string());
    }
    // a VABC phone says so first: on such a device the inactive slot's logical
    // partitions exist only as COW snapshots, so the planner may not even have
    // found them, and "missing partition" would be the wrong answer
    let vabc = dev.virtual_ab || layout.map(|l| l.virtual_ab()).unwrap_or(false);
    if vabc && plan.steps.iter().any(|step| wants_super(dev, step)) {
        return Err(
            "这台设备是 VABC：逻辑分区只以 COW 快照存在，不能原地回填；这一版不写 super"
                .to_string(),
        );
    }
    if layout.is_none() && plan.steps.iter().any(|step| wants_super(dev, step)) {
        return Err("没有读到 super 的分区表，不能写逻辑分区".to_string());
    }
    if plan.blocking() {
        return Err("计划里有放不下或缺失的分区".to_string());
    }
    if dev.ab && slot == dev.active_slot {
        return Err("只写非活动槽，当前槽不动".to_string());
    }
    let suffix = dev.suffix(slot);

    let mut super_steps = 0usize;
    let mut physical_steps = 0usize;

    for step in &plan.steps {
        if !matches!(step.action, Action::WriteImage | Action::WriteFromManifest) {
            return Err(format!("{}：这一步不是写镜像，这一版不执行", step.target));
        }
        if step.disk.as_deref() == Some("super") {
            super_steps += 1;
            let layout =
                layout.ok_or_else(|| "没有读到 super 的分区表，不能写逻辑分区".to_string())?;
            if dev.virtual_ab || layout.virtual_ab() {
                return Err(format!(
                    "{}：这台设备是 VABC，逻辑分区只以 COW 快照存在，不能原地回填",
                    step.target
                ));
            }
            if dev.avb {
                return Err(format!(
                    "{}：AVB 校验开着，原地回填会让 hashtree 对不上；先关掉校验",
                    step.target
                ));
            }
            let lp = layout
                .partition(&step.target)
                .filter(|p| p.is_mapped())
                .ok_or_else(|| format!("{}：分区表里没有它的 extent", step.target))?;
            if lp.size_bytes() < step.bytes {
                return Err(format!(
                    "{}：分区只有 {} 字节，镜像要 {}",
                    step.target,
                    lp.size_bytes(),
                    step.bytes
                ));
            }
            let covered: u64 = step.segments.iter().map(|s| s.len).sum();
            if covered != step.bytes {
                return Err(format!("{}：extent 只覆盖 {covered} 字节", step.target));
            }
            if !suffix.is_empty() && !step.target.ends_with(&suffix) {
                return Err(format!("{}：不是非活动槽 {suffix} 的分区", step.target));
            }
        } else {
            physical_steps += 1;
            if dev.is_in_super(&step.target) {
                return Err(format!(
                    "{}：它在 super 里，这一步没有给出 extent",
                    step.target
                ));
            }
            if !suffix.is_empty() && !step.target.ends_with(&suffix) {
                return Err(format!("{}：不是非活动槽 {suffix} 的分区", step.target));
            }
            let part = dev
                .partition(&step.target)
                .ok_or_else(|| format!("{}：这台设备上没有这个分区", step.target))?;
            if part.size < step.bytes {
                return Err(format!(
                    "{}：分区只有 {} 字节，镜像要 {}",
                    step.target, part.size, step.bytes
                ));
            }
        }
    }

    if super_steps > 0 && physical_steps > 0 {
        return Err("一个计划里不能同时写物理分区和 super".to_string());
    }
    Ok(if super_steps > 0 {
        ApplyKind::SuperRefill
    } else {
        ApplyKind::Physical
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::package::InnerPart;

    fn facts(parts: &[(&str, u64)], format: Format) -> PackageFacts {
        PackageFacts {
            name: "xiaomi.eu_NEZHA_OS3.0.7.0.ZIP".into(),
            size: 6_442_450_944,
            sha256: "0".repeat(64),
            format,
            is_delta: false,
            partitions: parts.iter().map(|(n, b)| InnerPart::new(*n, *b)).collect(),
            expanded_bytes: parts.iter().map(|(_, b)| *b).sum(),
            notes: Vec::new(),
        }
    }

    #[test]
    fn plans_into_the_inactive_slot() {
        let dev = crate::device::demo_nezha();
        let pkg = facts(&[("boot", 100_663_296)], Format::BootImage);
        let plan = build(&pkg, &dev, 0);
        assert_eq!(plan.steps[0].target, "boot_a");
        assert!(plan.steps[0].reversible);
        assert!(!plan.blocking());
    }

    #[test]
    fn delta_payload_is_blocked() {
        let dev = crate::device::demo_nezha();
        let mut pkg = facts(&[("boot", 100_663_296)], Format::Payload);
        pkg.is_delta = true;
        let plan = build(&pkg, &dev, 0);
        assert!(plan.delta);
        // the steps are still described (so the review shows what it would do),
        // but the plan must not be run
        assert!(plan.blocking());
    }

    #[test]
    fn super_space_is_checked() {
        let dev = crate::device::demo_nezha();
        let pkg = facts(&[("system", 3_000_000_000)], Format::Payload);
        let plan = build(&pkg, &dev, 1);
        // demo device has 41 MiB free inside super
        assert!(matches!(plan.steps[0].risk, Risk::NoSpace { .. }));
        assert!(plan.blocking());
        assert!(plan.warnings.iter().any(|w| w.contains("system")));
    }

    #[test]
    fn tight_when_under_two_percent_headroom() {
        let mut dev = crate::device::demo_nezha();
        dev.super_free = 3_000_000_000 + 10_000_000;
        let pkg = facts(&[("system", 3_000_000_000)], Format::Payload);
        let plan = build(&pkg, &dev, 1);
        assert!(matches!(plan.steps[0].risk, Risk::Tight { .. }));
        assert!(!plan.blocking());
    }

    #[test]
    fn tight_warning_reports_the_remaining_budget() {
        let mut dev = crate::device::demo_nezha();
        dev.super_free = 1024 * 1024 * 1024;
        // a write that fits but leaves only 10 MiB: `free` is already the
        // post-write budget, so the warning must not subtract `bytes` again
        let pkg = facts(
            &[("system", dev.super_free - 10 * 1024 * 1024)],
            Format::Payload,
        );
        let plan = build(&pkg, &dev, 0);
        let free = match plan.steps[0].risk {
            Risk::Tight { free } => free,
            other => panic!("expected Tight, got {other:?}"),
        };
        assert_eq!(free, 10 * 1024 * 1024);
        let expected = format!("system 写完后只剩 {}", crate::format_size(free));
        assert!(
            plan.warnings.iter().any(|w| w.starts_with(&expected)),
            "{:?}",
            plan.warnings
        );
        assert!(
            !plan.warnings.iter().any(|w| w.contains("0 B")),
            "{:?}",
            plan.warnings
        );
    }

    #[test]
    fn missing_partitions_are_flagged() {
        let dev = crate::device::demo_nezha();
        let pkg = facts(&[("odm", 1024)], Format::Payload);
        let plan = build(&pkg, &dev, 1);
        assert_eq!(plan.steps[0].risk, Risk::Missing);
        assert!(plan.blocking());
    }

    #[test]
    fn logical_partitions_share_one_budget() {
        let mut dev = crate::device::demo_nezha();
        dev.super_free = 3_500_000_000;
        // each fits on its own, but 2 + 2 GiB does not fit in 3.5 GiB
        let pkg = facts(
            &[("system", 2_000_000_000), ("vendor", 2_000_000_000)],
            Format::Payload,
        );
        let plan = build(&pkg, &dev, 1);
        assert_eq!(plan.steps[0].risk, Risk::Ok);
        assert!(matches!(plan.steps[1].risk, Risk::NoSpace { .. }));
        assert!(plan.blocking());
    }

    #[test]
    fn a_slot_b_logical_partition_that_does_not_exist_is_missing() {
        let dev = DeviceSpec::parse(include_str!("../../../fixtures/mars.toml"))
            .expect("mars fixture parses");
        let pkg = facts(&[("system", 400_000_000)], Format::Payload);

        // mars keeps its logical partitions on slot a only (VABC), so a slot-b
        // plan must say "missing" — never fall back to system_a.
        let b = build(&pkg, &dev, 1);
        assert_eq!(b.steps[0].target, "system_b");
        assert_eq!(b.steps[0].risk, Risk::Missing);
        assert!(b.blocking());

        let a = build(&pkg, &dev, 0);
        assert_eq!(a.steps[0].target, "system_a");
        assert!(!a.steps[0].risk.is_blocking());
    }

    #[test]
    fn bare_logical_names_still_work_when_the_fixture_models_them_bare() {
        let mut dev = crate::device::demo_nezha();
        dev.super_free = 8 * 1024 * 1024 * 1024;
        let pkg = facts(&[("system", 400_000_000)], Format::Payload);
        let plan = build(&pkg, &dev, 1);
        assert_eq!(plan.steps[0].target, "system");
        assert_eq!(plan.steps[0].risk, Risk::Ok);
    }

    #[test]
    fn a_logical_partition_uses_its_super_segment() {
        let text = "\
Partition table:
------------------------
  Name: system_a
  Extents:
    0 .. 7 linear super 16
------------------------
";
        let layout = crate::lp::parse_lpdump(text);
        let plan = build_with_super(
            &facts(&[("system", 4096)], Format::Sparse),
            &crate::device::demo_nezha(),
            0,
            &layout,
        );
        let step = &plan.steps[0];
        assert_eq!(step.target, "system_a");
        assert_eq!(step.disk.as_deref(), Some("super"));
        assert_eq!(step.risk, Risk::Ok);
        assert_eq!(step.segments.len(), 1);
        assert_eq!(step.segments[0].dst_offset, 16 * 512);
        assert_eq!(step.segments[0].len, 4096);
    }

    #[test]
    fn rootfs_goes_to_data_without_touching_slots() {
        let dev = crate::device::demo_nezha();
        let pkg = facts(&[], Format::TarZst);
        let plan = build(&pkg, &dev, 1);
        assert_eq!(plan.steps[0].target, "/data/vela/rootfs");
        assert_eq!(plan.steps[0].action, Action::ExtractRootfs);
        assert!(!plan.steps[0].reversible);
    }

    const LAYOUT: &str = "\
Partition table:
------------------------
  Name: system_a
  Extents:
    0 .. 7 linear super 16
------------------------
";

    fn refill_device() -> crate::device::DeviceSpec {
        let mut dev = crate::device::demo_nezha();
        // verification off, plain A/B: the only shape an in-place refill fits
        dev.avb = false;
        dev.virtual_ab = false;
        dev.active_slot = 1;
        dev
    }

    #[test]
    fn a_physical_plan_for_the_inactive_slot_passes() {
        let dev = crate::device::demo_nezha();
        let plan = build(&facts(&[("boot", 4096)], Format::RawImage), &dev, 0);
        assert_eq!(apply_gate(&plan, &dev, None, 0), Ok(ApplyKind::Physical));
    }

    #[test]
    fn the_running_slot_is_refused() {
        let dev = crate::device::demo_nezha();
        let plan = build(&facts(&[("boot", 4096)], Format::RawImage), &dev, 1);
        let err = apply_gate(&plan, &dev, None, 1).expect_err("slot 1 is running");
        assert!(err.contains("非活动槽"), "{err}");
    }

    #[test]
    fn a_mapped_logical_partition_is_refilled_in_place() {
        let dev = refill_device();
        let layout = crate::lp::parse_lpdump(LAYOUT);
        let plan = build_with_super(
            &facts(&[("system", 4096)], Format::RawImage),
            &dev,
            0,
            &layout,
        );
        assert_eq!(
            apply_gate(&plan, &dev, Some(&layout), 0),
            Ok(ApplyKind::SuperRefill)
        );
    }

    #[test]
    fn a_vabc_device_refuses_super() {
        let mut dev = refill_device();
        dev.virtual_ab = true;
        let layout = crate::lp::parse_lpdump(LAYOUT);
        let plan = build_with_super(
            &facts(&[("system", 4096)], Format::RawImage),
            &dev,
            0,
            &layout,
        );
        let err = apply_gate(&plan, &dev, Some(&layout), 0).expect_err("VABC");
        assert!(err.contains("VABC"), "{err}");
    }

    #[test]
    fn an_avb_device_refuses_super() {
        let mut dev = refill_device();
        dev.avb = true;
        let layout = crate::lp::parse_lpdump(LAYOUT);
        let plan = build_with_super(
            &facts(&[("system", 4096)], Format::RawImage),
            &dev,
            0,
            &layout,
        );
        let err = apply_gate(&plan, &dev, Some(&layout), 0).expect_err("AVB");
        assert!(err.contains("AVB"), "{err}");
    }

    #[test]
    fn an_image_bigger_than_the_partition_is_refused() {
        let dev = refill_device();
        let layout = crate::lp::parse_lpdump(LAYOUT);
        let plan = build_with_super(
            &facts(&[("system", 8192)], Format::RawImage),
            &dev,
            0,
            &layout,
        );
        // the planner already blocks it, and the gate says so in words
        let err = apply_gate(&plan, &dev, Some(&layout), 0).expect_err("too big");
        assert!(!err.is_empty());
    }

    #[test]
    fn a_sparse_step_is_not_written_by_this_build() {
        let dev = refill_device();
        let layout = crate::lp::parse_lpdump(LAYOUT);
        let plan = build_with_super(
            &facts(&[("system", 4096)], Format::Sparse),
            &dev,
            0,
            &layout,
        );
        let err = apply_gate(&plan, &dev, Some(&layout), 0).expect_err("sparse");
        assert!(err.contains("不是写镜像"), "{err}");
    }

    #[test]
    fn a_plan_that_mixes_physical_and_super_is_refused() {
        let dev = refill_device();
        let layout = crate::lp::parse_lpdump(LAYOUT);
        let plan = build_with_super(
            &facts(&[("system", 4096), ("boot", 4096)], Format::RawImage),
            &dev,
            0,
            &layout,
        );
        let err = apply_gate(&plan, &dev, Some(&layout), 0).expect_err("mixed");
        assert!(err.contains("同时"), "{err}");
    }

    #[test]
    fn a_delta_is_refused_by_the_gate_too() {
        let dev = crate::device::demo_nezha();
        let mut pkg = facts(&[("boot", 4096)], Format::Payload);
        pkg.is_delta = true;
        let plan = build(&pkg, &dev, 0);
        let err = apply_gate(&plan, &dev, None, 0).expect_err("delta");
        assert!(err.contains("增量包"), "{err}");
    }
}
