//! The bridge between what the screens show and what the host rules actually
//! compute.
//!
//! The static device is `fixtures/mars.toml`, measured from the real phone and
//! used by the host preview. The phone binary passes in its own
//! probed `DeviceSpec`; `App::with_device` is the only entry point that cares.

use std::borrow::Cow;

use vela_core::{
    familiar_model, human_size, mmss, DsuState, Lang, Level, Package, PlanRisk, PlanStep,
    RecipeFile, SigState, State, System, SystemKind, TriageCheck, Txt,
};
use vela_host::device::DeviceSpec;
use vela_host::package::{Format, PackageFacts};
use vela_host::plan::{Action, Plan};
use vela_host::recipe::Recipe;
use vela_host::triage;

/// Recovery flows that ship with the demo, compiled in like the fixture.
const RECIPE_SOURCES: &[(&str, &str)] = &[(
    "fixtures/flash-lineage.toml",
    include_str!("../../../fixtures/flash-lineage.toml"),
)];

/// The measured device, straight out of the fixture the tests use.
pub fn device() -> DeviceSpec {
    DeviceSpec::parse(include_str!("../../../fixtures/mars.toml"))
        .expect("bundled mars fixture parses")
}

/// Live values read from the running phone. Everything is optional so a host
/// preview can keep the measured fixture values.
#[derive(Clone, Debug, Default)]
pub struct Runtime {
    pub codename: Option<String>,
    pub slot: Option<u8>,
    pub battery: Option<u8>,
    pub temp_c: Option<f32>,
    pub charging: Option<bool>,
    pub storage_total: Option<u64>,
    pub storage_free: Option<u64>,
    pub ram_used: Option<u64>,
    pub ram_total: Option<u64>,
    pub uptime: Option<String>,
    pub time: Option<String>,
    pub timezone: Option<String>,
    pub adb_running: Option<bool>,
    pub usb_config: Option<String>,
    pub kernel_log: Option<Vec<String>>,
    /// `/data` is mounted and decrypted in this recovery.
    pub data_mounted: Option<bool>,
    pub dsu: Option<vela_host::probe::GsiStatus>,
    pub wifi: Option<vela_host::probe::WifiFacts>,
    /// Shell binary the terminal can run commands with.
    pub shell: Option<String>,
}

/// Write the fixture's identity and partition sizes into the view state.
pub fn apply_device(st: &mut State, dev: &DeviceSpec) {
    st.device = Cow::Owned(familiar_model(&dev.model).into_owned());
    st.codename = Cow::Owned(dev.codename.clone());
    st.soc = Cow::Owned(dev.soc.clone());
    st.firmware = Cow::Owned(dev.firmware.clone());
    st.avb = dev.avb;
    st.fbe = dev.fbe;
    st.super_free = dev.super_free;
    st.data_free = dev.data_free;
    if let Some(userdata) = dev.partition("userdata") {
        st.storage_total = userdata.size;
        st.storage_used = userdata.size.saturating_sub(dev.data_free);
    }
}

/// Startup: identity + layout from the device, then the derived pages.
pub fn init(st: &mut State, dev: &DeviceSpec) {
    apply_device(st, dev);
    st.slot = dev.active_slot;
    sync_systems(st, dev);
    // no network or write journal has been read yet; keep both pages honest
    st.fetches.clear();
    st.changes.clear();
    st.checkpoints.clear();
    refresh(st, dev);
}

/// Only what this device actually has: the stock slot and the DSU guest. The
/// old file-backed LineageOS/postmarketOS cards were mock and are gone.
pub fn sync_systems(st: &mut State, dev: &DeviceSpec) {
    let slot = dev.active_slot;
    let letter = if slot == 1 { "b" } else { "a" };
    let dsu_running = st.dsu == DsuState::Running;

    let (dsu_label_zh, dsu_label_en, dsu_note_zh, dsu_note_en, dsu_level) = match st.dsu {
        DsuState::Unknown => (
            "未检测",
            "unknown",
            "运行在手机上才能读取",
            "read on the phone",
            Level::Info,
        ),
        DsuState::Absent => (
            "未安装",
            "not installed",
            "先安装一个 GSI",
            "install a GSI first",
            Level::Info,
        ),
        DsuState::Installed => (
            "已安装",
            "installed",
            "可在 DSU 页停用 · 手动重启",
            "disable on the DSU page · reboot manually",
            Level::Info,
        ),
        DsuState::Running => (
            "运行中",
            "running",
            "独立 userdata · 当前系统",
            "separate userdata · current system",
            Level::Ok,
        ),
        DsuState::Disabled => (
            "已停用",
            "disabled",
            "可在 DSU 页启用 · 手动重启",
            "enable on the DSU page · reboot manually",
            Level::Warn,
        ),
    };

    let official = System {
        name: Txt::new("官方系统", "Stock system"),
        sub: Txt::owned(
            format!("{} · slot {letter}", dev.firmware),
            format!("{} · slot {letter}", dev.firmware),
        ),
        size: "—".to_string(),
        badge: if slot == 1 { "B" } else { "A" },
        note: Txt::new("只读 · 未改动", "read only · untouched"),
        level: Level::Ok,
        active: !dsu_running,
        kind: SystemKind::Slot,
        slot,
        file_backed: false,
    };
    let guest = System {
        name: Txt::new("DSU 访客", "DSU guest"),
        sub: Txt::owned(
            format!("gsi_tool · {dsu_label_zh}"),
            format!("gsi_tool · {dsu_label_en}"),
        ),
        size: "—".to_string(),
        badge: "D",
        note: Txt::owned(dsu_note_zh, dsu_note_en),
        level: dsu_level,
        active: dsu_running,
        kind: SystemKind::Dsu,
        slot,
        file_backed: false,
    };

    st.systems = vec![official, guest];
    st.boot_target = if dsu_running { 1 } else { 0 };
}

/// Overlay values that only exist on the running phone.
pub fn apply_runtime(st: &mut State, rt: &Runtime, dev: &DeviceSpec) {
    if let Some(shell) = rt.shell.as_deref() {
        st.term_shell = Cow::Owned(shell.to_string());
    }
    if let Some(codename) = rt.codename.as_deref() {
        st.codename = Cow::Owned(codename.to_string());
    }
    if let Some(slot) = rt.slot {
        st.slot = slot;
    }
    if let Some(battery) = rt.battery {
        st.battery = battery;
    }
    if let Some(charging) = rt.charging {
        st.charging = charging;
    }
    if let Some(temp) = rt.temp_c {
        st.temp_c = temp;
        st.temp_hist.rotate_left(1);
        let last = st.temp_hist.len() - 1;
        st.temp_hist[last] = temp;
    }
    if let Some(total) = rt.storage_total {
        st.storage_total = total;
    }
    if let Some(free) = rt.storage_free {
        st.storage_used = st.storage_total.saturating_sub(free);
        st.data_free = free;
    }
    if let Some(used) = rt.ram_used {
        st.ram_used = used;
    }
    if let Some(total) = rt.ram_total {
        st.ram_total = total;
    }
    if let Some(uptime) = rt.uptime.as_deref() {
        st.uptime = Cow::Owned(uptime.to_string());
    }
    if let Some(time) = rt.time.as_deref() {
        st.time = Cow::Owned(time.to_string());
    }
    if let Some(tz) = rt.timezone.as_deref() {
        st.timezone = Cow::Owned(tz.to_string());
    }
    if let Some(adb) = rt.adb_running {
        st.adb_running = adb;
    }
    if let Some(config) = rt.usb_config.as_deref() {
        st.usb_config = Cow::Owned(config.to_string());
    }
    if let Some(log) = &rt.kernel_log {
        st.kernel_log = log.clone();
    }
    if let Some(mounted) = rt.data_mounted {
        st.data_mounted = mounted;
    }
    if let Some(dsu) = rt.dsu {
        let before = st.dsu;
        st.dsu = match dsu {
            vela_host::probe::GsiStatus::Absent => DsuState::Absent,
            vela_host::probe::GsiStatus::Installed => DsuState::Installed,
            vela_host::probe::GsiStatus::Running => DsuState::Running,
            vela_host::probe::GsiStatus::Disabled => DsuState::Disabled,
            vela_host::probe::GsiStatus::Unknown => DsuState::Unknown,
        };
        if st.dsu != before {
            sync_systems(st, dev);
        }
    }
    if let Some(wifi) = &rt.wifi {
        st.wifi.known = true;
        st.wifi.enabled = wifi.enabled;
        st.wifi.connected = wifi.connected;
        let ssid = wifi.ssid.clone().unwrap_or_else(|| {
            if wifi.enabled {
                "未连接".to_string()
            } else {
                "已关闭".to_string()
            }
        });
        st.wifi.ssid = Txt::owned(ssid.clone(), ssid.clone());
        st.wifi.ip = Cow::Owned(wifi.ip.clone().unwrap_or_else(|| "—".to_string()));
        st.wifi.signal = vela_host::probe::signal_bars(wifi.rssi);
        // settings row 1 is the wireless row
        if let Some(row) = st.settings.get_mut(1) {
            row.value = Txt::owned(ssid.clone(), ssid);
        }
    }
}

/// Recompute everything the screens derive from the device and the selected
/// package. Call after any change that can move the answer.
pub fn refresh(st: &mut State, dev: &DeviceSpec) {
    let slots = slot_label(dev);
    let super_total = dev.partition("super").map(|p| p.size).unwrap_or(0);

    st.triage = findings(dev, slots);
    if !st.recipes_from_disk {
        st.recipes = recipe_files();
    }

    // recipes are a source of their own: a plan in a file, not a package
    if !st.sources.iter().any(|s| s.id == "recipe") {
        st.sources.push(vela_core::Source {
            id: "recipe",
            label: Txt::new("配方", "Recipe"),
            hint: Txt::new(
                "读 /data/vela/recipes · 只有签名校验通过的才能执行",
                "reads /data/vela/recipes · only a verified recipe can run",
            ),
            packages: Vec::new(),
        });
    }

    // a recipe is a plan in a file: it does not need a package, and its own
    // steps are the plan
    if st.source().map(|s| s.id) == Some("recipe") {
        st.plan_preview_only = false;
        st.plan_apply_allowed = false;
        st.plan_super_locked = false;
        st.plan_apply_target = None;
        match recipe_plan(st, dev) {
            Some(plan) => {
                st.plan = plan.steps.iter().map(step_row).collect();
                st.plan_backup = plan.backup_bytes;
                st.plan_eta_secs = plan.eta_secs;
                st.plan_risk =
                    blocked_risk(&plan).unwrap_or_else(|| risk(dev, super_total, super_demand(st)));
                st.plan_from_recipe = st.recipes.get(st.recipe).map(|r| r.sig);
            }
            None => {
                st.plan.clear();
                st.plan_backup = 0;
                st.plan_eta_secs = 0;
                st.plan_from_recipe = None;
            }
        }
        return;
    }

    // a real scanned package already has its plan; do not replace it with the
    // mock-derived super budget below
    if st.plan_preview_only {
        return;
    }

    if st.packages().is_empty() {
        st.plan.clear();
        st.plan_backup = 0;
        st.plan_eta_secs = 0;
        st.plan_from_recipe = None;
        return;
    }

    // the boot page should show the size the user just picked, not a
    // hardcoded string from the mock
    let gb = st.rootfs_gb;
    for sys in st.systems.iter_mut() {
        if sys.file_backed && sys.active {
            sys.size = format!("{gb} GB");
        }
    }

    st.plan_from_recipe = None;

    // a second system is a file in /data, so its size is a number the user
    // picks; the plan has to price exactly that number, not the mock row
    if st.source().map(|s| s.id) == Some("rootfs") {
        let bytes = st.rootfs_bytes();
        let free = st.data_free;
        // leave room for the journal and the package you would install next
        const RESERVE: u64 = 2 * 1024 * 1024 * 1024;
        let (risk, note) = if bytes + RESERVE > free {
            (
                PlanRisk::NoDataSpace {
                    free,
                    size: bytes + RESERVE,
                },
                "放不下 · 还要留 2 GB",
            )
        } else if free - bytes < free / 20 {
            (
                PlanRisk::Tight {
                    free: free - bytes,
                    total: free,
                    size: bytes,
                },
                "会占满 /data",
            )
        } else {
            (PlanRisk::Ok { free: free - bytes }, "新建文件 · 不需要备份")
        };
        st.plan = vec![PlanStep {
            part: "rootfs.img".to_string(),
            action: Txt::new("创建镜像", "create image"),
            bytes,
            level: match risk {
                PlanRisk::NoDataSpace { .. } => Level::Err,
                PlanRisk::Tight { .. } => Level::Warn,
                _ => Level::Ok,
            },
            note: Txt::new(
                note,
                match risk {
                    PlanRisk::NoDataSpace { .. } => "no room left in /data",
                    PlanRisk::Tight { .. } => "fills most of /data",
                    _ => "a new file · nothing to back up",
                },
            ),
        }];
        st.plan_risk = risk;
        st.plan_backup = 0;
        st.plan_eta_secs = eta_secs(bytes);
        return;
    }

    // a delta payload patches an image that must already be on the device;
    // this build only writes whole partitions, so say so instead of guessing
    let selected_delta = st
        .packages()
        .get(st.selected_pkg)
        .map(|p| p.is_delta())
        .unwrap_or(false);
    st.plan_risk = if selected_delta {
        PlanRisk::Delta
    } else {
        risk(dev, super_total, super_demand(st))
    };
    // only partitions we overwrite in place need their original blocks kept;
    // extracting a rootfs into /data is a fresh file, so it is not backed up
    st.plan_backup = st
        .plan
        .iter()
        .filter(|p| !p.part.contains("userdata"))
        .map(|p| p.bytes)
        .sum();
    st.plan_eta_secs = eta_secs(st.plan.iter().map(|p| p.bytes).sum());
}

/// Build the read-only plan for a real package on disk. The UI may render it
/// and export it, but `plan_preview_only` keeps the executor away.
pub fn plan_from_package(
    st: &mut State,
    dev: &DeviceSpec,
    facts: &PackageFacts,
    layout: Option<&vela_host::lp::SuperLayout>,
) {
    // package writes go to the inactive slot; never the one we are running from
    let target_slot = if dev.ab {
        dev.other_slot(dev.active_slot)
    } else {
        st.slot
    };
    let plan = match layout {
        Some(layout) => vela_host::plan::build_with_super(facts, dev, target_slot, layout),
        None => vela_host::plan::build(facts, dev, target_slot),
    };
    st.plan = plan.steps.iter().map(step_row).collect();
    st.plan_backup = plan.backup_bytes;
    st.plan_eta_secs = plan.eta_secs;
    st.plan_from_recipe = None;
    st.plan_preview_only = true;
    st.plan_risk = risk_from_plan(dev, &plan);
    st.plan_apply_confirm = false;
    let touches_super = plan
        .steps
        .iter()
        .any(|step| step.disk.as_deref() == Some("super") || dev.is_in_super(&step.target));
    let logical_package = facts.partitions.iter().any(|part| {
        [0u8, 1u8].iter().any(|slot| {
            let name = dev.slotted(&part.name, *slot);
            dev.is_in_super(&name)
                || dev
                    .partition(&name)
                    .map(|partition| partition.logical)
                    .unwrap_or(false)
        })
    });
    st.plan_super_locked = touches_super || logical_package;
    // one gate decides, and it says why in words when it says no
    match vela_host::plan::apply_gate(&plan, dev, layout, target_slot) {
        Ok(_) => {
            st.plan_apply_allowed = true;
            st.plan_apply_refusal = Cow::Borrowed("");
            st.plan_apply_target = Some(Cow::Owned(match plan.steps.len() {
                1 => plan.steps[0].target.clone(),
                n => format!("{n} 个分区"),
            }));
        }
        Err(why) => {
            st.plan_apply_allowed = false;
            st.plan_apply_refusal = Cow::Owned(why);
            st.plan_apply_target = None;
        }
    }
}

fn risk_from_plan(dev: &DeviceSpec, plan: &Plan) -> PlanRisk {
    if plan.delta {
        return PlanRisk::Delta;
    }
    if plan
        .steps
        .iter()
        .any(|s| s.risk == vela_host::plan::Risk::Missing)
    {
        return PlanRisk::Missing;
    }
    if let Some(step) = plan
        .steps
        .iter()
        .find(|s| matches!(s.risk, vela_host::plan::Risk::NoSpace { .. }))
    {
        if let vela_host::plan::Risk::NoSpace { free } = step.risk {
            return PlanRisk::NoSpace {
                free,
                size: step.bytes,
            };
        }
    }
    if let Some(step) = plan
        .steps
        .iter()
        .find(|s| matches!(s.risk, vela_host::plan::Risk::Tight { .. }))
    {
        if let vela_host::plan::Risk::Tight { free } = step.risk {
            return PlanRisk::Tight {
                free,
                total: dev.partition("super").map(|p| p.size).unwrap_or(0),
                size: step.bytes,
            };
        }
    }
    let super_used: u64 = plan
        .steps
        .iter()
        .filter(|s| dev.is_in_super(&s.target))
        .map(|s| s.bytes)
        .sum();
    PlanRisk::Ok {
        // zero means this plan only touches physical partitions; the risk card
        // says so instead of pretending super space is what makes it fit
        free: if super_used == 0 {
            0
        } else {
            dev.super_free.saturating_sub(super_used)
        },
    }
}

/// The demo recipes compiled into the preview; the phone scans its own folder.
fn recipe_files() -> Vec<RecipeFile> {
    RECIPE_SOURCES
        .iter()
        .filter_map(|(path, text)| {
            let r = Recipe::parse(text).ok()?;
            Some(RecipeFile {
                name: Txt::owned(r.name.clone(), r.name.clone()),
                file: Cow::Borrowed(path),
                steps: r.steps.len(),
                sig: SigState::Unsigned,
                summary: Txt::owned(r.summary.clone(), r.summary.clone()),
                text: (*text).to_string(),
            })
        })
        .collect()
}

/// The chosen recipe turned into the same plan the installer builds, or `None`
/// when the file does not parse.
fn recipe_plan(st: &State, dev: &DeviceSpec) -> Option<Plan> {
    let file = st.recipes.get(st.recipe)?;
    let recipe = Recipe::parse(&file.text).ok()?;
    // a recipe without its own slot previews the slot that is not running
    let target = recipe
        .slot
        .unwrap_or_else(|| dev.other_slot(dev.active_slot));
    Some(recipe.plan(dev, target))
}

/// If the recipe plan is blocked, say why in the type the plan page renders.
fn blocked_risk(plan: &Plan) -> Option<PlanRisk> {
    for step in &plan.steps {
        match step.risk {
            vela_host::plan::Risk::NoSpace { free } => {
                return Some(PlanRisk::NoSpace {
                    free,
                    size: step.bytes,
                })
            }
            vela_host::plan::Risk::Missing => return Some(PlanRisk::Missing),
            _ => {}
        }
    }
    None
}

/// One plan row the page can draw; `note` is bilingual here rather than in the
/// screen, because only the host knows whether a step is backed up.
fn step_row(step: &vela_host::plan::PlanStep) -> PlanStep {
    let action = match step.action {
        Action::WriteImage => Txt::new("镜像写入", "write image"),
        Action::WriteSparse => Txt::new("展开 sparse", "expand sparse"),
        Action::ExtractRootfs => Txt::new("解压到 /data", "extract to /data"),
        Action::WriteFromManifest => Txt::new("按 manifest 写入", "write from manifest"),
        Action::Erase => Txt::new("擦除分区", "erase partition"),
        Action::SetSlot => Txt::new("切换启动槽", "switch boot slot"),
    };
    let (level, note) = match step.action {
        // a slot switch moves one field in misc, so the write-plan notes for
        // backups and space do not apply to it
        Action::SetSlot => (
            Level::Ok,
            Txt::new("只改 misc · 不动分区", "touches misc only, no partition"),
        ),
        Action::Erase => (
            Level::Warn,
            Txt::new("擦除后不可回滚", "an erase cannot be undone"),
        ),
        _ => match step.risk {
            vela_host::plan::Risk::Ok if step.reversible => (
                Level::Ok,
                Txt::new("可回滚 · 已备份原块", "reversible · block backed up"),
            ),
            vela_host::plan::Risk::Ok => (
                Level::Info,
                Txt::new("可写 · 未备份", "writable · not backed up"),
            ),
            vela_host::plan::Risk::Tight { free } => (
                Level::Warn,
                Txt::owned(
                    format!("空间紧 · 剩 {}", human_size(free)),
                    format!("tight · {} left", human_size(free)),
                ),
            ),
            vela_host::plan::Risk::NoSpace { free } => (
                Level::Err,
                Txt::owned(
                    format!("空间不足 · 只有 {}", human_size(free)),
                    format!("no space · only {} left", human_size(free)),
                ),
            ),
            vela_host::plan::Risk::Missing => (
                Level::Err,
                Txt::new("设备上没有这个分区", "no such partition on this device"),
            ),
        },
    };
    PlanStep {
        part: step.target.clone(),
        action,
        bytes: step.bytes,
        level,
        note,
    }
}

/// Bytes the plan wants to put inside `super` (logical partitions all share it).
fn super_demand(st: &State) -> u64 {
    st.plan
        .iter()
        .filter(|p| p.part.starts_with("super"))
        .map(|p| p.bytes)
        .sum()
}

/// `_b` style suffix for the current active slot.
fn slot_label(dev: &DeviceSpec) -> &'static str {
    if dev.active_slot == 1 {
        "b"
    } else {
        "a"
    }
}

/// Turn host findings into bilingual copy. The rules decide *which* findings
/// fire and with what severity; the numbers come from the same device spec, so
/// the two languages always say the same thing.
///
/// The page has room for three cards, so problems come first and everything
/// that passed collapses into one "the rest is fine" line.
fn findings(dev: &DeviceSpec, slot: &str) -> Vec<TriageCheck> {
    let t = triage::run(dev, None);
    let super_total = dev.partition("super").map(|p| p.size).unwrap_or(0);

    let mut problems: Vec<TriageCheck> = Vec::new();
    let mut passed: Vec<&'static str> = Vec::new();

    for f in t.findings.iter() {
        match f.code {
            // The rule decides the verdict; this function only turns it into
            // bilingual copy. Anything the rule called Ok is a check that
            // passed, so it must not show up as a problem here — otherwise a
            // healthy device would be told its super is nearly full.
            "super_space" if matches!(f.level, triage::Level::Warn | triage::Level::Err) => {
                problems.push(TriageCheck {
                    level: Level::Warn,
                    title: Txt::new("动态分区空间不足", "dynamic partition is nearly full"),
                    detail: Txt::owned(
                        format!(
                            "super 只剩 {}，下次整包更新会失败。",
                            human_size(dev.super_free)
                        ),
                        format!(
                            "super has {} left, the next full OTA will fail.",
                            human_size(dev.super_free)
                        ),
                    ),
                    evidence: Txt::same(format!(
                        "super · 空闲 {} / {}",
                        human_size(dev.super_free),
                        human_size(super_total)
                    )),
                })
            }
            "super_space" => passed.push("super_space"),
            "avb" if matches!(f.level, triage::Level::Warn | triage::Level::Err) => {
                problems.push(TriageCheck {
                    level: Level::Warn,
                    title: Txt::new("AVB 校验已关闭", "vbmeta verification is off"),
                    detail: Txt::new(
                        "为写入第三方补丁关闭了 AVB，OTA 前必须恢复。",
                        "AVB was turned off to flash a third-party patch; restore it before an OTA.",
                    ),
                    evidence: Txt::same(format!(
                        "vbmeta_{slot} · flags {} · disable-verity",
                        dev.vbmeta_flags
                            .map(|flags| format!("0x{flags:x}"))
                            .unwrap_or_else(|| "?".to_string())
                    )),
                })
            }
            "avb" => passed.push("avb"),
            "bootcount" if f.level != triage::Level::Ok => problems.push(TriageCheck {
                level: Level::Warn,
                title: Txt::new("开机计数接近回退", "boot count is close to rollback"),
                detail: Txt::owned(
                    format!(
                        "当前 slot {slot}，开机计数 {}/{}，再失败会回退到另一个槽位。",
                        dev.boot_count, dev.max_boot_count
                    ),
                    format!(
                        "On slot {slot}, boot count {}/{}, one more failure rolls back.",
                        dev.boot_count, dev.max_boot_count
                    ),
                ),
                evidence: Txt::same(format!(
                    "misc · bootcount {} / max {} · slot_suffix _{slot}",
                    dev.boot_count, dev.max_boot_count
                )),
            }),
            "bootcount" => passed.push("bootcount"),
            "slots" if f.level != triage::Level::Ok => problems.push(TriageCheck {
                level: Level::Warn,
                title: Txt::new("槽位配置矛盾", "slot layout contradicts itself"),
                detail: Txt::owned(
                    format!(
                        "标记为 A/B，但只报告了 {} 个槽位；先别写入。",
                        dev.slots
                    ),
                    format!(
                        "Marked A/B but reports {} slot(s); hold off on writing.",
                        dev.slots
                    ),
                ),
                evidence: Txt::same(format!("slots={} · ab={}", dev.slots, dev.ab)),
            }),
            "slots" => passed.push("slots"),
            "fbe" if f.level != triage::Level::Ok => problems.push(TriageCheck {
                level: Level::Warn,
                title: Txt::new("userdata 未加密", "userdata is not encrypted"),
                detail: Txt::new(
                    "可以在不清数据的情况下改分区，但设备丢失即数据泄露。",
                    "Partitions can be changed without wiping, but a lost device leaks its data.",
                ),
                evidence: Txt::same("userdata · fstab 无 forceencrypt".to_string()),
            }),
            "fbe" => passed.push("fbe"),
            _ => {}
        }
    }

    // three cards max: the page has no room for a fourth without scrolling
    if problems.len() >= 3 {
        problems.truncate(3);
        return problems;
    }
    if !problems.is_empty() && !passed.is_empty() {
        let names = passed
            .iter()
            .map(|code| {
                if *code == "super_space" {
                    "super"
                } else {
                    *code
                }
            })
            .collect::<Vec<_>>()
            .join(" · ");
        problems.push(TriageCheck {
            level: Level::Ok,
            title: Txt::owned(
                format!("其余 {} 项正常", passed.len()),
                format!("{} other checks passed", passed.len()),
            ),
            detail: Txt::new(
                "其余检查都在预期范围，没有需要动手的地方。",
                "The rest of the checks are in range; nothing needs doing.",
            ),
            evidence: Txt::owned(format!("{names} · 只读"), format!("{names} · read only")),
        });
    } else if problems.is_empty() {
        // nothing wrong: show what was checked instead of an empty page
        problems.push(TriageCheck {
            level: Level::Ok,
            title: Txt::new("没有发现问题", "nothing looks wrong"),
            detail: Txt::new(
                "六项读数都在预期范围内，可以直接安装。",
                "All six readings are in range; the install can proceed.",
            ),
            evidence: Txt::owned(
                format!("{} · 只读", passed.join(" · ")),
                format!("{} · read only", passed.join(" · ")),
            ),
        });
    }
    problems
}

/// Does what the plan puts into `super` still fit?
///
/// Step-level budgeting (two partitions sharing one budget) lives in
/// `vela_host::plan`; here the plan already lists the steps, so we only need the
/// verdict for the sum.
fn risk(dev: &DeviceSpec, super_total: u64, demand: u64) -> PlanRisk {
    let free = dev.super_free;
    if demand > free {
        return PlanRisk::NoSpace { free, size: demand };
    }
    let left = free - demand;
    if left < super_total / 50 {
        return PlanRisk::Tight {
            free,
            total: super_total,
            size: demand,
        };
    }
    PlanRisk::Ok { free }
}

/// What the write would take at the measured streaming rate.
fn eta_secs(bytes: u64) -> u32 {
    let rate = vela_host::plan::ASSUMED_BYTES_PER_SEC.max(1);
    (bytes / rate).min(u32::MAX as u64) as u32
}

/// Facts for a package the UI only knows by name and size. Used when a real
/// file is not on disk (the browser demo has no filesystem).
pub fn facts_for(pkg: &Package) -> PackageFacts {
    let lower = pkg.name.to_ascii_lowercase();
    let format = if lower.ends_with(".zip") {
        Format::Zip
    } else if lower.ends_with(".tar.zst") {
        Format::TarZst
    } else if lower.ends_with(".img") {
        Format::RawImage
    } else if lower.ends_with(".bin") {
        Format::Payload
    } else {
        Format::Unknown
    };
    PackageFacts {
        name: pkg.name.to_string(),
        size: pkg.size,
        sha256: String::new(),
        format,
        is_delta: pkg.is_delta(),
        partitions: Vec::new(),
        expanded_bytes: pkg.size,
        notes: Vec::new(),
    }
}

/// The write plan as a markdown file the user can keep, diff or paste into a
/// bug report. Same numbers the page shows — no second source of truth.
pub fn plan_markdown(st: &State, lang: Lang) -> String {
    let zh = matches!(lang, Lang::Zh);
    let mut s = String::new();
    s.push_str(if zh {
        "# Vela · 写入预演\n\n"
    } else {
        "# Vela · write plan\n\n"
    });

    let slot = if st.slot == 0 { "a" } else { "b" };
    s.push_str(&format!(
        "- {}: {} ({})\n",
        if zh { "设备" } else { "device" },
        st.device,
        st.codename
    ));
    s.push_str(&format!(
        "- {}: slot {slot}\n",
        if zh { "槽位" } else { "slot" }
    ));
    if st.plan_from_recipe.is_some() {
        let file = st
            .recipes
            .get(st.recipe)
            .map(|r| r.file.as_ref())
            .unwrap_or("recipe");
        let signed = match st.recipes.get(st.recipe).map(|r| r.sig) {
            Some(SigState::Verified) => {
                if zh {
                    "签名已校验"
                } else {
                    "signature verified"
                }
            }
            Some(SigState::Bad) => {
                if zh {
                    "签名不符"
                } else {
                    "signature does not match"
                }
            }
            _ => {
                if zh {
                    "未签名"
                } else {
                    "unsigned"
                }
            }
        };
        s.push_str(&format!(
            "- {}: {file} · {signed}\n",
            if zh { "来源" } else { "source" }
        ));
    }
    let total: u64 = st.plan.iter().map(|p| p.bytes).sum();
    s.push_str(&format!(
        "- {}: {}{}{}\n\n",
        if zh { "写入量" } else { "writes" },
        st.plan.len(),
        if zh {
            " 个分区 · "
        } else {
            " partitions · "
        },
        human_size(total)
    ));

    s.push_str(if zh { "## 步骤\n\n" } else { "## Steps\n\n" });
    for (i, step) in st.plan.iter().enumerate() {
        let note = step.note.get(lang);
        s.push_str(&format!(
            "{}. `{}` — {} · {} · {}\n",
            i + 1,
            step.part,
            step.action.get(lang),
            human_size(step.bytes),
            note
        ));
    }

    let risk = match st.plan_risk {
        PlanRisk::Ok { free } => Txt::owned(
            format!("空间足够 · super 仍空闲 {}", human_size(free)),
            format!("enough room · {} free in super", human_size(free)),
        ),
        PlanRisk::Tight { free, .. } => Txt::owned(
            format!("写入后接近上限 · 只剩 {}", human_size(free)),
            format!("close to the limit · {} left", human_size(free)),
        ),
        PlanRisk::NoSpace { free, size } => Txt::owned(
            format!(
                "放不下 · 需要 {}，只有 {}",
                human_size(size),
                human_size(free)
            ),
            format!(
                "does not fit · needs {}, {} available",
                human_size(size),
                human_size(free)
            ),
        ),
        PlanRisk::NoDataSpace { free, size } => Txt::owned(
            format!(
                "放不下 · 需要 {}，/data 只有 {}",
                human_size(size),
                human_size(free)
            ),
            format!(
                "does not fit · needs {}, /data has {}",
                human_size(size),
                human_size(free)
            ),
        ),
        PlanRisk::Missing => Txt::new("设备上没有这个分区", "no such partition on this device"),
        PlanRisk::Delta => Txt::new(
            "增量包：这一版不写它，需要完整包",
            "delta payload: not supported, use a full package",
        ),
    };
    s.push_str(&format!(
        "\n## {}\n\n- {}\n",
        if zh { "风险" } else { "Risk" },
        risk.get(lang)
    ));
    s.push_str(&format!(
        "- {}: {}\n- {}: {}\n",
        if zh { "原块备份" } else { "block backup" },
        human_size(st.plan_backup),
        if zh { "预计耗时" } else { "estimate" },
        mmss(st.plan_eta_secs)
    ));
    s.push_str(if zh {
        "\n> 由 vela 生成；预演没有写入任何字节。\n"
    } else {
        "\n> generated by vela; the dry run wrote nothing.\n"
    });
    s
}

/// The triage page as a file the user can paste into a bug report. Same
/// numbers the page shows, the same evidence, nothing added.
pub fn triage_markdown(st: &State, lang: Lang) -> String {
    let zh = matches!(lang, Lang::Zh);
    let issues = st.triage.iter().filter(|c| c.level != Level::Ok).count();
    let slot = if st.slot == 0 { "a" } else { "b" };
    let mut s = String::new();
    s.push_str(if zh {
        "# Vela · 诊断报告\n\n"
    } else {
        "# Vela · triage report\n\n"
    });
    s.push_str(&format!(
        "- {}: {} ({})\n",
        if zh { "设备" } else { "device" },
        st.device,
        st.codename
    ));
    s.push_str(&format!(
        "- {}: {}\n- {}: slot {slot}\n",
        if zh { "固件" } else { "firmware" },
        if st.firmware.is_empty() {
            if zh {
                "未知"
            } else {
                "unknown"
            }
        } else {
            st.firmware.as_ref()
        },
        if zh { "槽位" } else { "slot" }
    ));
    s.push_str(&format!(
        "- AVB: {}\n- FBE: {}\n",
        if st.avb {
            if zh {
                "开启"
            } else {
                "on"
            }
        } else if zh {
            "关闭"
        } else {
            "off"
        },
        if st.fbe {
            if zh {
                "开启"
            } else {
                "on"
            }
        } else if zh {
            "关闭"
        } else {
            "off"
        }
    ));
    match (st.data_free, zh) {
        (0, true) => s.push_str(&format!(
            "- super 空闲: {} · /data 未挂载\n",
            human_size(st.super_free)
        )),
        (0, false) => s.push_str(&format!(
            "- super free: {} · /data not mounted\n",
            human_size(st.super_free)
        )),
        (_, zh) => s.push_str(&format!(
            "- {}: {} / {}\n",
            if zh { "super 空闲" } else { "super free" },
            human_size(st.super_free),
            human_size(st.data_free)
        )),
    }
    s.push_str(&format!(
        "- {}: {}\n\n## {}\n\n",
        if zh { "读取时间" } else { "read at" },
        st.time,
        if zh { "结论" } else { "Verdict" }
    ));
    s.push_str(&format!(
        "{}\n\n",
        if issues == 0 {
            if zh {
                "没有发现问题".to_string()
            } else {
                "No issues found".to_string()
            }
        } else if zh {
            format!("发现 {issues} 个问题")
        } else {
            format!("found {issues} issues")
        }
    ));

    s.push_str(&format!(
        "## {}\n\n",
        if zh { "启动链" } else { "Boot chain" }
    ));
    for link in st.chain.iter() {
        s.push_str(&format!(
            "- `{}` · {} · {}\n",
            link.name,
            level_word(link.level),
            link.note.get(lang)
        ));
    }

    s.push_str(&format!(
        "\n## {}\n\n",
        if zh { "诊断结果" } else { "Findings" }
    ));
    for (i, check) in st.triage.iter().enumerate() {
        s.push_str(&format!(
            "### {}. {} [{}]\n\n",
            i + 1,
            check.title.get(lang),
            level_word(check.level)
        ));
        s.push_str(&format!(
            "- {}: {}\n",
            if zh { "说明" } else { "detail" },
            check.detail.get(lang)
        ));
        s.push_str(&format!(
            "- {}: `{}`\n\n",
            if zh { "证据" } else { "evidence" },
            check.evidence.get(lang)
        ));
    }

    s.push_str(if zh {
        "> 只读诊断，未写入任何字节。由 vela 生成。\n"
    } else {
        "> read-only triage; nothing was written. generated by vela.\n"
    });
    s
}

/// The same verdict as machine-readable JSON, for whatever reads it next.
pub fn triage_json(st: &State, lang: Lang) -> String {
    let slot = if st.slot == 0 { "a" } else { "b" };
    let issues = st.triage.iter().filter(|c| c.level != Level::Ok).count();
    let mut s = String::new();
    s.push_str("{\n  \"tool\": \"vela\",\n  \"report\": \"triage\",\n");
    s.push_str(&format!(
        "  \"device\": {{\"model\": \"{}\", \"codename\": \"{}\", \"firmware\": \"{}\", \"slot\": \"{slot}\"}},\n",
        json_escape(&st.device),
        json_escape(&st.codename),
        json_escape(&st.firmware)
    ));
    s.push_str(&format!(
        "  \"verdict\": {{\"issues\": {issues}, \"time\": \"{}\"}},\n",
        json_escape(&st.time)
    ));
    s.push_str("  \"chain\": [\n");
    let mut rows: Vec<String> = Vec::new();
    for link in st.chain.iter() {
        rows.push(format!(
            "    {{\"name\": \"{}\", \"level\": \"{}\", \"note\": \"{}\"}}",
            json_escape(link.name),
            level_word(link.level),
            json_escape(link.note.get(lang))
        ));
    }
    s.push_str(&rows.join(",\n"));
    s.push_str("\n  ],\n  \"findings\": [\n");
    let mut rows: Vec<String> = Vec::new();
    for check in st.triage.iter() {
        rows.push(format!(
            "    {{\"level\": \"{}\", \"title\": \"{}\", \"detail\": \"{}\", \"evidence\": \"{}\"}}",
            level_word(check.level),
            json_escape(check.title.get(lang)),
            json_escape(check.detail.get(lang)),
            json_escape(check.evidence.get(lang))
        ));
    }
    s.push_str(&rows.join(",\n"));
    s.push_str("\n  ]\n}\n");
    s
}

fn level_word(level: Level) -> &'static str {
    match level {
        Level::Ok => "ok",
        Level::Warn => "warn",
        Level::Err => "err",
        Level::Info => "info",
        Level::Cmd => "cmd",
    }
}

fn json_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The triage page must echo the rule's verdict, not assume every rule that
    /// fired is a problem: a device with 2 GiB free in `super` and AVB on was
    /// being told its super was nearly full.
    /// The export is the page: every finding that is on screen has to be in the
    /// file, with the same evidence, and the JSON has to agree with the markdown.
    #[test]
    fn the_triage_report_carries_every_finding_and_its_evidence() {
        let mut dev = vela_host::device::demo_nezha();
        dev.super_free = 8 * 1024 * 1024;
        dev.fbe = false;
        let mut st = State::mock();
        refresh(&mut st, &dev);
        assert!(st.triage.len() >= 2);

        let md = triage_markdown(&st, Lang::Zh);
        assert!(md.starts_with("# Vela · 诊断报告"));
        for check in st.triage.iter() {
            assert!(
                md.contains(check.title.get(Lang::Zh)),
                "missing title {}",
                check.title.zh
            );
            assert!(
                md.contains(check.evidence.get(Lang::Zh)),
                "missing evidence for {}",
                check.title.zh
            );
        }

        let json = triage_json(&st, Lang::Zh);
        assert_eq!(json.matches("\"title\":").count(), st.triage.len());
        assert_eq!(json.matches("\"evidence\":").count(), st.triage.len());
        assert!(json.contains(&format!(
            "\"issues\": {}",
            st.triage.iter().filter(|c| c.level != Level::Ok).count()
        )));
    }

    #[test]
    fn a_healthy_device_is_not_told_its_super_is_full() {
        let mut dev = vela_host::device::demo_nezha();
        dev.super_free = 2 * 1024 * 1024 * 1024;
        dev.avb = true;

        let mut st = State::mock();
        refresh(&mut st, &dev);

        let titles: Vec<String> = st.triage.iter().map(|c| c.title.zh.to_string()).collect();
        assert!(
            !titles.iter().any(|t| t.contains("动态分区空间不足")),
            "{titles:?}"
        );
        assert!(
            !titles.iter().any(|t| t.contains("AVB 校验已关闭")),
            "{titles:?}"
        );
    }

    #[test]
    fn mars_fixture_drives_the_home_card() {
        let mut st = State::mock();
        let dev = device();
        apply_device(&mut st, &dev);
        assert_eq!(st.device.as_ref(), "Xiaomi 11 Pro");
        assert_eq!(st.codename.as_ref(), "mars");
        assert_eq!(st.soc.as_ref(), "SM8350");
        assert!(!st.avb);
        assert!(st.fbe);
        assert_eq!(st.storage_total, dev.partition("userdata").unwrap().size);
        assert!(st.storage_used > 0);
        assert_eq!(st.data_free, dev.data_free);
        assert_eq!(st.super_free, dev.super_free);
    }

    #[test]
    fn systems_are_only_stock_and_dsu() {
        let mut st = State::mock();
        init(&mut st, &device());
        assert_eq!(st.systems.len(), 2);
        assert_eq!(st.systems[0].kind, SystemKind::Slot);
        assert_eq!(st.systems[1].kind, SystemKind::Dsu);
        assert!(st.systems[0].active);
        assert!(!st.systems[1].active);
        assert_eq!(st.boot_target, 0);
        assert!(st.packages().is_empty());
        assert!(st.plan.is_empty());
    }

    #[test]
    fn runtime_overlays_live_values() {
        let mut st = State::mock();
        let rt = Runtime {
            codename: Some("mars".into()),
            slot: Some(1),
            battery: Some(91),
            temp_c: Some(38.4),
            charging: Some(false),
            storage_total: Some(100),
            storage_free: Some(40),
            ram_used: Some(5),
            ram_total: Some(8),
            uptime: Some("01:02".into()),
            time: Some("09:41".into()),
            timezone: Some("Asia/Shanghai".into()),
            adb_running: Some(true),
            usb_config: Some("mtp,adb".into()),
            kernel_log: Some(vec!["[0.000000] test".into()]),
            data_mounted: Some(true),
            dsu: Some(vela_host::probe::GsiStatus::Running),
            wifi: Some(vela_host::probe::WifiFacts {
                enabled: true,
                connected: true,
                ssid: Some("HomeNet".into()),
                ip: Some("192.0.2.20".into()),
                rssi: Some(-23),
            }),
            shell: Some("/sbin/busybox".into()),
        };
        apply_runtime(&mut st, &rt, &device());
        assert_eq!(st.dsu, DsuState::Running);
        assert!(st.systems[1].active);
        assert_eq!(st.boot_target, 1);
        assert_eq!(st.slot, 1);
        assert_eq!(st.battery, 91);
        assert_eq!(st.temp_c, 38.4);
        let last = st.temp_hist.len() - 1;
        assert_eq!(st.temp_hist[last], 38.4);
        assert_eq!(st.storage_used, 60);
        assert_eq!(st.data_free, 40);
        assert_eq!(st.ram_used, 5);
        assert_eq!(st.uptime.as_ref(), "01:02");
        assert_eq!(st.timezone.as_ref(), "Asia/Shanghai");
        assert!(st.data_mounted);
        assert!(st.wifi.known);
        assert!(st.wifi.connected);
        assert_eq!(st.wifi.ssid.get(Lang::Zh), "HomeNet");
        assert_eq!(st.wifi.ip.as_ref(), "192.0.2.20");
        assert_eq!(st.wifi.signal, 4);
        assert_eq!(st.settings[1].value.get(Lang::Zh), "HomeNet");
    }

    #[test]
    fn a_real_package_becomes_a_preview_plan() {
        let mut st = State::mock();
        st.slot = 0;
        let facts = PackageFacts {
            name: "boot.img".into(),
            size: 4096,
            sha256: String::new(),
            format: Format::BootImage,
            is_delta: false,
            partitions: vec![vela_host::package::InnerPart::new("boot", 4096)],
            expanded_bytes: 4096,
            notes: Vec::new(),
        };
        plan_from_package(&mut st, &device(), &facts, None);
        assert!(st.plan_preview_only);
        assert_eq!(st.plan.len(), 1);
        assert_eq!(st.plan[0].part, "boot_b");
        assert_eq!(st.plan_apply_target.as_deref(), Some("boot_b"));
        assert!(st.plan_apply_allowed);
        assert!(!st.plan_super_locked);
        assert!(!st.plan_risk.blocked());
    }

    #[test]
    fn a_vabc_slot_b_logical_partition_is_blocked() {
        let mut st = State::mock();
        st.slot = 0;
        let layout = vela_host::lp::parse_lpdump(include_str!("../../../fixtures/mars-lpdump.txt"));
        let facts = PackageFacts {
            name: "system.img".into(),
            size: 1024,
            sha256: String::new(),
            format: Format::RawImage,
            is_delta: false,
            partitions: vec![vela_host::package::InnerPart::new("system", 1024)],
            expanded_bytes: 1024,
            notes: Vec::new(),
        };
        plan_from_package(&mut st, &device(), &facts, Some(&layout));
        assert_eq!(st.plan[0].part, "system_b");
        assert_eq!(st.plan_risk, PlanRisk::Missing);
        assert!(!st.plan_apply_allowed);
        assert!(st.plan_super_locked);
    }
}
