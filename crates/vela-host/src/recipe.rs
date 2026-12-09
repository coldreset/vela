//! A recovery flow written as a file.
//!
//! The point is the same as the dry-run page: a recipe is readable before it is
//! runnable. `vela recipe flash-lineage.toml` turns it into the same [`Plan`]
//! the installer would produce, so the two cannot describe different things.
//!
//! ```toml
//! [recipe]
//! name = "lineage-22.1 on nezha"
//! summary = "把 LineageOS 装到 slot b，先备份 boot，再切槽"
//!
//! [[step]]
//! id = "guard"
//! action = "require"
//! codename = "nezha"
//!
//! [[step]]
//! id = "boot"
//! action = "write"
//! target = "boot_{slot}"
//! source = "boot_lineage.img"
//! bytes = "96MiB"
//! ```

use crate::device::{parse_size, strip_comment, DeviceSpec};
use crate::plan::{Action, Plan, PlanStep, Risk, ASSUMED_BYTES_PER_SEC};

/// One thing a recipe asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    /// Stop unless the device is this codename.
    Require { codename: String },
    /// Keep the original blocks of a partition so the step can be undone.
    Backup { target: String },
    /// Write a file into a partition.
    Write {
        target: String,
        source: String,
        bytes: u64,
    },
    /// Wipe a partition (no source, no bytes).
    Erase { target: String },
    /// Make `slot` the next boot target.
    SetSlot { slot: u8 },
    /// Reboot when everything succeeded. Always the last step.
    Reboot,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub id: String,
    pub op: Op,
    /// 1-based line in the file, so an error can point at it.
    pub line: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recipe {
    pub name: String,
    pub summary: String,
    /// Slot the recipe was written for; the CLI uses it when `--slot` is absent.
    pub slot: Option<u8>,
    pub steps: Vec<Step>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecipeError {
    pub line: usize,
    pub message: String,
}

impl RecipeError {
    fn at(line: usize, message: impl Into<String>) -> Self {
        Self {
            line,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for RecipeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

impl Recipe {
    /// Parse the small TOML subset this project uses: `[recipe]` for metadata,
    /// `[[step]]` per action, `key = value` with strings, numbers, sizes and
    /// booleans inline. Anything unrecognised is an error with a line number —
    /// a recipe that silently ignores a line is worse than one that refuses.
    pub fn parse(text: &str) -> Result<Recipe, RecipeError> {
        let mut name = String::new();
        let mut summary = String::new();
        let mut slot_wanted: Option<u8> = None;
        let mut steps: Vec<Step> = Vec::new();
        let mut section: Section = Section::None;
        let mut cur: Option<Step> = None;
        let mut seen_recipe = false;

        for (i, raw) in text.lines().enumerate() {
            let line = i + 1;
            let trimmed = strip_comment(raw).trim();
            if trimmed.is_empty() {
                continue;
            }

            if trimmed == "[recipe]" {
                section = Section::Recipe;
                seen_recipe = true;
                continue;
            }
            if trimmed == "[[step]]" {
                if let Some(step) = cur.take() {
                    steps.push(step);
                }
                cur = Some(Step {
                    id: String::new(),
                    op: Op::Reboot,
                    line,
                });
                section = Section::Step;
                continue;
            }
            if trimmed.starts_with('[') {
                return Err(RecipeError::at(
                    line,
                    format!("unknown section `{trimmed}`"),
                ));
            }

            let (key, value) = trimmed
                .split_once('=')
                .ok_or_else(|| RecipeError::at(line, "expected `key = value`"))?;
            let key = key.trim();
            let value = value.trim();

            match section {
                Section::Recipe => match key {
                    "name" => name = unquote(value, line)?,
                    "summary" | "description" => summary = unquote(value, line)?,
                    "slot" => {
                        slot_wanted = Some(
                            value
                                .trim()
                                .parse()
                                .map_err(|_| RecipeError::at(line, "`slot` must be 0 or 1"))?,
                        )
                    }
                    _ => return Err(RecipeError::at(line, format!("unknown recipe key `{key}`"))),
                },
                Section::Step => {
                    let step = cur
                        .as_mut()
                        .ok_or_else(|| RecipeError::at(line, "key outside a step"))?;
                    apply_step_key(step, key, value, line)?;
                }
                Section::None => {
                    return Err(RecipeError::at(
                        line,
                        "put keys under `[recipe]` or a `[[step]]`",
                    ))
                }
            }
        }

        if let Some(step) = cur.take() {
            steps.push(step);
        }
        if !seen_recipe {
            return Err(RecipeError::at(1, "missing `[recipe]` section"));
        }
        if steps.is_empty() {
            return Err(RecipeError::at(1, "a recipe needs at least one step"));
        }

        // ids must be unique and present, because the log and the UI refer to them
        let mut ids: Vec<&str> = Vec::new();
        for step in &steps {
            if step.id.is_empty() {
                return Err(RecipeError::at(step.line, "step has no `id`"));
            }
            if ids.contains(&step.id.as_str()) {
                return Err(RecipeError::at(
                    step.line,
                    format!("duplicate id `{}`", step.id),
                ));
            }
            ids.push(&step.id);
        }
        // reboot is the one step that must be last: nothing runs after it
        if let Some(pos) = steps.iter().position(|s| s.op == Op::Reboot) {
            if pos + 1 != steps.len() {
                return Err(RecipeError::at(
                    steps[pos].line,
                    "`reboot` must be the last step",
                ));
            }
        }

        Ok(Recipe {
            name,
            summary,
            slot: slot_wanted,
            steps,
        })
    }

    /// Turn the recipe into the same [`Plan`] an install would produce.
    ///
    /// `slot` is substituted into `{slot}` in targets, so one recipe works for
    /// both slots.
    pub fn plan(&self, dev: &DeviceSpec, slot: u8) -> Plan {
        let slot = if dev.ab { slot.min(1) } else { 0 };
        let super_total = dev.partition("super").map(|p| p.size).unwrap_or(0);
        let super_reserve = super_total / 50;
        let mut super_budget = dev.super_free;

        let mut steps: Vec<PlanStep> = Vec::new();
        let mut warnings: Vec<String> = Vec::new();
        let mut backed_up: Vec<String> = Vec::new();
        let mut blocked_by: Option<String> = None;

        for step in &self.steps {
            match &step.op {
                Op::Require { codename } => {
                    if &dev.codename != codename {
                        warnings.push(format!(
                            "步骤 {} 要求设备是 {}，当前是 {}",
                            step.id, codename, dev.codename
                        ));
                        blocked_by = Some(step.id.clone());
                        steps.push(PlanStep {
                            part: "device".to_string(),
                            target: format!("codename={codename}"),
                            action: Action::WriteImage,
                            bytes: 0,
                            risk: Risk::Missing,
                            reversible: false,
                            disk: None,
                            segments: Vec::new(),
                        });
                    }
                }
                Op::Backup { target } => {
                    let name = subst(target, dev, slot);
                    match dev.partition(&name) {
                        Some(p) => {
                            backed_up.push(name.clone());
                            // counted below; a successful backup is not a warning
                            let _ = p;
                        }
                        None => {
                            warnings.push(format!("想备份 {name}，但设备上没有这个分区"));
                            blocked_by = Some(step.id.clone());
                        }
                    }
                }
                Op::Write {
                    target,
                    source,
                    bytes,
                } => {
                    let name = subst(target, dev, slot);
                    let entry = dev.partition(&name);
                    let known = entry.is_some();
                    let in_super = dev.is_in_super(&name);
                    let risk = if !known {
                        Risk::Missing
                    } else if in_super {
                        if *bytes > super_budget {
                            Risk::NoSpace { free: super_budget }
                        } else {
                            super_budget -= *bytes;
                            if super_budget < super_reserve {
                                Risk::Tight { free: super_budget }
                            } else {
                                Risk::Ok
                            }
                        }
                    } else {
                        Risk::Ok
                    };
                    if risk.is_blocking() {
                        blocked_by = Some(step.id.clone());
                    }
                    steps.push(PlanStep {
                        part: crate::package::into_bare_name(&name),
                        target: name.clone(),
                        action: Action::WriteImage,
                        bytes: *bytes,
                        risk,
                        reversible: backed_up.contains(&name),
                        disk: None,
                        segments: Vec::new(),
                    });
                    let _ = source;
                }
                Op::Erase { target } => {
                    let name = subst(target, dev, slot);
                    let known = dev.partition(&name).is_some();
                    let risk = if known { Risk::Ok } else { Risk::Missing };
                    if !known {
                        blocked_by = Some(step.id.clone());
                    }
                    steps.push(PlanStep {
                        part: crate::package::into_bare_name(&name),
                        target: name,
                        action: Action::Erase,
                        bytes: 0,
                        risk,
                        reversible: false,
                        disk: None,
                        segments: Vec::new(),
                    });
                }
                Op::SetSlot { slot: want } => {
                    let bad = dev.ab && *want > 1;
                    if bad {
                        warnings.push(format!("步骤 {} 的槽位 {want} 不存在", step.id));
                        blocked_by = Some(step.id.clone());
                    }
                    steps.push(PlanStep {
                        part: format!("slot_{want}"),
                        target: format!("slot {}", if *want == 0 { 'a' } else { 'b' }),
                        action: Action::SetSlot,
                        bytes: 0,
                        risk: if bad { Risk::Missing } else { Risk::Ok },
                        reversible: true,
                        disk: None,
                        segments: Vec::new(),
                    });
                }
                Op::Reboot => {}
            }
        }

        if !dev.ab && slot > 0 {
            warnings.push("设备不是 A/B，`{slot}` 会写成 a".to_string());
        }
        if !dev.avb {
            warnings.push("设备 AVB 已关闭：写完后校验仍不会恢复".to_string());
        }
        if let Some(id) = blocked_by {
            warnings.push(format!("配方在这个设备上跑不通（卡在 {id}）"));
        }

        let write_bytes: u64 = steps.iter().map(|s| s.bytes).sum();
        let backup_bytes: u64 = self
            .steps
            .iter()
            .filter_map(|s| match &s.op {
                Op::Backup { target } => dev.partition(&subst(target, dev, slot)).map(|p| p.size),
                _ => None,
            })
            .sum();
        let eta_secs = (write_bytes / ASSUMED_BYTES_PER_SEC) as u32 + steps.len() as u32;

        Plan {
            package: self.name.clone(),
            package_bytes: write_bytes,
            slot,
            steps,
            backup_bytes,
            write_bytes,
            eta_secs,
            warnings,
            // a recipe names whole partitions, never a delta payload
            delta: false,
            dry_run: true,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    None,
    Recipe,
    Step,
}

fn apply_step_key(step: &mut Step, key: &str, value: &str, line: usize) -> Result<(), RecipeError> {
    match key {
        "id" => step.id = unquote(value, line)?,
        "action" => {
            step.op = match unquote(value, line)?.as_str() {
                "require" => Op::Require {
                    codename: String::new(),
                },
                "backup" => Op::Backup {
                    target: String::new(),
                },
                "write" => Op::Write {
                    target: String::new(),
                    source: String::new(),
                    bytes: 0,
                },
                "erase" => Op::Erase {
                    target: String::new(),
                },
                "set_slot" => Op::SetSlot { slot: 0 },
                "reboot" => Op::Reboot,
                other => return Err(RecipeError::at(line, format!("unknown action `{other}`"))),
            };
        }
        "codename" => {
            let v = unquote(value, line)?;
            set_require(step, v, line)?
        }
        "target" => {
            let v = unquote(value, line)?;
            set_target(step, v, line)?
        }
        "source" => {
            let v = unquote(value, line)?;
            match &mut step.op {
                Op::Write { source, .. } => *source = v,
                _ => return Err(RecipeError::at(line, "`source` only applies to `write`")),
            }
        }
        "bytes" | "size" => {
            let n = parse_size(&unquote(value, line)?, line)
                .map_err(|e| RecipeError::at(line, e.message))?;
            match &mut step.op {
                Op::Write { bytes, .. } => *bytes = n,
                _ => return Err(RecipeError::at(line, "`bytes` only applies to `write`")),
            }
        }
        "slot" => {
            let n: u8 = value
                .trim()
                .parse()
                .map_err(|_| RecipeError::at(line, "`slot` must be 0 or 1"))?;
            match &mut step.op {
                Op::SetSlot { slot } => *slot = n,
                _ => return Err(RecipeError::at(line, "`slot` only applies to `set_slot`")),
            }
        }
        other => return Err(RecipeError::at(line, format!("unknown step key `{other}`"))),
    }
    Ok(())
}

fn set_require(step: &mut Step, v: String, line: usize) -> Result<(), RecipeError> {
    match &mut step.op {
        Op::Require { codename } => {
            *codename = v;
            Ok(())
        }
        _ => Err(RecipeError::at(
            line,
            "`codename` only applies to `require`",
        )),
    }
}

fn set_target(step: &mut Step, v: String, line: usize) -> Result<(), RecipeError> {
    match &mut step.op {
        Op::Backup { target } | Op::Erase { target } | Op::Write { target, .. } => {
            *target = v;
            Ok(())
        }
        _ => Err(RecipeError::at(
            line,
            "`target` only applies to backup/write/erase",
        )),
    }
}

/// A recipe the phone may actually run.
///
/// The rules are the ones the single-image writer already follows, applied to
/// every step: only inactive-slot physical partitions, original blocks always
/// kept, and anything Vela cannot undo refused with a reason.
#[derive(Debug)]
pub struct Runnable {
    pub plan: Plan,
    /// Source file name for each plan step, in the same order.
    pub sources: Vec<String>,
    /// Reboot once every step succeeded.
    pub reboot: bool,
}

impl Recipe {
    /// Turn the recipe into the plan the phone executes, or say why it may not.
    pub fn runnable(&self, dev: &DeviceSpec, slot: u8) -> Result<Runnable, String> {
        let want = self.slot.unwrap_or(slot);
        if dev.ab && want != dev.other_slot(dev.active_slot) {
            return Err(format!(
                "配方要写槽 {want}，但只能写非活动槽 {}",
                dev.other_slot(dev.active_slot)
            ));
        }
        let slot = if dev.ab { want } else { 0 };
        let suffix = dev.suffix(slot);

        let mut steps: Vec<PlanStep> = Vec::new();
        let mut sources: Vec<String> = Vec::new();
        let mut reboot = false;

        for step in &self.steps {
            match &step.op {
                Op::Require { codename } => {
                    if &dev.codename != codename {
                        return Err(format!(
                            "步骤 {} 要求设备是 {codename}，当前是 {}",
                            step.id, dev.codename
                        ));
                    }
                }
                Op::Backup { target } => {
                    let name = subst(target, dev, slot);
                    if dev.partition(&name).is_none() {
                        return Err(format!(
                            "步骤 {} 想备份 {name}，但设备上没有这个分区",
                            step.id
                        ));
                    }
                }
                Op::Write {
                    target,
                    source,
                    bytes,
                } => {
                    let name = subst(target, dev, slot);
                    let Some(part) = dev.partition(&name) else {
                        return Err(format!("步骤 {} 的目标 {name} 不在这台设备上", step.id));
                    };
                    if dev.is_in_super(&name) {
                        return Err(format!(
                            "步骤 {} 要写 {name}，它在 super 里；Vela 不写 super",
                            step.id
                        ));
                    }
                    if !suffix.is_empty() && !name.ends_with(&suffix) {
                        return Err(format!(
                            "步骤 {} 要写 {name}，不是非活动槽 {suffix} 的分区",
                            step.id
                        ));
                    }
                    if source.is_empty() || source.contains('/') || source.contains('\\') {
                        return Err(format!(
                            "步骤 {} 的源文件 {source} 必须是配方目录里的文件名",
                            step.id
                        ));
                    }
                    if *bytes > part.size {
                        return Err(format!("步骤 {} 的镜像比 {name} 还大", step.id));
                    }
                    steps.push(PlanStep {
                        part: crate::package::into_bare_name(&name),
                        target: name,
                        action: Action::WriteImage,
                        bytes: *bytes,
                        risk: Risk::Ok,
                        reversible: true,
                        disk: None,
                        segments: Vec::new(),
                    });
                    sources.push(source.clone());
                }
                Op::Erase { target } => {
                    return Err(format!("步骤 {} 要擦除 {target}；Vela 不擦除分区", step.id));
                }
                Op::SetSlot { slot } => {
                    return Err(format!(
                        "步骤 {} 要把活动槽改成 {slot}；Vela 不改槽位",
                        step.id
                    ));
                }
                Op::Reboot => reboot = true,
            }
        }

        if steps.is_empty() {
            return Err("配方里没有可写的步骤".to_string());
        }

        let write_bytes: u64 = steps.iter().map(|s| s.bytes).sum();
        let backup_bytes: u64 = steps
            .iter()
            .filter_map(|s| dev.partition(&s.target).map(|p| p.size))
            .sum();
        let eta_secs = (write_bytes / ASSUMED_BYTES_PER_SEC) as u32 + steps.len() as u32;

        Ok(Runnable {
            plan: Plan {
                package: self.name.clone(),
                package_bytes: write_bytes,
                slot,
                steps,
                backup_bytes,
                write_bytes,
                eta_secs,
                warnings: Vec::new(),
                delta: false,
                dry_run: false,
            },
            sources,
            reboot,
        })
    }
}

/// `boot_{slot}` → `boot_b`.
fn subst(target: &str, dev: &DeviceSpec, slot: u8) -> String {
    if target.contains("{slot}") {
        target.replace("{slot}", dev.suffix(slot).trim_start_matches('_'))
    } else {
        target.to_string()
    }
}

fn unquote(value: &str, line: usize) -> Result<String, RecipeError> {
    let v = value.trim();
    if v.len() >= 2
        && ((v.starts_with('"') && v.ends_with('"')) || (v.starts_with('\'') && v.ends_with('\'')))
    {
        Ok(v[1..v.len() - 1].to_string())
    } else if v.is_empty() {
        Err(RecipeError::at(line, "missing value"))
    } else {
        // bare identifiers are accepted so `action = reboot` works too
        Ok(v.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::demo_nezha;

    const FIXTURE: &str = include_str!("../../../fixtures/flash-lineage.toml");

    #[test]
    fn parses_the_fixture() {
        let r = Recipe::parse(FIXTURE).expect("fixture parses");
        assert_eq!(r.name, "lineage-22.1 on nezha");
        assert_eq!(r.steps.len(), 6);
        assert_eq!(r.steps[0].id, "guard");
        assert!(matches!(r.steps[0].op, Op::Require { .. }));
        assert!(matches!(r.steps[5].op, Op::Reboot));
    }

    #[test]
    fn unknown_action_points_at_the_line() {
        let bad = "[recipe]\nname = \"x\"\n\n[[step]]\nid = \"a\"\naction = \"explode\"\n";
        let err = Recipe::parse(bad).expect_err("should fail");
        assert_eq!(err.line, 6);
        assert!(err.message.contains("explode"), "{}", err.message);
    }

    #[test]
    fn reboot_must_be_last() {
        let bad = "[recipe]\nname = \"x\"\n\n[[step]]\nid = \"a\"\naction = \"reboot\"\n\n[[step]]\nid = \"b\"\naction = \"reboot\"\n";
        let err = Recipe::parse(bad).expect_err("should fail");
        assert!(err.message.contains("last"));
    }

    #[test]
    fn duplicate_ids_are_rejected() {
        let bad = "[recipe]\nname = \"x\"\n\n[[step]]\nid = \"a\"\naction = \"reboot\"\n\n[[step]]\nid = \"a\"\naction = \"reboot\"\n";
        let err = Recipe::parse(bad).expect_err("should fail");
        assert!(err.message.contains("duplicate"));
    }

    #[test]
    fn slot_substitution_and_backup() {
        let r = Recipe::parse(FIXTURE).unwrap();
        let dev = demo_nezha();
        let plan = r.plan(&dev, 1);
        // boot_{slot} becomes boot_b
        assert!(plan.steps.iter().any(|s| s.target == "boot_b"));
        // backing up boot_b costs its partition size
        assert_eq!(plan.backup_bytes, 100_663_296);
        assert!(plan.dry_run);
    }

    #[test]
    fn shared_super_budget_blocks_the_sick_device() {
        let r = Recipe::parse(FIXTURE).unwrap();
        let mut dev = demo_nezha();
        dev.super_free = 41 * 1024 * 1024;
        let plan = r.plan(&dev, 1);
        assert!(plan.blocking(), "41 MiB cannot take a 2.8 GiB write");

        dev.super_free = 4 * 1024 * 1024 * 1024;
        let plan = r.plan(&dev, 1);
        assert!(!plan.blocking(), "4 GiB should fit");
    }

    #[test]
    fn wrong_codename_blocks() {
        let r = Recipe::parse(FIXTURE).unwrap();
        let mut dev = demo_nezha();
        dev.codename = "thyme".into();
        let plan = r.plan(&dev, 1);
        assert!(plan.blocking());
        assert!(plan.warnings.iter().any(|w| w.contains("thyme")));
    }

    fn one_write(target: &str, source: &str, bytes: &str) -> String {
        format!(
            "[recipe]\nname = \"x\"\nslot = 0\n\n[[step]]\nid = \"w\"\naction = \"write\"\ntarget = \"{target}\"\nsource = \"{source}\"\nbytes = \"{bytes}\"\n"
        )
    }

    #[test]
    fn a_write_to_the_inactive_slot_is_runnable_and_always_backed_up() {
        let r = Recipe::parse(&one_write("boot_{slot}", "boot.img", "96MiB")).unwrap();
        let dev = demo_nezha();
        let run = r.runnable(&dev, 0).expect("inactive slot is allowed");
        assert_eq!(run.plan.steps.len(), 1);
        assert_eq!(run.plan.steps[0].target, "boot_a");
        assert_eq!(run.plan.steps[0].part, "boot");
        assert!(run.plan.steps[0].reversible);
        assert_eq!(run.sources, vec!["boot.img".to_string()]);
        assert!(!run.reboot);
    }

    #[test]
    fn a_recipe_that_targets_the_running_slot_is_refused() {
        let r = Recipe::parse(FIXTURE).unwrap();
        let dev = demo_nezha();
        let err = r.runnable(&dev, 1).expect_err("slot 1 is the running one");
        assert!(err.contains("非活动槽"), "{err}");
    }

    #[test]
    fn super_erase_and_slot_switches_are_refused() {
        let dev = demo_nezha();
        let super_write = Recipe::parse(&one_write("super", "payload.bin", "1MiB")).unwrap();
        assert!(super_write.runnable(&dev, 0).unwrap_err().contains("super"));

        let erase = Recipe::parse(
            "[recipe]\nname = \"x\"\nslot = 0\n\n[[step]]\nid = \"e\"\naction = \"erase\"\ntarget = \"boot_{slot}\"\n",
        )
        .unwrap();
        assert!(erase.runnable(&dev, 0).unwrap_err().contains("擦除"));

        let switch = Recipe::parse(
            "[recipe]\nname = \"x\"\nslot = 0\n\n[[step]]\nid = \"w\"\naction = \"write\"\ntarget = \"boot_{slot}\"\nsource = \"b.img\"\nbytes = \"1MiB\"\n\n[[step]]\nid = \"s\"\naction = \"set_slot\"\nslot = 0\n",
        )
        .unwrap();
        assert!(switch.runnable(&dev, 0).unwrap_err().contains("槽位"));
    }

    #[test]
    fn a_source_outside_the_recipe_folder_or_bigger_than_the_partition_is_refused() {
        let dev = demo_nezha();
        let path = Recipe::parse(&one_write("boot_{slot}", "../boot.img", "1MiB")).unwrap();
        assert!(path.runnable(&dev, 0).unwrap_err().contains("文件名"));

        let big = Recipe::parse(&one_write("boot_{slot}", "boot.img", "200MiB")).unwrap();
        assert!(big.runnable(&dev, 0).unwrap_err().contains("还大"));
    }

    #[test]
    fn a_recipe_for_another_device_is_refused_before_anything_is_written() {
        let text = "[recipe]\nname = \"x\"\nslot = 0\n\n[[step]]\nid = \"g\"\naction = \"require\"\ncodename = \"thyme\"\n\n[[step]]\nid = \"w\"\naction = \"write\"\ntarget = \"boot_{slot}\"\nsource = \"b.img\"\nbytes = \"1MiB\"\n".to_string();
        let r = Recipe::parse(&text).unwrap();
        assert!(r.runnable(&demo_nezha(), 0).unwrap_err().contains("thyme"));
    }

    #[test]
    fn a_recipe_with_no_write_step_is_not_runnable() {
        let r = Recipe::parse(
            "[recipe]\nname = \"x\"\n\n[[step]]\nid = \"g\"\naction = \"require\"\ncodename = \"nezha\"\n",
        )
        .unwrap();
        assert!(r
            .runnable(&demo_nezha(), 0)
            .unwrap_err()
            .contains("没有可写"));
    }
}
