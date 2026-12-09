//! The phone-side half of the read-only device adapter.
//!
//! Parsing lives in `vela-host::probe`; this file only reads `/proc`, sysfs and
//! `statvfs`, plus read-only opens of `/dev/block` nodes to identify filesystems
//! and vbmeta. Nothing here writes, mounts or takes a block device.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::ffi::CString;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use vela_app::live::Runtime;
use vela_app::SystemCmd;
use vela_core::{
    familiar_model, ledger_line, parse_ledger_line, BackupFile, BackupPart, Change, Fetch,
    FetchState, FileEntry, FsckTarget, Package, RecipeFile, RollbackEntry, SigState, Txt,
};
use vela_host::device::{DeviceSpec, Partition};
use vela_host::lp::parse_lpdump;
use vela_host::package::{
    detect, inspect_path, inspect_path_quick, AvbInfo, Format, PackageFacts,
};
use vela_host::probe::parse_cmdline;
use vela_host::sha256::Sha256;
use vela_io::{DiskMap, FileDisk};

/// A descriptor for the phone this binary is actually running on. Everything
/// is read-only; when a command is missing the field simply stays empty.
pub fn device_spec() -> DeviceSpec {
    let props = get_props();
    let cmdline = fs::read_to_string("/proc/cmdline").unwrap_or_default();
    let cmd = parse_cmdline(&cmdline);
    let mut partitions = physical_partitions();
    let layout = super_layout();
    if let Some(layout) = &layout {
        for lp in layout.mapped() {
            if partitions.iter().any(|p| p.name == lp.name) {
                continue;
            }
            partitions.push(Partition {
                name: lp.name.clone(),
                size: lp.size_bytes(),
                logical: true,
                fs: mapper_fs(&lp.name),
            });
        }
    }
    partitions.sort_by(|a, b| a.name.cmp(&b.name));

    let super_size = partitions
        .iter()
        .find(|p| p.name == "super")
        .map(|p| p.size)
        .unwrap_or(0);
    // without lpdump we cannot know which extents are mapped; reporting the
    // whole super as free would make a future plan look safe when it is not
    let super_free = layout
        .as_ref()
        .map(|l| super_size.saturating_sub(l.used_bytes()))
        .unwrap_or(0);
    let slot_suffix = props.get("ro.boot.slot_suffix").map(String::as_str).unwrap_or("");
    let ab = cmd.slot.is_some() || slot_suffix == "_a" || slot_suffix == "_b";
    let active_slot = cmd.slot.unwrap_or(0);
    let locked = props.get("ro.boot.flash.locked").map(String::as_str) == Some("1");
    let verified = props.get("ro.boot.verifiedbootstate").map(String::as_str);
    let crypto = props.get("ro.crypto.type").map(String::as_str);
    let market = props
        .get("ro.product.marketname")
        .filter(|v| !v.is_empty())
        .or_else(|| props.get("ro.product.model"))
        .cloned()
        .unwrap_or_default();
    let brand = props.get("ro.product.brand").cloned().unwrap_or_default();
    let model = format!("{brand} {market}").trim().to_string();

    DeviceSpec {
        codename: cmd
            .codename
            .or_else(|| props.get("ro.product.device").cloned())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| "unknown".to_string()),
        model: if model.is_empty() {
            "Android device".to_string()
        } else {
            familiar_model(&model).into_owned()
        },
        soc: props
            .get("ro.soc.model")
            .filter(|v| !v.is_empty())
            .or_else(|| props.get("ro.board.platform"))
            .cloned()
            .unwrap_or_default(),
        firmware: props
            .get("ro.build.version.incremental")
            .cloned()
            .unwrap_or_default(),
        ab,
        virtual_ab: cmd
            .virtual_ab
            .unwrap_or_else(|| layout.as_ref().map(|l| l.virtual_ab()).unwrap_or(false)),
        slots: if ab { 2 } else { 1 },
        avb: locked && verified == Some("green"),
        fbe: crypto == Some("file"),
        super_free,
        data_free: data_space().map(|(_, free)| free).unwrap_or(0),
        active_slot,
        boot_count: boot_count(&props, &cmdline),
        max_boot_count: props
            .get("ro.boot.max_boot_count")
            .or_else(|| props.get("ro.boot.maxbootcount"))
            .and_then(|v| v.parse().ok())
            .unwrap_or(5),
        vbmeta_flags: vbmeta_flags(active_slot),
        partitions,
    }
}

fn mapper_fs(name: &str) -> Option<String> {
    let mut file = fs::File::open(format!("/dev/block/mapper/{name}")).ok()?;
    let mut head = [0u8; 4096];
    let n = file.read(&mut head).ok()?;
    match detect(&head[..n]) {
        Format::Ext4 => Some("ext4".to_string()),
        Format::Erofs => Some("erofs".to_string()),
        Format::F2fs => Some("f2fs".to_string()),
        _ => None,
    }
}

fn boot_count(props: &BTreeMap<String, String>, cmdline: &str) -> u32 {
    if let Some(value) = props.get("ro.boot.bootcount") {
        if let Ok(count) = value.parse() {
            return count;
        }
    }
    cmdline
        .split_whitespace()
        .find_map(|token| token.strip_prefix("androidboot.bootcount="))
        .and_then(|value| value.parse().ok())
        .unwrap_or(0)
}

fn vbmeta_flags(slot: u8) -> Option<u32> {
    let name = if slot == 1 { "vbmeta_b" } else { "vbmeta_a" };
    let mut file = fs::File::open(format!("/dev/block/by-name/{name}")).ok()?;
    let mut head = [0u8; 124];
    file.read_exact(&mut head).ok()?;
    AvbInfo::parse(&head).map(|info| info.flags)
}

fn parse_props(text: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix('[') else {
            continue;
        };
        let Some((key, rest)) = rest.split_once("]: [") else {
            continue;
        };
        if let Some(value) = rest.strip_suffix(']') {
            out.insert(key.to_string(), value.to_string());
        }
    }
    out
}

fn get_props() -> BTreeMap<String, String> {
    let output = std::process::Command::new("/system/bin/getprop")
        .output()
        .or_else(|_| std::process::Command::new("getprop").output());
    match output {
        Ok(out) if out.status.success() => {
            parse_props(&String::from_utf8_lossy(&out.stdout))
        }
        _ => BTreeMap::new(),
    }
}

fn physical_partitions() -> Vec<Partition> {
    let Ok(entries) = fs::read_dir("/dev/block/by-name") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        // by-name also exposes whole-disk aliases (sda, sdb, ...). They are not
        // partitions; keeping them would double-count the disk in totals.
        if is_whole_disk(&name) {
            continue;
        }
        let Ok(target) = fs::read_link(entry.path()) else {
            continue;
        };
        let Some(base) = target.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let size = fs::read_to_string(format!("/sys/class/block/{base}/size"))
            .ok()
            .and_then(|text| text.trim().parse::<u64>().ok())
            .map(|sectors| sectors.saturating_mul(512))
            .or_else(|| blockdev_size(&entry.path()));
        let Some(size) = size else {
            continue;
        };
        out.push(Partition {
            name,
            size,
            logical: false,
            fs: None,
        });
    }
    out
}

fn is_whole_disk(name: &str) -> bool {
    if let Some(rest) = name.strip_prefix("sd") {
        return rest.len() == 1 && rest.chars().all(|c| c.is_ascii_alphabetic());
    }
    if let Some(rest) = name.strip_prefix("mmcblk") {
        return !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit());
    }
    false
}

fn blockdev_size(path: &Path) -> Option<u64> {    let output = std::process::Command::new("/system/bin/blockdev")
        .arg("--getsize64")
        .arg(path)
        .output()
        .or_else(|_| {
            std::process::Command::new("blockdev")
                .arg("--getsize64")
                .arg(path)
                .output()
        })
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8_lossy(&output.stdout).trim().parse().ok()
}

pub fn super_layout() -> Option<vela_host::lp::SuperLayout> {
    let output = std::process::Command::new("/system/bin/lpdump")
        .output()
        .or_else(|_| std::process::Command::new("lpdump").output());
    match output {
        Ok(out) if out.status.success() => {
            let text = String::from_utf8_lossy(&out.stdout);
            let layout = parse_lpdump(&text);
            // a successful command that parsed no slots is not useful either
            (!layout.partitions.is_empty()).then_some(layout)
        }
        _ => None,
    }
}

/// Scan a directory for install packages. The plan is built later; this only
/// identifies files and, for small ones, hashes them. Large files are left
/// unhashed so opening the page does not read a multi-GiB OTA.
pub fn scan_packages(dir: &str) -> (Vec<Package>, Vec<PackageFacts>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return (Vec::new(), Vec::new());
    };
    let mut found: Vec<(String, Package, PackageFacts)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() || meta.len() == 0 {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        let lower = name.to_ascii_lowercase();
        let interesting = [".zip", ".img", ".bin", ".tar.gz", ".tar.zst", ".gz", ".zst"]
            .iter()
            .any(|ext| lower.ends_with(ext));
        if !interesting {
            continue;
        }
        let facts = if meta.len() <= 64 * 1024 * 1024 {
            inspect_path(&path).or_else(|_| inspect_path_quick(&path))
        } else {
            inspect_path_quick(&path)
        };
        let Ok(facts) = facts else {
            continue;
        };
        let kind = match facts.format {
            vela_host::package::Format::Payload => "PAYLOAD",
            vela_host::package::Format::Zip => "ZIP",
            vela_host::package::Format::TarGz | vela_host::package::Format::TarZst => "ROOTFS",
            _ => "IMG",
        };
        let note = if facts.sha256.is_empty() {
            format!("{} · 只读扫描 · SHA 未算", facts.format.label())
        } else {
            format!(
                "{} · SHA {}…",
                facts.format.label(),
                &facts.sha256[..facts.sha256.len().min(12)]
            )
        };
        let package = Package {
            name: Cow::Owned(facts.name.clone()),
            kind,
            size: facts.size,
            verified: false,
            note: Txt::owned(note.clone(), note),
        };
        found.push((name, package, facts));
    }
    found.sort_by(|a, b| a.0.cmp(&b.0));
    found
        .into_iter()
        .map(|(_, package, facts)| (package, facts))
        .unzip()
}

/// Write one raw image into the inactive slot's physical partition. This is
/// deliberately narrow: no super, no logical partitions, no sparse/zip/payload.
/// Write a package: one raw/boot image, or a `payload.bin` whose partitions all
/// pass [`vela_host::plan::apply_gate`].
///
/// The gate runs here as well as in the UI, because this is the function that
/// opens block devices. Everything it allows is written with the original
/// blocks kept first, so a failure rolls back to what was there.
pub fn apply_package(
    path: &str,
    dev: &DeviceSpec,
    layout: Option<&vela_host::lp::SuperLayout>,
    counter: Option<Arc<AtomicU64>>,
) -> Result<String, String> {
    let source = Path::new(path);
    let facts = inspect_path(source).map_err(|e| format!("inspect {path}: {e}"))?;
    let allowed = matches!(
        facts.format,
        Format::RawImage | Format::Unknown | Format::BootImage | Format::Payload
    );
    if !allowed {
        return Err(format!(
            "{} is {}; this path writes raw/boot images and payload.bin",
            facts.name,
            facts.format.label()
        ));
    }
    if facts.format != Format::Payload && facts.partitions.len() != 1 {
        return Err("a raw image writes exactly one partition".to_string());
    }

    let slot = dev.other_slot(dev.active_slot);
    let plan = match layout {
        Some(layout) => vela_host::plan::build_with_super(&facts, dev, slot, layout),
        None => vela_host::plan::build(&facts, dev, slot),
    };
    let kind = vela_host::plan::apply_gate(&plan, dev, layout, slot)?;

    let backup_bytes: u64 = plan.steps.iter().map(|s| s.bytes).sum();
    let free = data_space().map(|(_, free)| free).unwrap_or(0);
    if free < backup_bytes.saturating_add(16 * 1024 * 1024) {
        return Err("not enough /data space for the original-block backup".to_string());
    }

    // every disk the plan touches is opened before the first byte is written
    let mut disks = DiskMap::new();
    for step in &plan.steps {
        let name = step
            .disk
            .clone()
            .unwrap_or_else(|| vela_host::device::strip_slot(&step.part).to_string());
        if disks.names().any(|n| n == name) {
            continue;
        }
        let device_path = if name == "super" {
            Path::new("/dev/block/by-name/super").to_path_buf()
        } else {
            Path::new("/dev/block/by-name").join(&step.target)
        };
        let disk = FileDisk::open(&device_path)
            .map_err(|e| format!("{}: {e}", device_path.display()))?;
        disks.insert(&name, disk);
    }

    let backup_dir = Path::new("/data/vela/backup").to_path_buf();
    fs::create_dir_all(&backup_dir).map_err(|e| format!("create backup dir: {e}"))?;
    let opts = vela_host::apply::ApplyOpts {
        chunk: 1024 * 1024,
        hash: true,
        backup_dir: Some(backup_dir),
    };

    let applied = if facts.format == Format::Payload {
        // a payload is read from the file as it goes: only its header and
        // manifest ever sit in memory
        let mut payload_disk =
            FileDisk::open(source).map_err(|e| format!("open payload: {e}"))?;
        let inner = vela_host::apply::PackagePayload::from_device(&mut payload_disk)
            .map_err(|e| format!("payload: {e}"))?;
        let mut payload = CountingPackage { inner, counter };
        vela_host::apply::apply(&plan, &mut disks, &mut payload, &opts)
            .map_err(|e| format!("write from payload: {e}"))?
    } else {
        let mut payload = CountingPayload {
            inner: vela_host::apply::FilePayload::open(source)
                .map_err(|e| format!("open payload: {e}"))?,
            counter,
        };
        vela_host::apply::apply(&plan, &mut disks, &mut payload, &opts)
            .map_err(|e| format!("write: {e}"))?
    };

    let source_kind = if facts.format == Format::Payload {
        "package"
    } else {
        "local"
    };
    for (done, step) in applied.steps.iter().zip(plan.steps.iter()) {
        ledger_note(
            "write_image",
            source_kind,
            &step.target,
            Some(done.bytes),
            &done.sha256,
            applied.backup_bytes > 0,
        );
    }
    Ok(format!(
        "{} → {:?} · {} steps · {} bytes · backup {}",
        facts.name,
        kind,
        applied.steps.len(),
        applied.steps.iter().map(|s| s.bytes).sum::<u64>(),
        applied.backup_bytes
    ))
}

/// A payload that keeps the progress counter moving.
struct CountingPackage<'a> {
    inner: vela_host::apply::PackagePayload<'a>,
    counter: Option<Arc<AtomicU64>>,
}

impl vela_host::apply::Payload for CountingPackage<'_> {
    fn open(&mut self, part: &str, bytes: u64) -> std::io::Result<()> {
        self.inner.open(part, bytes)
    }

    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        if let Some(counter) = &self.counter {
            counter.fetch_add(n as u64, Ordering::Relaxed);
        }
        Ok(n)
    }
}

struct CountingPayload {
    inner: vela_host::apply::FilePayload,
    counter: Option<Arc<AtomicU64>>,
}

impl vela_host::apply::Payload for CountingPayload {
    fn open(&mut self, part: &str, bytes: u64) -> std::io::Result<()> {
        self.inner.open(part, bytes)
    }

    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        if let Some(counter) = &self.counter {
            counter.fetch_add(n as u64, Ordering::Relaxed);
        }
        Ok(n)
    }
}

/// Recipes live here; a `.toml.sig` next to a recipe is what gets checked.
pub const RECIPE_DIR: &str = "/data/vela/recipes";

/// The folder as it is on disk, each file with what its signature proved.
pub fn recipes() -> Vec<RecipeFile> {
    let mut out: Vec<RecipeFile> = Vec::new();
    let Ok(entries) = fs::read_dir(RECIPE_DIR) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("toml") {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let sig = match fs::read(format!("{}.sig", path.display())) {
            Ok(sig) => match vela_host::sig::verify_recipe(text.as_bytes(), &sig) {
                Ok(()) => SigState::Verified,
                Err(_) => SigState::Bad,
            },
            Err(_) => SigState::Unsigned,
        };
        let parsed = vela_host::recipe::Recipe::parse(&text);
        let (name, summary, steps) = match &parsed {
            Ok(r) => (r.name.clone(), r.summary.clone(), r.steps.len()),
            Err(_) => (
                path.file_stem()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default(),
                String::new(),
                0,
            ),
        };
        out.push(RecipeFile {
            name: Txt::owned(name.clone(), name),
            file: Cow::Owned(path.display().to_string()),
            steps,
            sig,
            summary: Txt::owned(summary.clone(), summary),
            text,
        });
    }
    out.sort_by(|a, b| a.file.cmp(&b.file));
    out
}

/// One source file per step, opened by the bare partition name the plan uses.
struct RecipePayload {
    sources: Vec<(String, std::path::PathBuf)>,
    file: Option<fs::File>,
    counter: Option<Arc<AtomicU64>>,
}

impl vela_host::apply::Payload for RecipePayload {
    fn open(&mut self, part: &str, _bytes: u64) -> std::io::Result<()> {
        let path = self
            .sources
            .iter()
            .find(|(name, _)| name == part)
            .map(|(_, path)| path.clone())
            .ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    format!("no source file for {part}"),
                )
            })?;
        let mut file = fs::File::open(&path)?;
        file.seek(SeekFrom::Start(0))?;
        self.file = Some(file);
        Ok(())
    }

    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let file = self
            .file
            .as_mut()
            .ok_or_else(|| std::io::Error::other("no source file opened"))?;
        let n = file.read(buf)?;
        if n == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "recipe source ended before the planned bytes were read",
            ));
        }
        if let Some(counter) = &self.counter {
            counter.fetch_add(n as u64, Ordering::Relaxed);
        }
        Ok(n)
    }
}

/// Run a recipe file: verify it again here, then write every step.
///
/// The signature is checked on the phone as well as in the UI, because this is
/// the function that opens block devices.
pub fn apply_recipe(
    path: &str,
    dev: &DeviceSpec,
    counter: Option<Arc<AtomicU64>>,
) -> Result<String, String> {
    let file = Path::new(path);
    let text = fs::read_to_string(file).map_err(|e| format!("read {path}: {e}"))?;
    let sig = fs::read(format!("{path}.sig"))
        .map_err(|_| "配方没有 .sig 签名文件 · 不会执行".to_string())?;
    vela_host::sig::verify_recipe(text.as_bytes(), &sig)
        .map_err(|e| format!("签名校验失败：{e}"))?;
    let recipe =
        vela_host::recipe::Recipe::parse(&text).map_err(|e| format!("配方解析失败：{e}"))?;
    let run = recipe.runnable(dev, dev.other_slot(dev.active_slot))?;

    let dir = file.parent().unwrap_or(Path::new(RECIPE_DIR));
    let mut disks = DiskMap::new();
    let mut sources: Vec<(String, std::path::PathBuf)> = Vec::new();
    for (step, source) in run.plan.steps.iter().zip(run.sources.iter()) {
        let src = dir.join(source);
        let size = fs::metadata(&src)
            .map_err(|e| format!("{}: {e}", src.display()))?
            .len();
        if size < step.bytes {
            return Err(format!(
                "{} 只有 {size} 字节，配方要写 {}",
                src.display(),
                step.bytes
            ));
        }
        let device_path = Path::new("/dev/block/by-name").join(&step.target);
        let disk = FileDisk::open(&device_path)
            .map_err(|e| format!("{}: {e}", device_path.display()))?;
        disks.insert(vela_host::device::strip_slot(&step.part), disk);
        sources.push((step.part.clone(), src));
    }

    let free = data_space().map(|(_, free)| free).unwrap_or(0);
    if free < run.plan.backup_bytes.saturating_add(16 * 1024 * 1024) {
        return Err("not enough /data space for the original-block backups".to_string());
    }

    let backup_dir = Path::new("/data/vela/backup").to_path_buf();
    fs::create_dir_all(&backup_dir).map_err(|e| format!("create backup dir: {e}"))?;
    let opts = vela_host::apply::ApplyOpts {
        chunk: 1024 * 1024,
        hash: true,
        backup_dir: Some(backup_dir),
    };
    let mut payload = RecipePayload {
        sources,
        file: None,
        counter,
    };
    let applied = vela_host::apply::apply(&run.plan, &mut disks, &mut payload, &opts)
        .map_err(|e| format!("配方写入失败：{e}"))?;
    for (done, step) in applied.steps.iter().zip(run.plan.steps.iter()) {
        ledger_note(
            "write_image",
            "recipe",
            &step.target,
            Some(done.bytes),
            &done.sha256,
            applied.backup_bytes > 0,
        );
    }
    if run.reboot {
        reboot_now()?;
    }
    Ok(format!(
        "{} steps · {} bytes · backup {}",
        applied.steps.len(),
        applied.steps.iter().map(|s| s.bytes).sum::<u64>(),
        applied.backup_bytes
    ))
}

/// Worker process: run the recipe, keeping the same progress and status files
/// the single-image writer uses.
pub fn run_recipe_worker(path: &str) -> Result<(), String> {
    let text = fs::read_to_string(path).map_err(|e| format!("read {path}: {e}"))?;
    let recipe =
        vela_host::recipe::Recipe::parse(&text).map_err(|e| format!("配方解析失败：{e}"))?;
    let dev = device_spec();
    let run = recipe.runnable(&dev, dev.other_slot(dev.active_slot))?;
    let total = run.plan.write_bytes;
    let counter = Arc::new(AtomicU64::new(0));
    let stop = Arc::new(AtomicBool::new(false));
    let progress_counter = Arc::clone(&counter);
    let progress_stop = Arc::clone(&stop);
    let progress = std::thread::spawn(move || {
        while !progress_stop.load(Ordering::Relaxed) {
            let written = progress_counter.load(Ordering::Relaxed);
            let _ = fs::write(
                "/data/vela/logs/apply.progress",
                format!("{written} {total}\n"),
            );
            std::thread::sleep(Duration::from_millis(200));
        }
        let written = progress_counter.load(Ordering::Relaxed);
        let _ = fs::write(
            "/data/vela/logs/apply.progress",
            format!("{written} {total}\n"),
        );
    });
    let result = apply_recipe(path, &dev, Some(Arc::clone(&counter)));
    stop.store(true, Ordering::Relaxed);
    let _ = progress.join();
    let code = if result.is_ok() { "0" } else { "1" };
    let _ = fs::write("/data/vela/logs/apply.status", format!("{code}\n"));
    match result {
        Ok(line) => {
            eprintln!("recipe ok: {line}");
            Ok(())
        }
        Err(e) => {
            eprintln!("recipe failed: {e}");
            Err(e)
        }
    }
}

/// Spawn the recipe worker detached, with output going to apply.log.
pub fn spawn_recipe_worker(path: &str) -> Result<(), String> {
    spawn_worker("--recipe-worker", path)
}

const WIFI_DIR: &str = "/data/vela/wifi";
const WIFI_CONF: &str = "/data/vela/wifi/wpa_supplicant.conf";
const WIFI_CTRL: &str = "/data/vela/wifi/ctrl";
const WIFI_KNOWN: &str = "/data/vela/wifi/networks.tsv";

/// What the radio looks like from here, in the shape the UI wants it.
pub struct WifiProbe {
    pub available: bool,
    /// Which piece is missing when `available` is false.
    pub reason: String,
    pub enabled: bool,
    pub connected: bool,
    pub ssid: String,
    pub ip: String,
    pub signal: u8,
}

/// How a Wi-Fi command ended.
pub enum WifiOutcome {
    Scanned(Vec<vela_host::wifi::ScanEntry>),
    Joined { ssid: String, ip: String },
    Forgotten(String),
    Failed(String),
}

static WIFI_BUSY: AtomicBool = AtomicBool::new(false);
static WIFI_OUT: Mutex<Option<WifiOutcome>> = Mutex::new(None);

fn which(names: &[&str]) -> Option<String> {
    names
        .iter()
        .find(|p| Path::new(p).exists())
        .map(|p| p.to_string())
}

fn wifi_iface() -> Option<String> {
    let entries = fs::read_dir("/sys/class/net").ok()?;
    let mut names: Vec<String> = entries
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n.starts_with("wlan"))
        .collect();
    names.sort();
    names.into_iter().next()
}

fn wpa_cli_path() -> Option<String> {
    which(&[
        "/system/bin/wpa_cli",
        "/sbin/wpa_cli",
        "/vendor/bin/hw/wpa_cli",
        "/usr/bin/wpa_cli",
    ])
}

fn supplicant_path() -> Option<String> {
    which(&[
        "/system/bin/wpa_supplicant",
        "/sbin/wpa_supplicant",
        "/vendor/bin/hw/wpa_supplicant",
        "/usr/bin/wpa_supplicant",
    ])
}

fn dhcp_path() -> Option<String> {
    which(&[
        "/system/bin/udhcpc",
        "/sbin/udhcpc",
        "/system/bin/dhcpcd",
        "/sbin/dhcpcd",
        "/usr/sbin/udhcpc",
    ])
}

fn ip_path() -> Option<String> {
    which(&["/system/bin/ip", "/sbin/ip", "/usr/bin/ip"])
}

fn run(program: &str, args: &[&str]) -> Result<String, String> {
    let out = std::process::Command::new(program)
        .args(args)
        .output()
        .map_err(|e| format!("{program}: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("{program} {}: {}", args.join(" "), err.trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

fn wpa_cli(iface: &str, args: &[&str]) -> Result<String, String> {
    let cli = wpa_cli_path().ok_or_else(|| "没有 wpa_cli".to_string())?;
    let mut all = vec!["-i", iface, "-p", WIFI_CTRL];
    all.extend_from_slice(args);
    run(&cli, &all)
}

fn known_networks() -> Vec<(String, Option<String>)> {
    let Ok(text) = fs::read_to_string(WIFI_KNOWN) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|line| {
            let mut parts = line.split('\t');
            let ssid = parts.next()?.trim().to_string();
            if ssid.is_empty() {
                return None;
            }
            let psk = parts.next().unwrap_or("").trim().to_string();
            Some((ssid, if psk.is_empty() { None } else { Some(psk) }))
        })
        .collect()
}

fn write_known(networks: &[(String, Option<String>)]) -> Result<(), String> {
    fs::create_dir_all(WIFI_DIR).map_err(|e| format!("create {WIFI_DIR}: {e}"))?;
    let mut text = String::new();
    for (ssid, psk) in networks {
        text.push_str(&format!("{ssid}\t{}\n", psk.clone().unwrap_or_default()));
    }
    fs::write(WIFI_KNOWN, text).map_err(|e| format!("write {WIFI_KNOWN}: {e}"))
}

fn write_conf(networks: &[(String, Option<String>)]) -> Result<(), String> {
    fs::create_dir_all(WIFI_CTRL).map_err(|e| format!("create {WIFI_CTRL}: {e}"))?;
    let conf = vela_host::wifi::supplicant_conf(WIFI_CTRL, networks);
    fs::write(WIFI_CONF, conf).map_err(|e| format!("write {WIFI_CONF}: {e}"))
}

/// Bring the interface up and make sure a supplicant is listening on it.
fn wifi_ready(iface: &str) -> Result<(), String> {
    if let Some(ip) = ip_path() {
        let _ = run(&ip, &["link", "set", iface, "up"]);
    }
    if wpa_cli(iface, &["status"]).is_ok() {
        return Ok(());
    }
    let supplicant = supplicant_path().ok_or_else(|| "没有 wpa_supplicant".to_string())?;
    write_conf(&known_networks())?;
    for driver in ["nl80211", "wext"] {
        let spawned = std::process::Command::new(&supplicant)
            .args(["-B", "-i", iface, "-c", WIFI_CONF, "-D", driver])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        if spawned.is_err() {
            continue;
        }
        std::thread::sleep(Duration::from_millis(1500));
        if wpa_cli(iface, &["status"]).is_ok() {
            return Ok(());
        }
    }
    Err("wpa_supplicant 起不来".to_string())
}

fn wifi_ip(iface: &str) -> Option<String> {
    let ip = ip_path()?;
    let out = run(&ip, &["-4", "addr", "show", iface]).ok()?;
    vela_host::wifi::parse_ip_addr(&out)
}

/// The state the UI shows. Cheap enough to poll a couple of times a second.
pub fn wifi_probe() -> WifiProbe {
    // every missing piece is named: "no radio" alone sends people looking for
    // a driver when the tools are missing too
    let mut missing: Vec<&str> = Vec::new();
    if wifi_iface().is_none() {
        missing.push("没有 wlan 网卡");
    }
    if supplicant_path().is_none() {
        missing.push("没有 wpa_supplicant");
    }
    if wpa_cli_path().is_none() {
        missing.push("没有 wpa_cli");
    }
    if dhcp_path().is_none() {
        missing.push("没有 DHCP 客户端");
    }
    if !missing.is_empty() {
        return WifiProbe {
            available: false,
            reason: format!("{}，这台 recovery 连不了 Wi-Fi", missing.join("、")),
            enabled: false,
            connected: false,
            ssid: String::new(),
            ip: "—".to_string(),
            signal: 0,
        };
    }
    let iface = wifi_iface().unwrap_or_default();
    let status = wpa_cli(&iface, &["status"])
        .map(|text| vela_host::wifi::parse_supplicant_status(&text))
        .unwrap_or_default();
    let ip = wifi_ip(&iface).or_else(|| status.ip.clone());
    WifiProbe {
        available: true,
        reason: String::new(),
        enabled: true,
        connected: status.connected(),
        ssid: status.ssid.clone().unwrap_or_default(),
        ip: ip.clone().unwrap_or_else(|| "—".to_string()),
        signal: 0,
    }
}

fn wifi_scan(iface: &str) -> Result<Vec<vela_host::wifi::ScanEntry>, String> {
    wifi_ready(iface)?;
    wpa_cli(iface, &["scan"])?;
    std::thread::sleep(Duration::from_millis(3000));
    let text = wpa_cli(iface, &["scan_results"])?;
    let mut rows = vela_host::wifi::parse_scan_results(&text);
    rows.sort_by(|a, b| b.signal.cmp(&a.signal));
    Ok(rows)
}

fn wifi_join(iface: &str, ssid: &str, psk: &str) -> Result<(String, String), String> {
    wifi_ready(iface)?;
    let networks = vela_host::wifi::with_network(
        &known_networks(),
        ssid,
        if psk.is_empty() { None } else { Some(psk) },
    );
    write_known(&networks)?;
    write_conf(&networks)?;
    wpa_cli(iface, &["reconfigure"])?;
    wpa_cli(iface, &["reconnect"])?;

    // joining takes a moment; the address is what makes it count
    let mut joined = false;
    for _ in 0..15 {
        std::thread::sleep(Duration::from_millis(1000));
        if let Ok(text) = wpa_cli(iface, &["status"]) {
            if vela_host::wifi::parse_supplicant_status(&text).connected() {
                joined = true;
                break;
            }
        }
    }
    if !joined {
        return Err(format!("{ssid} 没连上：密码不对或信号太弱"));
    }
    let dhcp = dhcp_path().ok_or_else(|| "没有 DHCP 客户端，拿不到地址".to_string())?;
    let _ = run(&dhcp, &["-i", iface, "-n", "-q"]);
    let ip = wifi_ip(iface).ok_or_else(|| "连上了但没有拿到地址".to_string())?;
    Ok((ssid.to_string(), ip))
}

fn wifi_forget(iface: &str, ssid: &str) -> Result<(), String> {
    let networks = vela_host::wifi::without_network(&known_networks(), ssid);
    write_known(&networks)?;
    if supplicant_path().is_some() {
        write_conf(&networks)?;
        let _ = wpa_cli(iface, &["reconfigure"]);
    }
    Ok(())
}

/// Start a Wi-Fi command on a worker thread; the answer arrives through
/// [`wifi_take`]. Only one runs at a time.
pub fn wifi_start(cmd: vela_app::WifiCmd) -> Result<(), String> {
    if WIFI_BUSY.swap(true, Ordering::SeqCst) {
        return Err("上一个 Wi-Fi 操作还没结束".to_string());
    }
    let Some(iface) = wifi_iface() else {
        WIFI_BUSY.store(false, Ordering::SeqCst);
        return Err("没有找到 wlan 网卡".to_string());
    };
    std::thread::spawn(move || {
        let outcome = match cmd {
            vela_app::WifiCmd::Scan => match wifi_scan(&iface) {
                Ok(rows) => WifiOutcome::Scanned(rows),
                Err(e) => WifiOutcome::Failed(e),
            },
            vela_app::WifiCmd::Connect { ssid, psk } => match wifi_join(&iface, &ssid, &psk) {
                Ok((ssid, ip)) => WifiOutcome::Joined { ssid, ip },
                Err(e) => WifiOutcome::Failed(e),
            },
            vela_app::WifiCmd::Forget { ssid } => match wifi_forget(&iface, &ssid) {
                Ok(()) => WifiOutcome::Forgotten(ssid),
                Err(e) => WifiOutcome::Failed(e),
            },
        };
        if let Ok(mut slot) = WIFI_OUT.lock() {
            *slot = Some(outcome);
        }
        WIFI_BUSY.store(false, Ordering::SeqCst);
    });
    Ok(())
}

/// The answer to the last command, once.
pub fn wifi_take() -> Option<WifiOutcome> {
    WIFI_OUT.lock().ok().and_then(|mut slot| slot.take())
}

/// The download queue is a file: one line per entry, `url\tsha256\tdest`.
pub const QUEUE_FILE: &str = "/data/vela/queue.tsv";

const FETCH_PROGRESS: &str = "/data/vela/logs/fetch.progress";
const FETCH_STATUS: &str = "/data/vela/logs/fetch.status";
const FETCH_STOP: &str = "/data/vela/logs/fetch.stop";

struct QueueEntry {
    url: String,
    sha256: String,
    dest: String,
}

fn read_queue() -> Vec<QueueEntry> {
    let Ok(text) = fs::read_to_string(QUEUE_FILE) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|line| {
            let mut parts = line.split('\t');
            let url = parts.next()?.trim().to_string();
            if url.is_empty() {
                return None;
            }
            Some(QueueEntry {
                url,
                sha256: parts.next().unwrap_or("").trim().to_string(),
                dest: parts.next().unwrap_or("").trim().to_string(),
            })
        })
        .collect()
}

fn write_queue(entries: &[QueueEntry]) -> Result<(), String> {
    if let Some(parent) = Path::new(QUEUE_FILE).parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create queue dir: {e}"))?;
    }
    let mut text = String::new();
    for entry in entries {
        text.push_str(&format!("{}\t{}\t{}\n", entry.url, entry.sha256, entry.dest));
    }
    fs::write(QUEUE_FILE, text).map_err(|e| format!("write queue: {e}"))
}

fn marker(dest: &str, suffix: &str) -> String {
    format!("{dest}{suffix}")
}

fn one_line(text: &str) -> String {
    text.replace(['\n', '\r', '\t'], " ")
}

/// The queue as the phone sees it: every state comes from the files, so a
/// reboot cannot make the page lie.
pub fn fetch_queue() -> Vec<Fetch> {
    let running = fetch_progress().map(|(index, _, _)| index);
    read_queue()
        .into_iter()
        .enumerate()
        .map(|(index, entry)| {
            let dest = Path::new(&entry.dest);
            let part = vela_host::fetch::FetchPlan::part_path(dest);
            let landed = dest.exists();
            let have = if landed {
                fs::metadata(dest).map(|m| m.len()).unwrap_or(0)
            } else {
                fs::metadata(&part).map(|m| m.len()).unwrap_or(0)
            };
            let total = fs::read_to_string(marker(&entry.dest, ".size"))
                .ok()
                .and_then(|text| text.trim().parse::<u64>().ok())
                .unwrap_or(if landed { have } else { 0 });
            let on_disk = fs::read_to_string(marker(&entry.dest, ".verified")).unwrap_or_default();
            let verified = landed
                && !entry.sha256.is_empty()
                && on_disk.trim().eq_ignore_ascii_case(&entry.sha256);
            let error = fs::read_to_string(marker(&entry.dest, ".error")).unwrap_or_default();
            let state = if landed {
                FetchState::Done
            } else if running == Some(index) {
                FetchState::Running
            } else if !error.trim().is_empty() {
                FetchState::Failed
            } else if fs::metadata(marker(&entry.dest, ".paused")).is_ok() {
                FetchState::Paused
            } else {
                FetchState::Planning
            };
            let name = entry
                .dest
                .rsplit('/')
                .next()
                .unwrap_or(&entry.dest)
                .to_string();
            Fetch {
                name: Txt::owned(name.clone(), name),
                url: Cow::Owned(entry.url),
                dest: Cow::Owned(entry.dest),
                total,
                have,
                speed: 0,
                sha256: Cow::Owned(entry.sha256),
                state,
                error: Cow::Owned(one_line(error.trim())),
                verified,
            }
        })
        .collect()
}

/// Do what the UI asked: add, start, pause or drop a queue entry.
pub fn fetch_command(cmd: vela_app::FetchCmd) -> Result<(), String> {
    match cmd {
        vela_app::FetchCmd::Add { url, sha256, dest } => {
            if url.contains(['\t', '\n', '\r']) || dest.contains(['\t', '\n', '\r']) {
                return Err("链接或路径里有制表符或换行，不能进队列".to_string());
            }
            if !(url.starts_with("http://") || url.starts_with("https://")) {
                return Err("只接受 http:// 或 https:// 链接".to_string());
            }
            if !dest.starts_with("/data/") {
                return Err("下载只能落到 /data".to_string());
            }
            let mut entries = read_queue();
            if entries.iter().any(|e| e.url == url && e.dest == dest) {
                return Err("这个链接已经在队列里".to_string());
            }
            entries.push(QueueEntry { url, sha256, dest });
            write_queue(&entries)
        }
        vela_app::FetchCmd::Start(index) => {
            let entries = read_queue();
            let Some(entry) = entries.get(index) else {
                return Err("队列里没有这一项".to_string());
            };
            if Path::new(&entry.dest).exists() {
                return Err("这个文件已经落盘".to_string());
            }
            if fetch_progress().is_some() {
                return Err("已有一个下载在进行".to_string());
            }
            let _ = fs::remove_file(marker(&entry.dest, ".paused"));
            let _ = fs::remove_file(marker(&entry.dest, ".error"));
            spawn_fetch_worker(index)
        }
        vela_app::FetchCmd::Pause(index) => {
            let entries = read_queue();
            let Some(entry) = entries.get(index) else {
                return Err("队列里没有这一项".to_string());
            };
            if fetch_progress().map(|(running, _, _)| running) == Some(index) {
                fs::write(FETCH_STOP, "1").map_err(|e| format!("write stop: {e}"))?;
            } else {
                fs::write(marker(&entry.dest, ".paused"), "1")
                    .map_err(|e| format!("write pause: {e}"))?;
            }
            Ok(())
        }
        vela_app::FetchCmd::Drop(index) => {
            let mut entries = read_queue();
            if index >= entries.len() {
                return Err("队列里没有这一项".to_string());
            }
            let entry = entries.remove(index);
            let _ = fs::remove_file(vela_host::fetch::FetchPlan::part_path(Path::new(
                &entry.dest,
            )));
            let _ = fs::remove_file(marker(&entry.dest, ".paused"));
            let _ = fs::remove_file(marker(&entry.dest, ".error"));
            let _ = fs::remove_file(marker(&entry.dest, ".size"));
            write_queue(&entries)
        }
    }
}

/// `(index, have, total)` while a worker is running; `None` when none is.
pub fn fetch_progress() -> Option<(usize, u64, u64)> {
    let text = fs::read_to_string(FETCH_PROGRESS).ok()?;
    let mut parts = text.split_whitespace();
    Some((
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    ))
}

/// `(index, code, message, verified)`, reported once: the file is consumed.
pub fn fetch_status() -> Option<(usize, i32, String, bool)> {
    let text = fs::read_to_string(FETCH_STATUS).ok()?;
    let _ = fs::remove_file(FETCH_STATUS);
    let mut parts = text.splitn(4, ' ');
    let index = parts.next()?.parse().ok()?;
    let code = parts.next()?.parse().ok()?;
    let message = parts.next().unwrap_or("").to_string();
    let verified = parts.next().map(|v| v == "1").unwrap_or(false);
    Some((index, code, message, verified))
}

fn has_curl() -> bool {
    ["/system/bin/curl", "/usr/bin/curl", "/bin/curl"]
        .iter()
        .any(|p| Path::new(p).exists())
}

/// Worker process: one download. Progress and the outcome go to files the UI
/// polls, and the `.part` file is what a pause leaves behind.
pub fn run_fetch_worker(index: usize) -> Result<(), String> {
    use vela_host::fetch::{FetchOutcome, FetchPlan, Verified};

    let entries = read_queue();
    let Some(entry) = entries.get(index) else {
        return Err("队列里没有这一项".to_string());
    };
    let dest = Path::new(&entry.dest);
    let part = FetchPlan::part_path(dest);
    let have = fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    let total = vela_host::http::total_size(&entry.url).unwrap_or(0);
    if total > 0 {
        let _ = fs::write(marker(&entry.dest, ".size"), total.to_string());
    }
    let plan = FetchPlan::new(
        &entry.url,
        if total > 0 { Some(total) } else { None },
        if entry.sha256.is_empty() {
            None
        } else {
            Some(entry.sha256.as_str())
        },
        have,
    );

    let curl = has_curl();
    if entry.url.starts_with("https://") && !curl {
        let msg = "这台 recovery 没有 curl，https 不可用；只能用 http 链接".to_string();
        let _ = fs::write(marker(&entry.dest, ".error"), &msg);
        let _ = fs::write(FETCH_STATUS, format!("{index} 1 {msg} 0\n"));
        return Err(msg);
    }

    let _ = fs::remove_file(FETCH_STOP);
    let mut progress = |written: u64, total: Option<u64>| {
        let _ = fs::write(
            FETCH_PROGRESS,
            format!("{index} {written} {}\n", total.unwrap_or(0)),
        );
    };
    let mut stop = || fs::metadata(FETCH_STOP).is_ok();
    let outcome = if curl {
        vela_host::fetch::fetch_stream(
            &plan,
            dest,
            &vela_host::http::CurlStream,
            &mut progress,
            &mut stop,
        )
    } else {
        vela_host::fetch::fetch_stream(
            &plan,
            dest,
            &vela_host::http::HttpTransport,
            &mut progress,
            &mut stop,
        )
    };
    let _ = fs::remove_file(FETCH_PROGRESS);
    let _ = fs::remove_file(FETCH_STOP);

    match outcome {
        Ok(FetchOutcome::Stopped { .. }) => {
            let _ = fs::write(marker(&entry.dest, ".paused"), "1");
            let _ = fs::write(FETCH_STATUS, format!("{index} 2 paused 0\n"));
            Ok(())
        }
        Ok(FetchOutcome::Verified(Verified::Ok { sha256, .. })) => {
            let _ = fs::write(marker(&entry.dest, ".verified"), &sha256);
            let _ = fs::remove_file(marker(&entry.dest, ".paused"));
            let _ = fs::remove_file(marker(&entry.dest, ".error"));
            let verified = !entry.sha256.is_empty() && entry.sha256.eq_ignore_ascii_case(&sha256);
            let _ = fs::write(
                FETCH_STATUS,
                format!("{index} 0 ok {}\n", if verified { 1 } else { 0 }),
            );
            Ok(())
        }
        Ok(FetchOutcome::Verified(other)) => {
            let msg = match other {
                Verified::HashMismatch { want, got } => {
                    format!("sha256 不符：要 {want}，实际 {got}")
                }
                Verified::Short { want, got } => {
                    format!("大小不符：要 {want} 字节，实际 {got}")
                }
                Verified::Ok { .. } => String::new(),
            };
            let msg = one_line(&msg);
            let _ = fs::write(marker(&entry.dest, ".error"), &msg);
            let _ = fs::write(FETCH_STATUS, format!("{index} 1 {msg} 0\n"));
            Err(msg)
        }
        Err(e) => {
            let msg = one_line(&e.to_string());
            let _ = fs::write(marker(&entry.dest, ".error"), &msg);
            let _ = fs::write(FETCH_STATUS, format!("{index} 1 {msg} 0\n"));
            Err(msg)
        }
    }
}

/// Spawn the download worker detached, with output going to fetch.log.
pub fn spawn_fetch_worker(index: usize) -> Result<(), String> {
    let logs = Path::new("/data/vela/logs");
    fs::create_dir_all(logs).map_err(|e| format!("create logs: {e}"))?;
    let _ = fs::remove_file(FETCH_STATUS);
    let log = fs::OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .open(logs.join("fetch.log"))
        .map_err(|e| format!("open fetch.log: {e}"))?;
    let err = log.try_clone().map_err(|e| e.to_string())?;
    let exe = std::env::current_exe().map_err(|e| format!("current exe: {e}"))?;
    let mut command = if Path::new("/system/bin/setsid").exists() {
        let mut command = std::process::Command::new("/system/bin/setsid");
        command
            .arg(exe)
            .arg("--fetch-worker")
            .arg(index.to_string());
        command
    } else {
        let mut command = std::process::Command::new(exe);
        command.arg("--fetch-worker").arg(index.to_string());
        command
    };
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::from(log))
        .stderr(std::process::Stdio::from(err))
        .spawn()
        .map_err(|e| format!("spawn fetch worker: {e}"))?;
    Ok(())
}

/// Worker process: run the apply, keep progress/status files current.
pub fn run_apply_worker(path: &str) -> Result<(), String> {
    let total = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let counter = Arc::new(AtomicU64::new(0));
    let stop = Arc::new(AtomicBool::new(false));
    let progress_counter = Arc::clone(&counter);
    let progress_stop = Arc::clone(&stop);
    let progress = std::thread::spawn(move || {
        while !progress_stop.load(Ordering::Relaxed) {
            let written = progress_counter.load(Ordering::Relaxed);
            let _ = fs::write(
                "/data/vela/logs/apply.progress",
                format!("{written} {total}\n"),
            );
            std::thread::sleep(Duration::from_millis(200));
        }
        let written = progress_counter.load(Ordering::Relaxed);
        let _ = fs::write(
            "/data/vela/logs/apply.progress",
            format!("{written} {total}\n"),
        );
    });
    let layout = super_layout();
    let result = apply_package(
        path,
        &device_spec(),
        layout.as_ref(),
        Some(Arc::clone(&counter)),
    );
    stop.store(true, Ordering::Relaxed);
    let _ = progress.join();
    let code = if result.is_ok() { "0" } else { "1" };
    let _ = fs::write("/data/vela/logs/apply.status", format!("{code}\n"));
    match result {
        Ok(line) => {
            eprintln!("apply ok: {line}");
            Ok(())
        }
        Err(e) => {
            eprintln!("apply failed: {e}");
            Err(e)
        }
    }
}

/// Spawn the worker detached, with stdout/stderr going to apply.log.
pub fn spawn_apply_worker(path: &str) -> Result<(), String> {
    spawn_worker("--apply-worker", path)
}

fn spawn_worker(flag: &str, path: &str) -> Result<(), String> {
    let logs = Path::new("/data/vela/logs");
    fs::create_dir_all(logs).map_err(|e| format!("create logs: {e}"))?;
    let _ = fs::remove_file(logs.join("apply.status"));
    let _ = fs::remove_file(logs.join("apply.progress"));
    let log = fs::OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .open(logs.join("apply.log"))
        .map_err(|e| format!("open apply.log: {e}"))?;
    let err = log.try_clone().map_err(|e| e.to_string())?;
    let exe = std::env::current_exe().map_err(|e| format!("current exe: {e}"))?;
    let mut command = if Path::new("/system/bin/setsid").exists() {
        let mut command = std::process::Command::new("/system/bin/setsid");
        command.arg(exe).arg(flag).arg(path);
        command
    } else {
        let mut command = std::process::Command::new(exe);
        command.arg(flag).arg(path);
        command
    };
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::from(log))
        .stderr(std::process::Stdio::from(err))
        .spawn()
        .map_err(|e| format!("spawn apply worker: {e}"))?;
    Ok(())
}

pub fn apply_status() -> Option<i32> {
    fs::read_to_string("/data/vela/logs/apply.status")
        .ok()
        .and_then(|text| text.trim().parse().ok())
}

pub fn apply_progress() -> Option<(u64, u64)> {
    let text = fs::read_to_string("/data/vela/logs/apply.progress").ok()?;
    let mut parts = text.split_whitespace();
    let written = parts.next()?.parse().ok()?;
    let total = parts.next()?.parse().ok()?;
    Some((written, total))
}

pub fn dsu_install_code() -> Option<i32> {
    fs::read_to_string("/data/vela/logs/dsu-install.status")
        .ok()
        .and_then(|text| text.trim().parse().ok())
}

/// Shells a recovery may ship, in the order the terminal tries them.
const SHELLS: &[&str] = &[
    "/sbin/busybox",
    "/system/bin/sh",
    "/sbin/sh",
    "/system/bin/toybox",
];

/// The shell the terminal runs commands with, if this recovery has one.
pub fn shell_path() -> Option<&'static str> {
    SHELLS.iter().copied().find(|p| Path::new(p).exists())
}

static SHELL_BUSY: AtomicBool = AtomicBool::new(false);
static SHELL_OUT: Mutex<Option<Result<Vec<String>, String>>> = Mutex::new(None);

/// Run one command in the background so a slow one cannot freeze the screen.
pub fn spawn_shell(command: &str) -> Result<(), String> {
    // the app checks too; this is the check that cannot be skipped
    vela_host::term::check_read_only(command)?;
    if SHELL_BUSY.swap(true, Ordering::SeqCst) {
        return Err("a command is still running".to_string());
    }
    let Some(shell) = shell_path() else {
        SHELL_BUSY.store(false, Ordering::SeqCst);
        return Err("no shell in this recovery".to_string());
    };
    let line = command.to_string();
    std::thread::spawn(move || {
        let mut cmd = std::process::Command::new(shell);
        if shell.ends_with("busybox") {
            cmd.arg("sh");
        }
        cmd.arg("-c").arg(&line);
        let result = match cmd.output() {
            Ok(out) => {
                let mut text = String::from_utf8_lossy(&out.stdout).to_string();
                let err = String::from_utf8_lossy(&out.stderr);
                if !err.trim().is_empty() {
                    text.push_str(&err);
                }
                Ok(shell_lines(&text))
            }
            Err(e) => Err(format!("spawn {shell}: {e}")),
        };
        if let Ok(mut slot) = SHELL_OUT.lock() {
            *slot = Some(result);
        }
        SHELL_BUSY.store(false, Ordering::SeqCst);
    });
    Ok(())
}

/// Take the output of a command that has finished, if one has.
pub fn poll_shell() -> Option<Result<Vec<String>, String>> {
    SHELL_OUT.lock().ok().and_then(|mut slot| slot.take())
}

fn shell_lines(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = text
        .lines()
        .map(|line| line.trim_end_matches('\r').chars().take(160).collect())
        .collect();
    if lines.len() > 200 {
        lines = lines.split_off(lines.len() - 200);
    }
    lines
}

/// Checkers a recovery may ship, per filesystem.
const FSCK_BINS: &[(&str, &[&str])] = &[
    (
        "ext4",
        &["/sbin/e2fsck", "/system/bin/e2fsck", "/vendor/bin/e2fsck"],
    ),
    (
        "f2fs",
        &[
            "/sbin/fsck.f2fs",
            "/system/bin/fsck.f2fs",
            "/vendor/bin/fsck.f2fs",
        ],
    ),
];

/// Filesystems Vela can check: what the block devices carry, and which of them
/// are mounted right now. Reads headers only; nothing is opened for writing.
pub fn fsck_targets() -> Vec<FsckTarget> {
    let mounted = mounted_devices();
    let mut out: Vec<FsckTarget> = Vec::new();
    for dir in ["/dev/block/by-name", "/dev/block/mapper"] {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if is_whole_disk(&name) || out.iter().any(|t| t.name == name) {
                continue;
            }
            let path = entry.path();
            let Some(kind) = block_fs(&path) else {
                continue;
            };
            let base = fs::read_link(&path)
                .ok()
                .and_then(|t| t.file_name().map(|s| s.to_string_lossy().into_owned()))
                .unwrap_or_else(|| name.clone());
            let size = fs::read_to_string(format!("/sys/class/block/{base}/size"))
                .ok()
                .and_then(|text| text.trim().parse::<u64>().ok())
                .map(|sectors| sectors.saturating_mul(512))
                .unwrap_or(0);
            let device = path.to_string_lossy().into_owned();
            out.push(FsckTarget {
                mounted: mounted.contains(&base) || mounted.contains(&device),
                name,
                device,
                fs: kind.to_string(),
                size,
            });
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

fn block_fs(path: &Path) -> Option<&'static str> {
    let mut file = fs::File::open(path).ok()?;
    let mut head = [0u8; 4096];
    let n = file.read(&mut head).ok()?;
    match detect(&head[..n]) {
        Format::Ext4 => Some("ext4"),
        Format::F2fs => Some("f2fs"),
        _ => None,
    }
}

fn mounted_devices() -> std::collections::BTreeSet<String> {
    let mut out = std::collections::BTreeSet::new();
    let Ok(text) = fs::read_to_string("/proc/mounts") else {
        return out;
    };
    for line in text.lines() {
        let Some(device) = line.split_whitespace().next() else {
            continue;
        };
        if let Some(base) = device.rsplit('/').next() {
            out.insert(base.to_string());
        }
        out.insert(device.to_string());
    }
    out
}

static FSCK_BUSY: AtomicBool = AtomicBool::new(false);
static FSCK_OUT: Mutex<Option<Result<(i32, Vec<String>), String>>> = Mutex::new(None);

/// Run one filesystem check in the background. `repair` writes to the disk;
/// without it the checker only reads. A mounted filesystem is always refused.
pub fn spawn_fsck(device: &str, fs: &str, repair: bool) -> Result<(), String> {
    if !device.starts_with("/dev/block/") || device.contains("..") {
        return Err(format!("refusing {device}: not a block device path"));
    }
    if FSCK_BUSY.swap(true, Ordering::SeqCst) {
        return Err("a check is still running".to_string());
    }
    let refuse = |why: String| {
        FSCK_BUSY.store(false, Ordering::SeqCst);
        Err(why)
    };
    let Some((_, bins)) = FSCK_BINS.iter().find(|(kind, _)| *kind == fs) else {
        return refuse(format!("no checker for {fs}"));
    };
    let Some(bin) = bins.iter().copied().find(|p| Path::new(p).exists()) else {
        return refuse(format!("this recovery ships no {fs} checker"));
    };
    let mounted = mounted_devices();
    let base = device.rsplit('/').next().unwrap_or(device).to_string();
    if mounted.contains(base.as_str()) || mounted.contains(device) {
        return refuse(format!("{device} is mounted"));
    }
    let args: Vec<String> = match (fs, repair) {
        ("ext4", false) => vec!["-fn".to_string(), device.to_string()],
        ("ext4", true) => vec!["-fy".to_string(), device.to_string()],
        ("f2fs", false) => vec!["-n".to_string(), device.to_string()],
        (_, true) => vec!["-f".to_string(), "-a".to_string(), device.to_string()],
        (_, false) => vec!["-n".to_string(), device.to_string()],
    };
    std::thread::spawn(move || {
        let result = match std::process::Command::new(bin).args(&args).output() {
            Ok(out) => {
                let mut text = String::from_utf8_lossy(&out.stdout).to_string();
                let err = String::from_utf8_lossy(&out.stderr);
                if !err.trim().is_empty() {
                    text.push_str(&err);
                }
                Ok((out.status.code().unwrap_or(-1), shell_lines(&text)))
            }
            Err(e) => Err(format!("spawn {bin}: {e}")),
        };
        if repair {
            if let Ok((0, _)) = &result {
                ledger_note("fsck_repair", "tool", &base, None, "", false);
            }
        }
        if let Ok(mut slot) = FSCK_OUT.lock() {
            *slot = Some(result);
        }
        FSCK_BUSY.store(false, Ordering::SeqCst);
    });
    Ok(())
}

/// Take the result of a check that has finished, if one has.
pub fn poll_fsck() -> Option<Result<(i32, Vec<String>), String>> {
    FSCK_OUT.lock().ok().and_then(|mut slot| slot.take())
}

const BACKUP_DIR: &str = "/data/vela/backup";
/// Room left in `/data` so a dump never fills the partition it lands in.
const BACKUP_RESERVE: u64 = 64 * 1024 * 1024;
const BACKUP_CHUNK: usize = 1024 * 1024;

/// Partitions that could be dumped, with what would get in the way.
pub fn backup_parts() -> Vec<BackupPart> {
    let dev = device_spec();
    let free = data_space().map(|(_, free)| free).unwrap_or(0);
    let mounted = mounted_devices();
    let mut out = Vec::new();
    for part in &dev.partitions {
        let device = if part.logical {
            format!("/dev/block/mapper/{}", part.name)
        } else {
            format!("/dev/block/by-name/{}", part.name)
        };
        if !Path::new(&device).exists() {
            continue;
        }
        let base = device.rsplit('/').next().unwrap_or(&device).to_string();
        out.push(BackupPart {
            name: part.name.clone(),
            device,
            size: part.size,
            logical: part.logical,
            mounted: mounted.contains(&base),
            fits: part.size.saturating_add(BACKUP_RESERVE) <= free,
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// Images already in the backup folder, named `<part>.img`.
pub fn backup_files() -> Vec<BackupFile> {
    let Ok(entries) = fs::read_dir(BACKUP_DIR) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(part) = name.strip_suffix(".img").map(str::to_string) else {
            continue;
        };
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() || meta.len() == 0 {
            continue;
        }
        let path = entry.path();
        out.push(BackupFile {
            verified: path.with_extension("sha256").exists(),
            name,
            part,
            path: path.to_string_lossy().into_owned(),
            size: meta.len(),
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

static BACKUP_BUSY: AtomicBool = AtomicBool::new(false);
static BACKUP_OUT: Mutex<Option<Result<Vec<String>, String>>> = Mutex::new(None);
static BACKUP_DONE: AtomicU64 = AtomicU64::new(0);
static BACKUP_TOTAL: AtomicU64 = AtomicU64::new(0);

/// Bytes written so far, once a job has a size to report against.
pub fn backup_progress() -> Option<(u64, u64)> {
    let total = BACKUP_TOTAL.load(Ordering::Relaxed);
    (total > 0).then(|| (BACKUP_DONE.load(Ordering::Relaxed), total))
}

/// Take the result of a dump or restore that has finished.
pub fn poll_backup() -> Option<Result<Vec<String>, String>> {
    BACKUP_OUT.lock().ok().and_then(|mut slot| slot.take())
}

fn backup_name_ok(part: &str) -> Result<(), String> {
    let ok = !part.is_empty()
        && part.len() <= 64
        && part
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'));
    if ok {
        Ok(())
    } else {
        Err(format!("refusing partition name '{part}'"))
    }
}

fn backup_finish(result: Result<Vec<String>, String>) {
    if let Ok(mut slot) = BACKUP_OUT.lock() {
        *slot = Some(result);
    }
    BACKUP_BUSY.store(false, Ordering::SeqCst);
}

/// Copy one partition into `<part>.img` plus a `.sha256` sidecar.
pub fn spawn_backup(part: &str, device: &str) -> Result<(), String> {
    backup_name_ok(part)?;
    if !device.starts_with("/dev/block/") || device.contains("..") {
        return Err(format!("refusing {device}: not a block device path"));
    }
    if BACKUP_BUSY.swap(true, Ordering::SeqCst) {
        return Err("a backup is still running".to_string());
    }
    let (part, device) = (part.to_string(), device.to_string());
    std::thread::spawn(move || backup_finish(dump(&part, &device)));
    Ok(())
}

/// Write `<part>.img` back over the partition it was taken from.
pub fn spawn_restore(part: &str, path: &str) -> Result<(), String> {
    backup_name_ok(part)?;
    if !path.starts_with(BACKUP_DIR) || path.contains("..") {
        return Err(format!("refusing {path}: not a backup image"));
    }
    if BACKUP_BUSY.swap(true, Ordering::SeqCst) {
        return Err("a backup is still running".to_string());
    }
    let (part, path) = (part.to_string(), path.to_string());
    std::thread::spawn(move || backup_finish(restore(&part, &path)));
    Ok(())
}

fn dump(part: &str, device: &str) -> Result<Vec<String>, String> {
    use std::io::Write;

    let mut src = fs::File::open(device).map_err(|e| format!("open {device}: {e}"))?;
    let size = src
        .seek(SeekFrom::End(0))
        .map_err(|e| format!("size of {device}: {e}"))?;
    src.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    if size == 0 {
        return Err(format!("{device} reports no size"));
    }
    if mounted_devices().contains(device.rsplit('/').next().unwrap_or(device)) {
        return Err(format!("{device} is mounted"));
    }
    let free = data_space().map(|(_, free)| free).unwrap_or(0);
    if size.saturating_add(BACKUP_RESERVE) > free {
        return Err(format!(
            "{part} needs {} bytes, /data has {free} free",
            size.saturating_add(BACKUP_RESERVE)
        ));
    }

    fs::create_dir_all(BACKUP_DIR).map_err(|e| format!("create {BACKUP_DIR}: {e}"))?;
    let out_path = Path::new(BACKUP_DIR).join(format!("{part}.img"));
    let tmp = out_path.with_extension("img.part");
    let mut out = fs::File::create(&tmp).map_err(|e| format!("create {}: {e}", tmp.display()))?;

    BACKUP_TOTAL.store(size, Ordering::SeqCst);
    BACKUP_DONE.store(0, Ordering::SeqCst);
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; BACKUP_CHUNK];
    let mut done = 0u64;
    while done < size {
        let want = buf.len().min((size - done) as usize);
        let n = src
            .read(&mut buf[..want])
            .map_err(|e| format!("read {device}: {e}"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        out.write_all(&buf[..n])
            .map_err(|e| format!("write {}: {e}", tmp.display()))?;
        done += n as u64;
        BACKUP_DONE.store(done, Ordering::Relaxed);
    }
    out.sync_all().map_err(|e| format!("sync {}: {e}", tmp.display()))?;
    if done != size {
        return Err(format!("{device} gave {done} bytes, expected {size}"));
    }

    let sha = hasher.finish_hex();
    let sidecar = out_path.with_extension("sha256");
    fs::write(&sidecar, format!("{sha}  {part}.img\n"))
        .map_err(|e| format!("write {}: {e}", sidecar.display()))?;
    fs::rename(&tmp, &out_path).map_err(|e| format!("rename into {}: {e}", out_path.display()))?;

    Ok(vec![
        format!("{part} → {}", out_path.display()),
        format!("{done} bytes"),
        format!("sha256 {sha}"),
    ])
}

fn restore(part: &str, path: &str) -> Result<Vec<String>, String> {
    use std::io::Write;

    let device = if Path::new(&format!("/dev/block/mapper/{part}")).exists() {
        format!("/dev/block/mapper/{part}")
    } else {
        format!("/dev/block/by-name/{part}")
    };
    if !Path::new(&device).exists() {
        return Err(format!("{device} is not on this device"));
    }
    if mounted_devices().contains(device.rsplit('/').next().unwrap_or(&device)) {
        return Err(format!("{device} is mounted"));
    }
    let sidecar = Path::new(path).with_extension("sha256");
    let want = fs::read_to_string(&sidecar)
        .map_err(|e| format!("no checksum to verify against ({}): {e}", sidecar.display()))?;
    let want = want
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();

    let meta = fs::metadata(path).map_err(|e| format!("{path}: {e}"))?;
    let mut src = fs::File::open(path).map_err(|e| format!("open {path}: {e}"))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; BACKUP_CHUNK];
    loop {
        let n = src.read(&mut buf).map_err(|e| format!("read {path}: {e}"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let got = hasher.finish_hex();
    if got != want {
        return Err(format!("sha256 mismatch: image {got}, sidecar {want}"));
    }

    let mut dst = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&device)
        .map_err(|e| format!("open {device}: {e}"))?;
    let room = dst
        .seek(SeekFrom::End(0))
        .map_err(|e| format!("size of {device}: {e}"))?;
    if meta.len() > room {
        return Err(format!(
            "image is {} bytes, {device} holds {room}",
            meta.len()
        ));
    }
    dst.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    src.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;

    BACKUP_TOTAL.store(meta.len(), Ordering::SeqCst);
    BACKUP_DONE.store(0, Ordering::SeqCst);
    let mut written = 0u64;
    loop {
        let n = src.read(&mut buf).map_err(|e| format!("read {path}: {e}"))?;
        if n == 0 {
            break;
        }
        dst.write_all(&buf[..n])
            .map_err(|e| format!("write {device}: {e}"))?;
        written += n as u64;
        BACKUP_DONE.store(written, Ordering::Relaxed);
    }
    dst.sync_all().map_err(|e| format!("sync {device}: {e}"))?;
    ledger_note("restore", "backup", part, Some(written), &got, false);

    Ok(vec![
        format!("{path} → {device}"),
        format!("{written} bytes written"),
        format!("sha256 verified before writing: {got}"),
    ])
}

pub fn execute(cmd: SystemCmd) -> Result<(), String> {
    match cmd {
        SystemCmd::DsuEnableOnce => run_as_root("/system/bin/gsi_tool enable -s"),
        SystemCmd::DsuDisable => run_as_root("/system/bin/gsi_tool disable"),
        SystemCmd::BootStock => {
            run_as_root("/system/bin/gsi_tool disable")?;
            reboot_now()
        }
        SystemCmd::DsuWipe => {
            run_as_root("/system/bin/gsi_tool wipe")?;
            ledger_note("dsu_wipe", "dsu", "dsu", None, "", false);
            Ok(())
        }
        SystemCmd::DsuInstall(path) => install_dsu(&path),
        SystemCmd::ApplyPackage(path) => spawn_apply_worker(&path),
        SystemCmd::ApplyRecipe(path) => spawn_recipe_worker(&path),
        SystemCmd::SetTimezone(zone) => write_timezone(&zone),
        SystemCmd::DsuBootOnce => {
            run_as_root("/system/bin/gsi_tool enable -s")?;
            reboot_now()
        }
        SystemCmd::Reboot => reboot_now(),
    }
}

/// Read-only directory listing for the file browser: directories first, then
/// files by name. Symlinks are reported as plain files, never followed.
pub fn list_dir(path: &str) -> Result<(String, Vec<FileEntry>), String> {
    let mut entries = Vec::new();
    let dir = fs::read_dir(path).map_err(|e| format!("{path}: {e}"))?;
    for entry in dir.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name == "." || name == ".." {
            continue;
        }
        let kind = entry.file_type().ok();
        let is_dir = kind.map(|k| k.is_dir()).unwrap_or(false);
        let size = if is_dir {
            0
        } else {
            entry.metadata().map(|m| m.len()).unwrap_or(0)
        };
        entries.push(FileEntry {
            name,
            dir: is_dir,
            size,
        });
    }
    entries.sort_by(|a, b| {
        b.dir
            .cmp(&a.dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    entries.truncate(200);
    Ok((path.to_string(), entries))
}

/// The first GSI-looking file in the install folder.
pub fn find_dsu_candidate(dir: &str) -> Option<(String, String)> {    let entries = fs::read_dir(dir).ok()?;
    let mut gz = None;
    let mut raw = None;
    for entry in entries.flatten() {
        if !entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        let lower = name.to_ascii_lowercase();
        let path = entry.path().to_string_lossy().to_string();
        if lower.ends_with(".img.gz") && gz.is_none() {
            gz = Some((name, path));
        } else if lower.ends_with(".img") && raw.is_none() {
            raw = Some((name, path));
        }
    }
    gz.or(raw)
}

fn install_dsu(path: &str) -> Result<(), String> {
    let mut file = fs::File::open(path).map_err(|e| format!("open {path}: {e}"))?;
    let mut magic = [0u8; 4];
    file.read_exact(&mut magic)
        .map_err(|e| format!("read {path}: {e}"))?;
    let gz = magic[..2] == [0x1f, 0x8b];
    let size = file.metadata().map_err(|e| e.to_string())?.len();
    let raw_size = if gz {
        file.seek(SeekFrom::End(-4)).map_err(|e| e.to_string())?;
        let mut tail = [0u8; 4];
        file.read_exact(&mut tail).map_err(|e| e.to_string())?;
        u32::from_le_bytes(tail) as u64
    } else {
        size
    };
    if raw_size < 512 * 1024 * 1024 {
        return Err(format!(
            "image looks too small ({raw_size} bytes); refusing to install"
        ));
    }
    let status = std::process::Command::new("/system/bin/gsi_tool")
        .arg("status")
        .output()
        .or_else(|_| std::process::Command::new("gsi_tool").arg("status").output())
        .map_err(|e| format!("gsi_tool status: {e}"))?;
    let text = String::from_utf8_lossy(&status.stdout);
    if text.contains("installed") || text.contains("running") {
        return Err("a DSU guest already exists; wipe it first".to_string());
    }
    let free = data_space().map(|(_, free)| free).unwrap_or(0);
    const USERDATA: u64 = 8 * 1024 * 1024 * 1024;
    let need = raw_size.saturating_add(USERDATA).saturating_add(2 * 1024 * 1024 * 1024);
    if free < need {
        return Err(format!(
            "not enough space in /data: need {need} bytes, {free} free"
        ));
    }

    let log_dir = "/data/vela/logs";
    fs::create_dir_all(log_dir).map_err(|e| format!("create {log_dir}: {e}"))?;
    let _ = fs::remove_file(format!("{log_dir}/dsu-install.status"));
    let _ = fs::remove_file(format!("{log_dir}/dsu-install.log"));
    DSU_RAW.store(raw_size, Ordering::Relaxed);
    DSU_NOTED.store(false, Ordering::Relaxed);
    let quote = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
    let feed = if gz {
        format!("/system/bin/gzip -dc {}", quote(path))
    } else {
        format!("/system/bin/cat {}", quote(path))
    };
    let script = format!(
        "{} | /system/bin/gsi_tool install --no-reboot --gsi-size {} --userdata-size {} \
         > {}/dsu-install.log 2>&1; echo $? > {}/dsu-install.status",
        feed, raw_size, USERDATA, log_dir, log_dir
    );
    let mut command = if Path::new("/system/bin/setsid").exists() {
        let mut command = std::process::Command::new("/system/bin/setsid");
        command.args(["/system/bin/sh", "-c", &script]);
        command
    } else {
        let mut command = std::process::Command::new("/system/bin/sh");
        command.arg("-c").arg(&script);
        command
    };
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("spawn install: {e}"))?;
    Ok(())
}

fn run_as_root(line: &str) -> Result<(), String> {
    let output = std::process::Command::new("su")
        .arg("-c")
        .arg(line)
        .output()
        .or_else(|_| {
            std::process::Command::new("/system/bin/sh")
                .arg("-c")
                .arg(line)
                .output()
        })
        .map_err(|e| format!("spawn: {e}"))?;
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        let err = err.trim();
        return Err(if err.is_empty() {
            format!("gsi_tool exited with {}", output.status)
        } else {
            err.to_string()
        });
    }
    Ok(())
}

fn reboot_now() -> Result<(), String> {
    for (program, args) in [
        ("su", &["-c", "reboot"][..]),
        ("/system/bin/reboot", &[][..]),
    ] {
        if let Ok(out) = std::process::Command::new(program).args(args).output() {
            if out.status.success() {
                return Ok(());
            }
        }
    }
    // recovery is already root and may have no reboot binary. Android's libc
    // does not expose `reboot(2)`, so use the Linux syscall ABI directly.
    let rc = unsafe {
        libc::syscall(
            libc::SYS_reboot,
            libc::LINUX_REBOOT_MAGIC1,
            libc::LINUX_REBOOT_MAGIC2,
            libc::LINUX_REBOOT_CMD_RESTART,
            std::ptr::null::<libc::c_void>(),
        )
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(format!("reboot: {}", std::io::Error::last_os_error()))
    }
}

pub fn runtime() -> Runtime {
    let mut rt = sample(true);
    // Wi-Fi is driven by `wifi_probe` / `wifi_start`, not by the Android service
    rt.wifi = None;
    rt.kernel_log = read_kernel_log();
    rt
}

/// The values that can change while Vela is running. DSU state only changes on
/// install/wipe/reboot, so the 2-second refresh does not spawn `gsi_tool`.
pub fn runtime_quick() -> Runtime {
    sample(false)
}

fn sample(include_dsu: bool) -> Runtime {
    let cmdline = fs::read_to_string("/proc/cmdline").unwrap_or_default();
    let cmd = vela_host::probe::parse_cmdline(&cmdline);

    let mut rt = Runtime {
        codename: cmd.codename,
        slot: cmd.slot,
        ..Default::default()
    };
    rt.battery = read_first(&[
        "/sys/class/power_supply/battery/capacity",
        "/sys/class/power_supply/bms/capacity",
    ])
    .and_then(|s| vela_host::probe::parse_percent(&s));
    rt.temp_c = read_first(&[
        "/sys/class/power_supply/battery/temp",
        "/sys/class/power_supply/bms/temp",
    ])
    .and_then(|s| vela_host::probe::parse_tenths_c(&s));
    rt.charging = read_first(&[
        "/sys/class/power_supply/battery/status",
        "/sys/class/power_supply/usb/online",
    ])
    .and_then(|s| vela_host::probe::parse_charging(&s));

    if let Some((total, free)) = data_space() {
        rt.storage_total = Some(total);
        rt.storage_free = Some(free);
    }
    if let Ok(mem) = fs::read_to_string("/proc/meminfo") {
        if let Some((total, available)) = vela_host::probe::parse_meminfo(&mem) {
            rt.ram_total = Some(total);
            rt.ram_used = Some(total.saturating_sub(available));
        }
    }
    if let Ok(uptime) = fs::read_to_string("/proc/uptime") {
        rt.uptime = vela_host::probe::parse_uptime(&uptime);
    }
    let (time, zone) = read_clock();
    rt.time = time;
    rt.timezone = zone;
    rt.adb_running = read_prop("init.svc.adbd").map(|value| value == "running");
    rt.usb_config = read_prop("sys.usb.config")
        .or_else(|| read_prop("sys.usb.state"))
        .filter(|value| !value.is_empty() && value != "none");
    rt.data_mounted = Some(Path::new("/data/property").exists());
    rt.shell = shell_path().map(str::to_string);
    if include_dsu {
        rt.dsu = gsi_status();
    }
    rt
}

fn read_prop(name: &str) -> Option<String> {
    for program in ["/system/bin/getprop", "/sbin/getprop", "getprop"] {
        if let Ok(out) = std::process::Command::new(program).arg(name).output() {
            if out.status.success() {
                let value = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !value.is_empty() {
                    return Some(value);
                }
            }
        }
    }
    None
}

/// The last lines of the kernel log, read when the page asks for them: a
/// periodic refresh would spawn a process every couple of seconds for nothing.
pub fn kernel_log() -> Vec<String> {
    read_kernel_log().unwrap_or_default()
}

fn read_kernel_log() -> Option<Vec<String>> {
    for program in ["/system/bin/dmesg", "/sbin/dmesg", "dmesg"] {
        if let Ok(out) = std::process::Command::new(program).output() {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout);
                let mut lines: Vec<String> = text
                    .lines()
                    .filter(|line| !line.trim().is_empty())
                    .map(|line| line.to_string())
                    .collect();
                if lines.len() > 24 {
                    lines = lines.split_off(lines.len() - 24);
                }
                return Some(lines);
            }
        }
    }
    None
}

/// The clock plus the zone that produced it. `/metadata` survives both the
/// recovery session and reboots, and unlike Android's userdata it is readable
/// here, so it is where Vela keeps the user's choice.
fn read_clock() -> (Option<String>, Option<String>) {
    let stored = read_timezone();
    let tz = stored.clone().filter(|s| tz_source_present(s));
    note_time(tz.as_deref());

    let mut time = None;
    for program in ["/system/bin/date", "/sbin/date", "date"] {
        let mut command = std::process::Command::new(program);
        command.arg("+%H:%M");
        if let Some(tz) = tz.as_deref() {
            command.env("TZ", tz);
        }
        if let Ok(out) = command.output() {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout);
                let value = text.trim();
                if value.len() == 5 && value.as_bytes().get(2) == Some(&b':') {
                    time = Some(value.to_string());
                    break;
                }
            }
        }
    }
    let time = time.or_else(|| {
        let raw = fs::read_to_string("/sys/class/rtc/rtc0/time").ok()?;
        let value = raw.trim().to_string();
        (value.len() >= 5).then(|| value[..5].to_string())
    });
    (time, stored)
}

fn read_timezone() -> Option<String> {
    static TRIED_MOUNT: AtomicBool = AtomicBool::new(false);
    if let Some(tz) = read_zone_file() {
        return Some(tz);
    }
    if !TRIED_MOUNT.swap(true, Ordering::Relaxed) && ensure_metadata() {
        if let Some(tz) = read_zone_file() {
            return Some(tz);
        }
    }
    read_prop("persist.sys.timezone")
        .or_else(|| read_persistent_prop("persist.sys.timezone"))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn read_zone_file() -> Option<String> {
    let text = fs::read_to_string("/metadata/vela/timezone").ok()?;
    let zone = text.trim().to_string();
    (!zone.is_empty()).then_some(zone)
}

fn ensure_metadata() -> bool {
    if fs::create_dir_all("/metadata/vela").is_ok() {
        return true;
    }
    for dev in [
        "/dev/block/by-name/metadata",
        "/dev/block/bootdevice/by-name/metadata",
    ] {
        if !Path::new(dev).exists() {
            continue;
        }
        let (Ok(src), Ok(tgt), Ok(kind)) = (
            CString::new(dev),
            CString::new("/metadata"),
            CString::new("ext4"),
        ) else {
            continue;
        };
        let rc = unsafe {
            libc::mount(
                src.as_ptr(),
                tgt.as_ptr(),
                kind.as_ptr(),
                0,
                std::ptr::null(),
            )
        };
        if rc == 0 && fs::create_dir_all("/metadata/vela").is_ok() {
            return true;
        }
    }
    false
}

pub fn write_timezone(zone: &str) -> Result<(), String> {
    let valid = !zone.is_empty()
        && zone.len() <= 64
        && zone
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'_' | b'-' | b'+'));
    if !valid {
        return Err("invalid time zone".to_string());
    }
    if !ensure_metadata() {
        return Err("/metadata is not writable".to_string());
    }
    fs::write("/metadata/vela/timezone", format!("{zone}\n"))
        .map_err(|e| format!("write timezone: {e}"))
}

/// This recovery ships the packed `tzdata` index instead of one file per zone;
/// bionic resolves `TZ` against it, so the index alone is enough.
fn tz_source_present(tz: &str) -> bool {
    Path::new("/system/usr/share/zoneinfo/tzdata").exists()
        || Path::new("/apex/com.android.tzdata/etc/tz/tzdata").exists()
        || Path::new("/system/usr/share/zoneinfo").join(tz).exists()
        || Path::new("/apex/com.android.tzdata/etc/tz").join(tz).exists()
}

/// Android 14 keeps every persisted property in one protobuf file. Entry is
/// `field 1 { field 1: name, field 2: value }`; read the one we need without
/// depending on init having loaded it.
fn read_persistent_prop(name: &str) -> Option<String> {
    let data = fs::read("/data/property/persistent_properties").ok()?;
    vela_host::probe::parse_persistent_props(&data, name)
}

/// One line in `/data/vela/logs/time-probe.log` is enough to explain a wrong
/// clock next time, and the file is skipped when /data is still encrypted.
fn note_time(tz: Option<&str>) {
    static STATE: AtomicU64 = AtomicU64::new(0);
    let want = if tz.is_some() { 2 } else { 1 };
    if STATE.load(Ordering::Relaxed) >= want {
        return;
    }
    STATE.store(want, Ordering::Relaxed);

    let local = std::process::Command::new("/system/bin/date")
        .arg("+%H:%M")
        .env("TZ", tz.unwrap_or("UTC"))
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    let utc = std::process::Command::new("/system/bin/date")
        .arg("-u")
        .arg("+%H:%M")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    let _ = fs::create_dir_all("/data/vela/logs");
    if let Ok(mut file) = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open("/data/vela/logs/time-probe.log")
    {
        use std::io::Write;
        let _ = writeln!(file, "tz={tz:?} local={local} utc={utc}");
    }
}

fn gsi_status() -> Option<vela_host::probe::GsiStatus> {
    let output = std::process::Command::new("/system/bin/gsi_tool")
        .arg("status")
        .output()
        .or_else(|_| {
            std::process::Command::new("gsi_tool")
                .arg("status")
                .output()
        })
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(vela_host::probe::parse_gsi_status(
        &String::from_utf8_lossy(&output.stdout),
    ))
}

fn read_first(paths: &[&str]) -> Option<String> {
    for path in paths {
        if let Ok(text) = fs::read_to_string(path) {
            if !text.trim().is_empty() {
                return Some(text);
            }
        }
    }
    None
}

fn data_space() -> Option<(u64, u64)> {
    let path = CString::new("/data").ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(path.as_ptr(), &mut st) } != 0 {
        return None;
    }
    let unit = st.f_frsize as u64;
    if unit == 0 {
        return None;
    }
    Some((
        (st.f_blocks as u64).saturating_mul(unit),
        (st.f_bavail as u64).saturating_mul(unit),
    ))
}

// ---- USB gadget ---------------------------------------------------------

/// What this phone's USB gadget can be asked for.
pub struct UsbInfo {
    /// Modes that can be requested, e.g. `none`, `adb`, `mtp,adb`.
    pub modes: Vec<String>,
    /// What the gadget is on right now.
    pub state: String,
    /// Whether init on this recovery knows an `adbd` service.
    pub adb_service: bool,
}

const USB_LEGACY: &str = "/sys/class/android_usb/android0";
const USB_CONFIGFS: &str = "/config/usb_gadget/g1";

fn set_prop(name: &str, value: &str) -> Result<(), String> {
    for program in ["/system/bin/setprop", "/sbin/setprop", "setprop"] {
        if let Ok(status) = std::process::Command::new(program)
            .arg(name)
            .arg(value)
            .status()
        {
            if status.success() {
                return Ok(());
            }
        }
    }
    Err(format!("no setprop on this recovery; cannot set {name}"))
}

/// Functions the gadget exposes, read from sysfs or configfs.
fn usb_functions() -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if let Ok(list) = fs::read_to_string(format!("{USB_LEGACY}/functions")) {
        for part in list.trim().split(',') {
            let part = part.trim();
            if !part.is_empty() && part != "none" {
                out.push(part.to_string());
            }
        }
    }
    if out.is_empty() {
        if let Ok(entries) = fs::read_dir(format!("{USB_CONFIGFS}/functions")) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                // `ffs.adb`, `mtp.0` → `adb`, `mtp`
                let base = name.split('.').next().unwrap_or(&name).to_string();
                let base = if base == "ffs" {
                    name.split('.').nth(1).unwrap_or("adb").to_string()
                } else {
                    base
                };
                if !out.contains(&base) {
                    out.push(base);
                }
            }
        }
    }
    out
}

/// Modes worth offering: charge-only, each single function, and the pairs that
/// make sense with ADB. Only what the gadget actually reports is offered.
pub fn usb_info() -> UsbInfo {
    let functions = usb_functions();
    let mut modes = vec!["none".to_string()];
    for f in &functions {
        if !modes.contains(f) {
            modes.push(f.clone());
        }
    }
    if functions.iter().any(|f| f == "adb") {
        for f in ["mtp", "ptp", "rndis"] {
            if functions.iter().any(|x| x == f) {
                modes.push(format!("{f},adb"));
            }
        }
    }
    let state = read_prop("sys.usb.state")
        .or_else(|| read_prop("sys.usb.config"))
        .unwrap_or_else(|| "none".to_string());
    UsbInfo {
        modes,
        state,
        adb_service: init_has_service("adbd"),
    }
}

/// Whether init on this recovery declares the named service.
fn init_has_service(name: &str) -> bool {
    for rc in ["/init.rc", "/system/etc/init/hw/init.rc", "/vendor/etc/init/hw/init.rc"] {
        if let Ok(text) = fs::read_to_string(rc) {
            if text.lines().any(|line| {
                let line = line.trim();
                line.starts_with("service ") && line.split_whitespace().nth(1) == Some(name)
            }) {
                return true;
            }
        }
    }
    // a recovery that only ships the binary still counts: starting it by path
    // is then the only way, and the switch reports which one it used
    ["/sbin", "/system/bin", "/vendor/bin", "/bin"]
        .iter()
        .any(|dir| Path::new(dir).join(name).exists())
}

static USB_BUSY: AtomicBool = AtomicBool::new(false);
static USB_OUT: Mutex<Option<Result<Vec<String>, String>>> = Mutex::new(None);

pub fn poll_usb() -> Option<Result<Vec<String>, String>> {
    USB_OUT.lock().ok().and_then(|mut slot| slot.take())
}

fn usb_finish(result: Result<Vec<String>, String>) {
    if let Ok(mut slot) = USB_OUT.lock() {
        *slot = Some(result);
    }
    USB_BUSY.store(false, Ordering::SeqCst);
}

/// Ask the gadget for `mode`, then check what it actually ended up on.
pub fn spawn_usb(mode: &str) -> Result<(), String> {
    if mode.is_empty()
        || mode.len() > 64
        || !mode
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b',' | b'_' | b'-'))
    {
        return Err(format!("refusing USB mode '{mode}'"));
    }
    if USB_BUSY.swap(true, Ordering::SeqCst) {
        return Err("a USB switch is still running".to_string());
    }
    let mode = mode.to_string();
    std::thread::spawn(move || usb_finish(switch_usb(&mode)));
    Ok(())
}

fn switch_usb(mode: &str) -> Result<Vec<String>, String> {
    let wants_adb = mode.split(',').any(|f| f == "adb");
    let mut lines = Vec::new();

    set_prop("sys.usb.config", mode)?;
    lines.push(format!("sys.usb.config = {mode}"));

    // init usually reacts to the property; when this recovery's init does not,
    // drive the legacy sysfs gadget directly
    if Path::new(USB_LEGACY).exists() {
        let _ = fs::write(format!("{USB_LEGACY}/functions"), mode);
        let _ = fs::write(format!("{USB_LEGACY}/enable"), "0");
        let _ = fs::write(format!("{USB_LEGACY}/enable"), "1");
        lines.push("sysfs gadget re-enabled".to_string());
    }

    if init_has_service("adbd") {
        let _ = set_prop("ctl.start", if wants_adb { "adbd" } else { "" });
        if !wants_adb {
            let _ = set_prop("ctl.stop", "adbd");
        }
        lines.push(format!(
            "adbd {}",
            if wants_adb { "start" } else { "stop" }
        ));
    } else if wants_adb {
        lines.push("no adbd service here; the cable will not show adb".to_string());
    }

    // the gadget needs a moment to re-enumerate before it reports the new state
    std::thread::sleep(Duration::from_millis(1500));

    let state = read_prop("sys.usb.state").unwrap_or_default();
    let adbd = read_prop("init.svc.adbd").unwrap_or_default();
    lines.push(format!("sys.usb.state = {state}"));
    lines.push(format!("init.svc.adbd = {adbd}"));

    if state != mode {
        return Err(format!(
            "asked for {mode}, the gadget reports '{}'",
            if state.is_empty() { "nothing".to_string() } else { state }
        ));
    }
    Ok(lines)
}

// ---- rollback pool ------------------------------------------------------

/// Everything in the backup folder that can be put back, with the checksum
/// that was recorded next to it.
pub fn rollback_pool() -> Vec<RollbackEntry> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(BACKUP_DIR) else {
        return out;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() || meta.len() == 0 {
            continue;
        }

        if name.ends_with(".bak") {
            // the writer leaves a sidecar saying where these bytes came from
            let Ok(text) = fs::read_to_string(path.with_extension("meta")) else {
                continue;
            };
            let mut disk = String::new();
            let mut offset = 0u64;
            let mut len = 0u64;
            let mut sha256 = String::new();
            for line in text.lines() {
                let Some((key, value)) = line.split_once('=') else {
                    continue;
                };
                match key.trim() {
                    "disk" => disk = value.trim().to_string(),
                    "offset" => offset = value.trim().parse().unwrap_or(0),
                    "len" => len = value.trim().parse().unwrap_or(0),
                    "sha256" => sha256 = value.trim().to_ascii_lowercase(),
                    _ => {}
                }
            }
            if disk.is_empty() || len == 0 || len != meta.len() {
                continue;
            }
            out.push(RollbackEntry {
                name,
                disk,
                offset,
                len,
                path: path.to_string_lossy().into_owned(),
                sha256,
                image: false,
            });
        } else if name.ends_with(".img") {
            let part = name.trim_end_matches(".img").to_string();
            let sha256 = fs::read_to_string(path.with_extension("sha256"))
                .ok()
                .and_then(|text| text.split_whitespace().next().map(str::to_ascii_lowercase))
                .unwrap_or_default();
            out.push(RollbackEntry {
                name,
                disk: part,
                offset: 0,
                len: meta.len(),
                path: path.to_string_lossy().into_owned(),
                sha256,
                image: true,
            });
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

static ROLLBACK_BUSY: AtomicBool = AtomicBool::new(false);
static ROLLBACK_OUT: Mutex<Option<Result<Vec<String>, String>>> = Mutex::new(None);

pub fn poll_rollback() -> Option<Result<Vec<String>, String>> {
    ROLLBACK_OUT.lock().ok().and_then(|mut slot| slot.take())
}

fn rollback_finish(result: Result<Vec<String>, String>) {
    if let Ok(mut slot) = ROLLBACK_OUT.lock() {
        *slot = Some(result);
    }
    ROLLBACK_BUSY.store(false, Ordering::SeqCst);
}

/// Put one saved region back where it came from, after checking its checksum.
pub fn spawn_rollback(disk: &str, offset: u64, len: u64, path: &str, sha256: &str) -> Result<(), String> {
    backup_name_ok(disk)?;
    if !path.starts_with(BACKUP_DIR) || path.contains("..") {
        return Err(format!("refusing {path}: not a backup file"));
    }
    if sha256.len() != 64 || !sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("refusing {path}: no usable checksum"));
    }
    if ROLLBACK_BUSY.swap(true, Ordering::SeqCst) {
        return Err("a rollback is still running".to_string());
    }
    let (disk, path, sha256) = (disk.to_string(), path.to_string(), sha256.to_string());
    std::thread::spawn(move || {
        rollback_finish(rollback_region(&disk, offset, len, &path, &sha256))
    });
    Ok(())
}

fn rollback_region(
    disk: &str,
    offset: u64,
    len: u64,
    path: &str,
    sha256: &str,
) -> Result<Vec<String>, String> {
    use std::io::Write;

    let device = if Path::new(&format!("/dev/block/mapper/{disk}")).exists() {
        format!("/dev/block/mapper/{disk}")
    } else {
        format!("/dev/block/by-name/{disk}")
    };
    if !Path::new(&device).exists() {
        return Err(format!("{device} is not on this device"));
    }
    if mounted_devices().contains(device.rsplit('/').next().unwrap_or(&device)) {
        return Err(format!("{device} is mounted"));
    }

    let mut src = fs::File::open(path).map_err(|e| format!("open {path}: {e}"))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; BACKUP_CHUNK];
    loop {
        let n = src.read(&mut buf).map_err(|e| format!("read {path}: {e}"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let got = hasher.finish_hex();
    if got != sha256 {
        return Err(format!("sha256 mismatch: file {got}, recorded {sha256}"));
    }

    let mut dst = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&device)
        .map_err(|e| format!("open {device}: {e}"))?;
    let size = dst
        .seek(SeekFrom::End(0))
        .map_err(|e| format!("size of {device}: {e}"))?;
    if offset.saturating_add(len) > size {
        return Err(format!(
            "{offset}..{} does not fit in {device} ({size} bytes)",
            offset.saturating_add(len)
        ));
    }
    src.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    dst.seek(SeekFrom::Start(offset)).map_err(|e| e.to_string())?;

    let mut written = 0u64;
    loop {
        let n = src.read(&mut buf).map_err(|e| format!("read {path}: {e}"))?;
        if n == 0 {
            break;
        }
        dst.write_all(&buf[..n])
            .map_err(|e| format!("write {device}: {e}"))?;
        written += n as u64;
    }
    dst.sync_all().map_err(|e| format!("sync {device}: {e}"))?;
    ledger_note(
        "rollback",
        "backup",
        &format!("{disk}@{offset}"),
        Some(written),
        &got,
        false,
    );

    Ok(vec![
        format!("{path} → {device}"),
        format!("{written} bytes at offset {offset}"),
        format!("sha256 verified before writing: {got}"),
    ])
}

/// One line per finished write, appended to `/data/vela/ledger.log` so the
/// change ledger survives reboots. Appending is best effort: a missing or full
/// `/data` must not turn a write that already landed into a reported failure.
const LEDGER: &str = "/data/vela/ledger.log";

fn ledger_note(
    action: &str,
    source: &str,
    target: &str,
    bytes: Option<u64>,
    hash: &str,
    reversible: bool,
) {
    use std::io::Write;

    let Ok(mut file) = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(LEDGER)
    else {
        return;
    };
    let time = read_clock().0.unwrap_or_else(|| "--:--".to_string());
    let line = ledger_line(&time, action, source, target, bytes, hash, reversible);
    let _ = writeln!(file, "{line}");
}

/// The ledger, newest first. Lines that are not complete records are skipped,
/// so a torn tail never becomes a fake change.
pub fn ledger() -> Vec<Change> {
    let Ok(text) = fs::read_to_string(LEDGER) else {
        return Vec::new();
    };
    let mut out: Vec<Change> = text.lines().filter_map(parse_ledger_line).collect();
    out.reverse();
    out.truncate(50);
    out
}

static DSU_RAW: AtomicU64 = AtomicU64::new(0);
static DSU_NOTED: AtomicBool = AtomicBool::new(false);

/// The DSU install runs detached, so its line is written once the exit code
/// lands instead of when it was started.
pub fn dsu_ledger_poll() {
    if DSU_NOTED.load(Ordering::Relaxed) || dsu_install_code() != Some(0) {
        return;
    }
    DSU_NOTED.store(true, Ordering::Relaxed);
    ledger_note(
        "dsu_install",
        "dsu",
        "dsu",
        Some(DSU_RAW.load(Ordering::Relaxed)),
        "",
        true,
    );
}
