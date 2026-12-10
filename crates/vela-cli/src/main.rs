//! `vela` — the host-side half.
//!
//! By default it is read-only: inspect, plan, triage. `apply --disk-dir` writes
//! image files, and `apply --real --yes` / `disk-test` are the only paths that
//! open a block device; those are intended to run on the phone as root.

use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use vela_host::sha256::Sha256;
use vela_io::BlockDevice;

use vela_host::apply;
use vela_host::device::{self, DeviceSpec};
use vela_host::fetch::{fetch_to, CurlTransport, FetchPlan, Verified};
use vela_host::package::{self, PackageFacts};
use vela_host::plan::{self, Plan, Risk};
use vela_host::recipe::Recipe;
use vela_host::release::{is_newer, Release};
use vela_host::triage::{self, Level, Triage};
use vela_host::{format_eta, format_size, gib};

const USAGE: &str = "\
vela — host-side recovery tooling (read-only)

USAGE:
  vela inspect <package>                what is this file, and what would it write?
  vela plan    <package> [--slot N]     ordered writes, free-space checks, ETA
  vela apply   <package> [--slot N]     write to memory, image files, or (--real --yes) a phone
  vela disk-test dtbo_b --yes [--full]  real write: tail 4 KiB, or the whole partition, then restore
vela make-part <file> --part <name> --size <bytes>   build a one-partition test payload
vela restore <partition> --from <backup> --yes       write a backup file back to a block device
  vela triage  [--package <file>]       read-only rules, each with its evidence
  vela recipe  <recipe.toml> [--slot N] turn a recovery recipe into a dry-run plan
  vela fetch   <url> --to <file>        download with resume + sha256 verification
  vela update  [--manifest <toml>]      compare this build with a release manifest
  vela super   <lpdump.txt>             logical partitions and their super offsets
  vela device                           summary of the device descriptor
  vela fbe-key [open|map]               unwrap /data's metadata key, then map it read-only
  vela demo                             run inspect+plan+triage on built-in fixtures
  vela make-sample <file>               write a small payload.bin to try the commands on
vela make-tiny <file>                 write a complete payload with real op data (few KiB)

OPTIONS:
  -d, --device <file>   device descriptor (default: fixtures/nezha.toml if present)
  -s, --slot <n>        target slot, 0 = a, 1 = b (default: the inactive slot)
      --to <file>       where `fetch` puts the verified file
      --sha256 <hex>    expected hash for `fetch` (a mismatch keeps the .part)
      --size <bytes>    expected size for `fetch`, so it can chunk and resume
      --manifest <f>    release manifest for `update` (default: fixtures/vela-release.toml)
      --current <ver>   running version for `update` (default: the crate version)
      --dry-run         plan the fetch/release check without writing anything
      --fail-at <byte>  `apply`: make the second step fail there, to see the rollback
      --chunk <bytes>   `apply`: bytes per write (default 1 MiB)
      --disk-dir <dir>  `apply`: write to <dir>/<partition>.img instead of memory
      --real            `apply`: open /dev/block/by-name/<partition> (needs --yes)
      --backup-dir <d>  `apply`: keep original blocks in <d> instead of RAM
      --lpdump <file>   `plan`/`apply`: place logical partitions at their super extents
      --yes             confirm a real block-device write
      --json            machine-readable output
  -h, --help            this text

EXIT CODES:
  0  ok
  1  blocked: the plan cannot be written (NoSpace / Missing)
  2  usage or I/O error
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args.iter().any(|a| a == "-h" || a == "--help") {
        print!("{USAGE}");
        return ExitCode::SUCCESS;
    }

    let mut command = String::new();
    let mut package_path: Option<PathBuf> = None;
    let mut device_path: Option<PathBuf> = None;
    let mut slot: Option<u8> = None;
    let mut json = false;
    let mut to: Option<PathBuf> = None;
    let mut want_sha: Option<String> = None;
    let mut want_size: Option<u64> = None;
    let mut manifest: Option<PathBuf> = None;
    let mut current: Option<String> = None;
    let mut dry_run = false;
    let mut fail_at: Option<u64> = None;
    let mut chunk: Option<u64> = None;
    let mut disk_dir: Option<PathBuf> = None;
    let mut real = false;
    let mut backup_dir: Option<PathBuf> = None;
    let mut yes = false;
    let mut full = false;
    let mut part_name: Option<String> = None;
    let mut from: Option<PathBuf> = None;
    let mut lpdump: Option<PathBuf> = None;

    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        match a {
            "--json" => json = true,
            "-d" | "--device" => {
                i += 1;
                match args.get(i) {
                    Some(p) => device_path = Some(PathBuf::from(p)),
                    None => return usage_error("--device needs a file"),
                }
            }
            "-s" | "--slot" => {
                i += 1;
                match args.get(i).and_then(|v| v.parse::<u8>().ok()) {
                    Some(v) => slot = Some(v),
                    None => return usage_error("--slot needs 0 or 1"),
                }
            }
            "-p" | "--package" => {
                i += 1;
                match args.get(i) {
                    Some(p) => package_path = Some(PathBuf::from(p)),
                    None => return usage_error("--package needs a file"),
                }
            }
            "--to" => {
                i += 1;
                match args.get(i) {
                    Some(p) => to = Some(PathBuf::from(p)),
                    None => return usage_error("--to needs a file"),
                }
            }
            "--sha256" => {
                i += 1;
                match args.get(i) {
                    Some(v) => want_sha = Some(v.to_ascii_lowercase()),
                    None => return usage_error("--sha256 needs a hex digest"),
                }
            }
            "--size" => {
                i += 1;
                match args.get(i).and_then(|v| v.parse::<u64>().ok()) {
                    Some(v) => want_size = Some(v),
                    None => return usage_error("--size needs a byte count"),
                }
            }
            "--fail-at" => {
                i += 1;
                match args.get(i).and_then(|v| v.parse::<u64>().ok()) {
                    Some(v) => fail_at = Some(v),
                    None => return usage_error("--fail-at needs a byte offset"),
                }
            }
            "--chunk" => {
                i += 1;
                match args.get(i).and_then(|v| v.parse::<u64>().ok()) {
                    Some(v) if v > 0 => chunk = Some(v),
                    _ => return usage_error("--chunk needs a positive byte count"),
                }
            }
            "--disk-dir" => {
                i += 1;
                match args.get(i) {
                    Some(p) => disk_dir = Some(PathBuf::from(p)),
                    None => return usage_error("--disk-dir needs a directory"),
                }
            }
            "--real" => real = true,
            "--yes" => yes = true,
            "--full" => full = true,
            "--part" => {
                i += 1;
                match args.get(i) {
                    Some(v) => part_name = Some(v.to_string()),
                    None => return usage_error("--part needs a partition name"),
                }
            }
            "--lpdump" => {
                i += 1;
                match args.get(i) {
                    Some(p) => lpdump = Some(PathBuf::from(p)),
                    None => return usage_error("--lpdump needs a text file"),
                }
            }
            "--from" => {
                i += 1;
                match args.get(i) {
                    Some(p) => from = Some(PathBuf::from(p)),
                    None => return usage_error("--from needs a backup file"),
                }
            }
            "--backup-dir" => {
                i += 1;
                match args.get(i) {
                    Some(p) => backup_dir = Some(PathBuf::from(p)),
                    None => return usage_error("--backup-dir needs a directory"),
                }
            }
            "--manifest" => {
                i += 1;
                match args.get(i) {
                    Some(p) => manifest = Some(PathBuf::from(p)),
                    None => return usage_error("--manifest needs a file"),
                }
            }
            "--current" => {
                i += 1;
                match args.get(i) {
                    Some(v) => current = Some(v.to_string()),
                    None => return usage_error("--current needs a version"),
                }
            }
            "--dry-run" => dry_run = true,
            other if other.starts_with('-') => {
                return usage_error(&format!("unknown flag {other}"))
            }
            other => {
                if command.is_empty() {
                    command = other.to_string();
                } else if package_path.is_none() {
                    package_path = Some(PathBuf::from(other));
                } else {
                    return usage_error("too many arguments");
                }
            }
        }
        i += 1;
    }

    let dev = match load_device(device_path.as_deref()) {
        Ok(d) => d,
        Err(e) => return fail(&e),
    };

    let result = match command.as_str() {
        "inspect" => match package_path {
            Some(p) => cmd_inspect(&p, json),
            None => return usage_error("inspect needs a package path"),
        },
        "plan" => match package_path {
            Some(p) => cmd_plan(&p, &dev, slot, json, lpdump.as_deref()),
            None => return usage_error("plan needs a package path"),
        },
        "apply" => match package_path {
            Some(p) => cmd_apply(
                &p,
                &dev,
                slot,
                fail_at,
                chunk,
                disk_dir.as_deref(),
                real,
                backup_dir.as_deref(),
                yes,
                lpdump.as_deref(),
            ),
            None => return usage_error("apply needs a package path"),
        },
        "make-part" => match (package_path.as_deref(), part_name.as_deref(), want_size) {
            (Some(p), Some(part), Some(bytes)) if bytes > 0 => cmd_make_part(p, part, bytes),
            _ => return usage_error("make-part needs <file> --part <name> --size <bytes>"),
        },
        "restore" => match (package_path.as_deref(), from.as_deref()) {
            (Some(part), Some(file)) => cmd_restore(&part.to_string_lossy(), file, yes),
            _ => return usage_error("restore needs <partition> --from <backup> --yes"),
        },
        "disk-test" => match package_path.as_deref() {
            Some(p) => cmd_disk_test(&p.to_string_lossy(), backup_dir.as_deref(), yes, full),
            None => return usage_error("disk-test needs a partition name"),
        },
        "super" => match package_path {
            Some(p) => cmd_super(&p, json),
            None => return usage_error("super needs an lpdump text file"),
        },
        "triage" => cmd_triage(&dev, package_path.as_deref(), json),
        "recipe" => match package_path {
            Some(p) => cmd_recipe(&p, &dev, slot),
            None => return usage_error("recipe needs a .toml path"),
        },
        "device" => cmd_device(&dev, json),
        "fbe-key" => cmd_fbe_key(),
        "fetch" => match (package_path.as_deref(), to.clone()) {
            (Some(url), Some(dest)) => cmd_fetch(
                &url.display().to_string(),
                &dest,
                want_sha.as_deref(),
                want_size,
                dry_run,
            ),
            (None, _) => return usage_error("fetch needs a url"),
            (_, None) => return usage_error("fetch needs --to <file>"),
        },
        "update" => cmd_update(manifest.as_deref(), current.as_deref(), dry_run),
        "demo" => cmd_demo(&dev, json),
        "make-sample" => match package_path {
            Some(p) => cmd_make_sample(&p),
            None => return usage_error("make-sample needs an output path"),
        },
        "make-tiny" => match package_path {
            Some(p) => cmd_make_tiny(&p),
            None => return usage_error("make-tiny needs an output path"),
        },
        other => return usage_error(&format!("unknown command `{other}`")),
    };
    // a command error used to vanish here, which made a failed read look like
    // a success; print it and keep the documented exit code
    match result {
        Ok(code) => code,
        Err(e) => {
            eprintln!("vela: {e}");
            ExitCode::from(2)
        }
    }
}

fn usage_error(message: &str) -> ExitCode {
    eprintln!("vela: {message}\n");
    eprint!("{USAGE}");
    ExitCode::from(2)
}

fn fail(message: &str) -> ExitCode {
    eprintln!("vela: {message}");
    ExitCode::from(2)
}

fn load_device(explicit: Option<&Path>) -> Result<DeviceSpec, String> {
    let path = explicit.map(|p| p.to_path_buf()).or_else(|| {
        let candidate = PathBuf::from("fixtures/nezha.toml");
        candidate.exists().then_some(candidate)
    });
    match path {
        Some(p) => {
            let text = std::fs::read_to_string(&p)
                .map_err(|e| format!("cannot read {}: {e}", p.display()))?;
            DeviceSpec::parse(&text).map_err(|e| format!("{}: {e}", p.display()))
        }
        None => Ok(vela_host::device::demo_nezha()),
    }
}

fn inspect_package(path: &Path) -> Result<PackageFacts, String> {
    package::inspect_path(path).map_err(|e| format!("cannot read {}: {e}", path.display()))
}

fn load_layout(path: Option<&Path>) -> Result<Option<vela_host::lp::SuperLayout>, String> {
    match path {
        Some(p) => {
            let text = std::fs::read_to_string(p)
                .map_err(|e| format!("cannot read {}: {e}", p.display()))?;
            Ok(Some(vela_host::lp::parse_lpdump(&text)))
        }
        None => Ok(None),
    }
}

// ---------------------------------------------------------------------------
// commands
// ---------------------------------------------------------------------------

fn cmd_inspect(path: &Path, json: bool) -> Result<ExitCode, String> {
    let facts = inspect_package(path)?;
    if json {
        println!("{}", package_json(&facts));
        return Ok(ExitCode::SUCCESS);
    }
    println!("文件      {}", facts.name);
    println!("大小      {}", format_size(facts.size));
    println!("格式      {}", facts.format.label());
    if facts.is_delta {
        println!("类型      增量包");
    }
    println!("sha256    {}", facts.sha256);
    if !facts.partitions.is_empty() {
        println!(
            "写入      {} 个分区 · {}",
            facts.partitions.len(),
            format_size(facts.expanded_bytes)
        );
        let width = facts
            .partitions
            .iter()
            .map(|p| p.name.len())
            .max()
            .unwrap_or(4);
        for p in &facts.partitions {
            println!("  {:<width$}  {:>10}", p.name, format_size(p.bytes));
        }
    }
    for note in &facts.notes {
        println!("· {note}");
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_plan(
    path: &Path,
    dev: &DeviceSpec,
    slot: Option<u8>,
    json: bool,
    lpdump: Option<&Path>,
) -> Result<ExitCode, String> {
    let facts = inspect_package(path)?;
    let target = slot.unwrap_or_else(|| dev.other_slot(dev.active_slot));
    let layout = load_layout(lpdump)?;
    let plan = match &layout {
        Some(l) => plan::build_with_super(&facts, dev, target, l),
        None => plan::build(&facts, dev, target),
    };
    if json {
        println!("{}", plan_json(&plan));
    } else {
        print_plan(&plan, dev);
    }
    Ok(if plan.blocking() {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    })
}

#[allow(clippy::too_many_arguments)]
fn cmd_apply(
    path: &Path,
    dev: &DeviceSpec,
    slot: Option<u8>,
    fail_at: Option<u64>,
    chunk: Option<u64>,
    disk_dir: Option<&Path>,
    real: bool,
    backup_dir: Option<&Path>,
    yes: bool,
    lpdump: Option<&Path>,
) -> Result<ExitCode, String> {
    let facts = inspect_package(path)?;
    let target = slot.unwrap_or_else(|| dev.other_slot(dev.active_slot));
    let layout = load_layout(lpdump)?;
    let plan = match &layout {
        Some(l) => plan::build_with_super(&facts, dev, target, l),
        None => plan::build(&facts, dev, target),
    };

    if disk_dir.is_some() && real {
        return Err("--disk-dir and --real are mutually exclusive".to_string());
    }
    if real && !yes {
        return Err("--real writes block devices; add --yes to confirm".to_string());
    }
    let file_mode = disk_dir.is_some() || real;
    if file_mode && fail_at.is_some() {
        return Err("--fail-at is only available on the memory disks".to_string());
    }
    if file_mode && plan.blocking() {
        return Err("plan is blocked; refusing before opening a device".to_string());
    }

    let backup = backup_dir.map(Path::to_path_buf).or_else(|| {
        file_mode.then(|| {
            if real {
                PathBuf::from("/data/vela/backup")
            } else {
                PathBuf::from("target/backup")
            }
        })
    });
    let opts = apply::ApplyOpts {
        chunk: chunk.unwrap_or(1024 * 1024) as usize,
        hash: true,
        backup_dir: backup,
    };

    // Prefer the package's own bytes. A manifest-only payload (the kind used to
    // show plan numbers without shipping gigabytes) has no data, and the writer
    // then gets a deterministic stream — and says so, instead of implying the
    // bytes came from the file.
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut package = apply::PackagePayload::new(&bytes).ok();
    let parts_with_data = package
        .as_ref()
        .map(|p| {
            plan.steps
                .iter()
                .filter(|s| p.has_data_for(&s.part))
                .count()
        })
        .unwrap_or(0);

    let source_line = if parts_with_data == plan.steps.len() && parts_with_data > 0 {
        "数据来源  包内数据（payload.bin 的 op）"
    } else if parts_with_data > 0 {
        "数据来源  包内数据 + 合成流（这个包只覆盖了一部分分区）"
    } else {
        "数据来源  合成流（这个包只有清单，没有数据）"
    };

    let where_to = if real {
        "真实块设备 · /dev/block/by-name"
    } else if disk_dir.is_some() {
        "磁盘镜像"
    } else {
        "模拟盘 · 内存"
    };
    println!(
        "写入（{}）  {} → slot {} · {} 个步骤",
        where_to,
        plan.package,
        if dev.ab {
            if plan.slot == 0 {
                "a"
            } else {
                "b"
            }
        } else {
            "-"
        },
        plan.steps.len()
    );
    println!("          {source_line}");

    let mut pattern = apply::PatternPayload::new();
    let mut pkg = package.take();

    let outcome = if file_mode {
        let mut map = vela_io::DiskMap::new();
        for step in &plan.steps {
            let name = step
                .disk
                .clone()
                .unwrap_or_else(|| device::strip_slot(&step.part).to_string());
            let path = if real {
                let target = if step.disk.as_deref() == Some("super") {
                    "super".to_string()
                } else {
                    step.target.clone()
                };
                PathBuf::from("/dev/block/by-name").join(target)
            } else {
                disk_dir.unwrap().join(format!("{name}.img"))
            };
            let disk =
                vela_io::FileDisk::open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            map.insert(&name, disk);
        }
        match pkg.as_mut() {
            Some(p) if parts_with_data == plan.steps.len() => {
                apply::apply(&plan, &mut map, p, &opts)
            }
            _ => apply::apply(&plan, &mut map, &mut pattern, &opts),
        }
    } else {
        // Simulated disks: sized to what the plan writes, because a real fixture
        // describes a 512 GiB userdata and this command must run on a laptop.
        // Keyed by the disk name the writer looks up (`boot`, not `boot_a`).
        let mut disks = vela_io::DiskSet::new();
        for (i, step) in plan.steps.iter().enumerate() {
            let name = device::strip_slot(&step.part).to_string();
            let size = step.bytes.max(1024 * 1024);
            let disk = match fail_at {
                Some(at) if i == 1 => vela_io::MemoryDisk::failing_at(size, 0xAA, at),
                _ => vela_io::MemoryDisk::new(size, 0xAA),
            };
            disks.insert(&name, disk);
        }
        match pkg.as_mut() {
            Some(p) if parts_with_data == plan.steps.len() => {
                apply::apply(&plan, &mut disks, p, &opts)
            }
            _ => apply::apply(&plan, &mut disks, &mut pattern, &opts),
        }
    };

    match outcome {
        Ok(applied) => {
            for (i, step) in applied.steps.iter().enumerate() {
                println!(
                    "  ✓ {}. {:<12} {:>10}  sha256 {}  备份 {}",
                    i + 1,
                    step.part,
                    format_size(step.bytes),
                    &step.sha256[..12.min(step.sha256.len())],
                    format_size(step.backed_up)
                );
            }
            println!(
                "          全部完成 · 原块备份 {} · 每一步都可回滚",
                format_size(applied.backup_bytes)
            );
            Ok(ExitCode::SUCCESS)
        }
        Err(e) => {
            println!("  ✗ {e}");
            if e.step.is_some() && e.rolled_back {
                println!("          已回滚：盘上的字节和写之前一样");
            }
            Ok(ExitCode::from(1))
        }
    }
}

fn cmd_make_part(path: &Path, part: &str, bytes: u64) -> Result<ExitCode, String> {
    use vela_host::payload::fixtures as fx;
    if bytes > 256 * 1024 * 1024 {
        return Err("make-part refuses more than 256 MiB".to_string());
    }
    let data: Vec<u8> = (0..bytes).map(|i| ((i * 31 + 7) % 251) as u8).collect();
    let op = fx::op(0, 0, 0, bytes);
    let update = fx::partition_update_with_ops(part, Some(bytes), &[op]);
    let manifest = fx::field_bytes(13, &update);
    let bin = fx::payload_with_data(2, &manifest, &data);
    std::fs::write(path, &bin).map_err(|e| format!("{}: {e}", path.display()))?;
    println!(
        "wrote {} · {} B data · partition {part} · payload {} B",
        path.display(),
        bytes,
        bin.len()
    );
    Ok(ExitCode::SUCCESS)
}

fn cmd_restore(part: &str, from: &Path, yes: bool) -> Result<ExitCode, String> {
    if !yes {
        return Err("restore writes a block device; add --yes to confirm".to_string());
    }
    if part != "dtbo_b" && part != "boot_b" {
        return Err("restore is limited to dtbo_b / boot_b in this build".to_string());
    }
    let data = std::fs::read(from).map_err(|e| format!("{}: {e}", from.display()))?;
    let path = PathBuf::from("/dev/block/by-name").join(part);
    let mut disk =
        vela_io::FileDisk::open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    if data.len() as u64 > disk.size() {
        return Err(format!("{} is larger than {part}", from.display()));
    }
    disk.write_at(0, &data)
        .map_err(|e| format!("restore write: {e}"))?;
    disk.sync().map_err(|e| format!("restore sync: {e}"))?;
    let mut back = vec![0u8; data.len()];
    disk.read_at(0, &mut back)
        .map_err(|e| format!("restore read: {e}"))?;
    if back != data {
        return Err("restored bytes do not match the backup".to_string());
    }
    let mut hasher = Sha256::new();
    hasher.update(&data);
    println!(
        "restore {part} · {} bytes from {} · sha256 {}",
        data.len(),
        from.display(),
        &hasher.finish_hex()[..16]
    );
    Ok(ExitCode::SUCCESS)
}

/// A deliberately tiny first real write: only `dtbo_b`, only its last 4 KiB,
/// with the original bytes kept in a file and restored before returning.
fn cmd_disk_test(
    part: &str,
    backup_dir: Option<&Path>,
    yes: bool,
    full: bool,
) -> Result<ExitCode, String> {
    if !yes {
        return Err("disk-test writes a block device; add --yes to confirm".to_string());
    }
    if part != "dtbo_b" {
        return Err("disk-test only allows dtbo_b for the first real write".to_string());
    }
    let path = PathBuf::from("/dev/block/by-name").join(part);
    let mut disk =
        vela_io::FileDisk::open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let size = disk.size();
    if size < 8192 {
        return Err(format!("{} is only {size} bytes", path.display()));
    }
    let dir = backup_dir
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("/data/vela/backup"));
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    if full {
        return disk_test_full(&mut disk, size, part, &dir);
    }

    let offset = size - 4096;
    let mut original = vec![0u8; 4096];
    disk.read_at(offset, &mut original)
        .map_err(|e| format!("read original: {e}"))?;
    let backup_path = dir.join(format!("{part}-tail.bak"));
    std::fs::write(&backup_path, &original)
        .map_err(|e| format!("{}: {e}", backup_path.display()))?;

    let pattern: Vec<u8> = (0..4096u32).map(|i| ((i * 31 + 7) % 251) as u8).collect();
    println!(
        "disk-test {part} · {} bytes · tail at {offset} · backup {}",
        size,
        backup_path.display()
    );

    let write_check = (|| -> Result<(), String> {
        disk.write_at(offset, &pattern)
            .map_err(|e| format!("write: {e}"))?;
        disk.sync().map_err(|e| format!("sync: {e}"))?;
        let mut back = vec![0u8; 4096];
        disk.read_at(offset, &mut back)
            .map_err(|e| format!("read back: {e}"))?;
        if back != pattern {
            return Err("read-back does not match the pattern".to_string());
        }
        Ok(())
    })();

    let restore = (|| -> Result<(), String> {
        disk.write_at(offset, &original)
            .map_err(|e| format!("restore write: {e}"))?;
        disk.sync().map_err(|e| format!("restore sync: {e}"))?;
        let mut back = vec![0u8; 4096];
        disk.read_at(offset, &mut back)
            .map_err(|e| format!("restore read: {e}"))?;
        if back != original {
            return Err("restored bytes do not match the backup".to_string());
        }
        Ok(())
    })();

    match (write_check, restore) {
        (Ok(()), Ok(())) => {
            println!(
                "  ✓ write + read-back ok · original restored from {}",
                backup_path.display()
            );
            Ok(ExitCode::SUCCESS)
        }
        (Err(e), Ok(())) => Err(format!("write check failed ({e}); original restored")),
        (_, Err(e)) => Err(format!(
            "RESTORE FAILED: {e}; backup is at {} — keep the phone powered and restore it",
            backup_path.display()
        )),
    }
}

fn disk_test_full(
    disk: &mut vela_io::FileDisk,
    size: u64,
    part: &str,
    dir: &Path,
) -> Result<ExitCode, String> {
    if size > 64 * 1024 * 1024 {
        return Err("full disk-test refuses partitions larger than 64 MiB".to_string());
    }
    let backup_path = dir.join(format!("{part}-full.bak"));

    // 1. stream the whole original partition to a backup file
    let mut backup =
        File::create(&backup_path).map_err(|e| format!("{}: {e}", backup_path.display()))?;
    let mut buf = vec![0u8; 1024 * 1024];
    let mut offset = 0u64;
    while offset < size {
        let want = (size - offset).min(buf.len() as u64) as usize;
        disk.read_at(offset, &mut buf[..want])
            .map_err(|e| format!("backup read: {e}"))?;
        backup
            .write_all(&buf[..want])
            .map_err(|e| format!("backup write: {e}"))?;
        offset += want as u64;
    }
    backup.sync_all().map_err(|e| format!("backup sync: {e}"))?;
    drop(backup);
    let original_hash = hash_file(&backup_path)?;
    println!(
        "disk-test {part} --full · {} bytes · backup {} · sha256 {}",
        size,
        backup_path.display(),
        &original_hash[..16]
    );

    // 2. overwrite every byte with a deterministic pattern and verify it
    let write_check = (|| -> Result<(), String> {
        let mut off = 0u64;
        while off < size {
            let want = (size - off).min(buf.len() as u64) as usize;
            for (i, byte) in buf.iter_mut().take(want).enumerate() {
                *byte = (((off + i as u64) * 31 + 7) % 251) as u8;
            }
            disk.write_at(off, &buf[..want])
                .map_err(|e| format!("write: {e}"))?;
            off += want as u64;
        }
        disk.sync().map_err(|e| format!("sync: {e}"))?;
        let mut check = vec![0u8; buf.len()];
        let mut off = 0u64;
        while off < size {
            let want = (size - off).min(check.len() as u64) as usize;
            disk.read_at(off, &mut check[..want])
                .map_err(|e| format!("read back: {e}"))?;
            for (i, got) in check.iter().take(want).enumerate() {
                let expected = (((off + i as u64) * 31 + 7) % 251) as u8;
                if *got != expected {
                    return Err(format!("pattern mismatch at byte {}", off + i as u64));
                }
            }
            off += want as u64;
        }
        Ok(())
    })();

    // 3. restore the whole backup, then compare hashes
    let restore = (|| -> Result<(), String> {
        let mut backup =
            File::open(&backup_path).map_err(|e| format!("{}: {e}", backup_path.display()))?;
        let mut off = 0u64;
        while off < size {
            let want = (size - off).min(buf.len() as u64) as usize;
            backup
                .read_exact(&mut buf[..want])
                .map_err(|e| format!("backup read: {e}"))?;
            disk.write_at(off, &buf[..want])
                .map_err(|e| format!("restore write: {e}"))?;
            off += want as u64;
        }
        disk.sync().map_err(|e| format!("restore sync: {e}"))?;
        Ok(())
    })();

    let restored_hash = if restore.is_ok() {
        hash_disk(disk, size)?
    } else {
        String::new()
    };
    match (write_check, restore) {
        (Ok(()), Ok(())) if restored_hash == original_hash => {
            println!(
                "  ✓ full write + read-back ok · restored sha256 {}",
                &restored_hash[..16]
            );
            Ok(ExitCode::SUCCESS)
        }
        (Err(e), Ok(())) => Err(format!(
            "write check failed ({e}); original restored (sha256 {})",
            &restored_hash[..16]
        )),
        (_, Ok(())) => Err(format!(
            "restore hash mismatch: backup {} vs disk {}",
            &original_hash[..16],
            &restored_hash[..16]
        )),
        (_, Err(e)) => Err(format!(
            "RESTORE FAILED: {e}; backup is at {} — keep the phone powered and restore it",
            backup_path.display()
        )),
    }
}

fn hash_file(path: &Path) -> Result<String, String> {
    let mut file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1024 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finish_hex())
}

fn hash_disk(disk: &mut vela_io::FileDisk, size: u64) -> Result<String, String> {
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1024 * 1024];
    let mut offset = 0u64;
    while offset < size {
        let want = (size - offset).min(buf.len() as u64) as usize;
        disk.read_at(offset, &mut buf[..want])
            .map_err(|e| format!("hash read: {e}"))?;
        hasher.update(&buf[..want]);
        offset += want as u64;
    }
    Ok(hasher.finish_hex())
}

fn cmd_super(path: &Path, json: bool) -> Result<ExitCode, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let layout = vela_host::lp::parse_lpdump(&text);
    if json {
        let parts: Vec<String> = layout
            .partitions
            .iter()
            .map(|p| {
                let segments: Vec<String> = p
                    .segments()
                    .iter()
                    .map(|s| {
                        format!(
                            "{{\"logical\":{},\"physical\":{},\"len\":{}}}",
                            s.logical_offset, s.physical_offset, s.len
                        )
                    })
                    .collect();
                format!(
                    "{{\"name\":\"{}\",\"size\":{},\"extents\":{},\"segments\":[{}]}}",
                    esc(&p.name),
                    p.size_bytes(),
                    p.extents.len(),
                    segments.join(",")
                )
            })
            .collect();
        println!(
            "{{\"kind\":\"super\",\"virtual_ab\":{},\"size\":{},\"partitions\":[{}]}}",
            layout.virtual_ab(),
            layout.super_size,
            parts.join(",")
        );
        return Ok(ExitCode::SUCCESS);
    }

    println!(
        "super · {} · {} · {} logical partitions",
        format_size(layout.super_size),
        if layout.virtual_ab() {
            "virtual A/B"
        } else {
            "classic A/B"
        },
        layout.partitions.len()
    );
    for p in layout.mapped() {
        println!(
            "  {:<16} {:>10} @ {:>10}  extents {}",
            p.name,
            format_size(p.size_bytes()),
            format_size(p.first_physical_offset().unwrap_or(0)),
            p.extents.len()
        );
    }
    let empty: Vec<&str> = layout.unmapped().map(|p| p.name.as_str()).collect();
    if !empty.is_empty() {
        println!("  unmapped (no extents): {}", empty.join(", "));
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_triage(dev: &DeviceSpec, pkg: Option<&Path>, json: bool) -> Result<ExitCode, String> {
    let facts = match pkg {
        Some(p) => Some(inspect_package(p)?),
        None => None,
    };
    let report = triage::run(dev, facts.as_ref());
    if json {
        println!("{}", triage_json(&report));
    } else {
        print_triage(&report);
    }
    Ok(if report.count(Level::Err) > 0 {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    })
}

fn cmd_recipe(path: &Path, dev: &DeviceSpec, slot: Option<u8>) -> Result<ExitCode, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let recipe = Recipe::parse(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    // an explicit --slot wins, then the recipe's own, then the inactive slot
    let target = slot
        .or(recipe.slot)
        .unwrap_or_else(|| dev.other_slot(dev.active_slot));

    println!(
        "{}  ·  {} 个步骤  ·  slot {}",
        recipe.name,
        recipe.steps.len(),
        if target == 0 { "a" } else { "b" }
    );
    if !recipe.summary.is_empty() {
        println!("          {}", recipe.summary);
    }
    println!();

    let plan = recipe.plan(dev, target);
    print_plan(&plan, dev);
    Ok(if plan.blocking() {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    })
}

fn cmd_device(dev: &DeviceSpec, json: bool) -> Result<ExitCode, String> {
    if json {
        println!("{}", device_json(dev));
        return Ok(ExitCode::SUCCESS);
    }
    println!("{} · {}", dev.model, dev.codename);
    println!(
        "{} · {} · {} slots · AVB {} · FBE {}",
        dev.soc,
        dev.firmware,
        dev.slots,
        if dev.avb { "on" } else { "off" },
        if dev.fbe { "on" } else { "off" }
    );
    println!(
        "slot {} · boot count {}/{}",
        dev.active_slot, dev.boot_count, dev.max_boot_count
    );
    println!(
        "super 空闲 {} · data 空闲 {} · 分区 {} 个 · 合计 {}",
        format_size(dev.super_free),
        format_size(dev.data_free),
        dev.partitions.len(),
        gib(dev.total_bytes())
    );
    Ok(ExitCode::SUCCESS)
}

fn cmd_make_sample(path: &Path) -> Result<ExitCode, String> {
    let manifest = vela_host::payload::fixtures::manifest(&[
        ("boot", Some(100_663_296), false),
        ("system", Some(3_221_225_472), false),
        ("vendor", Some(1_073_741_824), false),
    ]);
    let bin = vela_host::payload::fixtures::payload(2, &manifest);
    std::fs::write(path, &bin).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    let facts = package::inspect_bytes(
        path.file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default()
            .as_str(),
        &bin,
    );
    println!(
        "写了 {} · {} · {} 个分区 · sha256 {}",
        path.display(),
        format_size(facts.size),
        facts.partitions.len(),
        &facts.sha256[..12]
    );
    Ok(ExitCode::SUCCESS)
}

/// A *complete* payload: three small partitions, each one REPLACE op carrying
/// real bytes. Small on purpose — it is the fixture that proves `vela apply`
/// writes the package's own data, not a synthetic stream.
fn cmd_make_tiny(path: &Path) -> Result<ExitCode, String> {
    use vela_host::payload::fixtures as fx;

    let parts: [(&str, &[u8]); 3] = [
        ("boot", b"VELA-BOOT-IMAGE"),
        ("system", b"VELA-SYSTEM-ROOT-IMAGE"),
        ("vendor", b"VELA-VENDOR-IMAGE"),
    ];

    let mut blob: Vec<u8> = Vec::new();
    let mut updates: Vec<Vec<u8>> = Vec::new();
    for (name, data) in parts {
        let offset = blob.len() as u64;
        blob.extend_from_slice(data);
        let op = fx::op(0, 0, offset, data.len() as u64);
        updates.push(fx::partition_update_with_ops(
            name,
            Some(data.len() as u64),
            &[op],
        ));
    }
    let mut manifest = Vec::new();
    for u in &updates {
        manifest.extend(fx::field_bytes(13, u));
    }
    let bin = fx::payload_with_data(2, &manifest, &blob);

    std::fs::write(path, &bin).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    let facts = package::inspect_bytes(
        path.file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default()
            .as_str(),
        &bin,
    );
    println!(
        "写了 {} · {} · {} 个分区 · 每个分区一个 REPLACE op · sha256 {}",
        path.display(),
        format_size(facts.size),
        facts.partitions.len(),
        &facts.sha256[..12]
    );
    Ok(ExitCode::SUCCESS)
}

fn cmd_fetch(
    url: &str,
    dest: &Path,
    sha256: Option<&str>,
    size: Option<u64>,
    dry_run: bool,
) -> Result<ExitCode, String> {
    let part = FetchPlan::part_path(dest);
    let have = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    let plan = FetchPlan::new(url, size, sha256, have);

    println!("下载  {url}");
    println!("目标  {}", dest.display());
    if have > 0 {
        println!("续传  已有 {}", format_size(have));
    }
    match plan.remaining() {
        0 if size.is_some() => println!("剩余  0 B（文件已完整）"),
        n => println!("剩余  {}", format_size(n)),
    }
    if dry_run {
        println!("dry run · 没有下载任何字节");
        return Ok(ExitCode::SUCCESS);
    }

    let transport = CurlTransport;
    let mut last = 0u64;
    let mut cb = |written: u64, total: Option<u64>| {
        // one line per 10% so a 6 GiB download does not drown the terminal
        let step = total.map(|t| (t / 10).max(1)).unwrap_or(u64::MAX);
        if written == 0 || written - last >= step || total == Some(written) {
            last = written;
            match total {
                Some(t) => println!("  {}", format_size(written.min(t))),
                None => println!("  {}", format_size(written)),
            }
        }
    };
    let verdict =
        fetch_to(&plan, dest, &transport, &mut cb).map_err(|e| format!("download failed: {e}"))?;

    match verdict {
        Verified::Ok { bytes, sha256 } => {
            println!(
                "校验  通过 · {} · sha256 {}",
                format_size(bytes),
                &sha256[..16]
            );
            println!("落盘  {}", dest.display());
            Ok(ExitCode::SUCCESS)
        }
        Verified::HashMismatch { want, got } => Err(format!(
            "sha256 不匹配：期望 {}…，实际 {}…\n留着 {} 以便排查或换源",
            &want[..want.len().min(16)],
            &got[..got.len().min(16)],
            part.display()
        )),
        Verified::Short { want, got } => Err(format!(
            "只拿到 {}，应为 {}；{} 保留，下次运行会续传",
            format_size(got),
            format_size(want),
            part.display()
        )),
    }
}

fn cmd_update(
    manifest: Option<&Path>,
    current: Option<&str>,
    dry_run: bool,
) -> Result<ExitCode, String> {
    let path = manifest
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("fixtures/vela-release.toml"));
    let text = std::fs::read_to_string(&path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let release = Release::parse(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    let current = current.unwrap_or(env!("CARGO_PKG_VERSION")).to_string();

    println!("当前  v{}", current.trim_start_matches('v'));
    println!(
        "最新  v{}  · {} 频道",
        release.version.trim_start_matches('v'),
        release.channel
    );
    if !release.notes.is_empty() {
        println!("说明  {}", release.notes);
    }
    if !is_newer(&current, &release.version) {
        println!("已经是最新版本");
        return Ok(ExitCode::SUCCESS);
    }
    println!("可更新 · {} 个文件", release.artifacts.len());

    for a in &release.artifacts {
        let size = a
            .size
            .map(format_size)
            .unwrap_or_else(|| "未知大小".to_string());
        let hash = a
            .sha256
            .as_deref()
            .map(|h| format!("sha256 {}…", &h[..h.len().min(12)]))
            .unwrap_or_else(|| "无哈希".to_string());
        println!("  {:<6} {:>10}  {hash}  {}", a.kind, size, a.url);
        if dry_run {
            continue;
        }
    }
    if dry_run {
        println!("dry run · 没有下载任何字节");
    } else {
        println!("\n下一步：vela fetch <url> --to <file> --sha256 <hex> --size <bytes>");
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_demo(dev: &DeviceSpec, json: bool) -> Result<ExitCode, String> {
    // A payload built in memory: three partitions, no file needed.
    let manifest = vela_host::payload::fixtures::manifest(&[
        ("boot", Some(100_663_296), false),
        ("system", Some(3_221_225_472), false),
        ("vendor", Some(1_073_741_824), false),
    ]);
    let bin = vela_host::payload::fixtures::payload(2, &manifest);
    let facts = package::inspect_bytes("demo_ota.zip", &bin);
    let target = dev.other_slot(dev.active_slot);
    let plan = plan::build(&facts, dev, target);
    let report = triage::run(dev, Some(&facts));

    if json {
        println!("{}", package_json(&facts));
        println!("{}", plan_json(&plan));
        println!("{}", triage_json(&report));
        return Ok(ExitCode::SUCCESS);
    }
    print_package(&facts);
    println!();
    print_plan(&plan, dev);
    println!();
    print_triage(&report);
    Ok(if plan.blocking() {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    })
}

// ---------------------------------------------------------------------------
// text output
// ---------------------------------------------------------------------------

fn print_package(facts: &PackageFacts) {
    println!(
        "包        {} · {} · {}",
        facts.name,
        facts.format.label(),
        format_size(facts.size)
    );
    if !facts.partitions.is_empty() {
        let names: Vec<&str> = facts.partitions.iter().map(|p| p.name.as_str()).collect();
        println!(
            "写入      {} 个分区 · {}  →  {}",
            facts.partitions.len(),
            format_size(facts.expanded_bytes),
            names.join(", ")
        );
    }
}

fn print_plan(plan: &Plan, dev: &DeviceSpec) {
    println!(
        "写入预演  {} → slot {} · {} · {}",
        plan.package,
        if dev.ab {
            if plan.slot == 0 {
                "a"
            } else {
                "b"
            }
        } else {
            "-"
        },
        format_size(plan.write_bytes),
        format_eta(plan.eta_secs)
    );
    println!("          dry run · 没有写入任何字节");
    if plan.delta {
        println!("          ✗ 增量包（delta payload）：这一版只支持完整包，不会写");
    }
    for (i, step) in plan.steps.iter().enumerate() {
        let mark = match step.risk {
            Risk::Ok => "·",
            Risk::Tight { .. } => "!",
            Risk::NoSpace { .. } | Risk::Missing => "✗",
        };
        println!(
            "  {mark} {}. {:<10} {:<14} {:>10}  {}",
            i + 1,
            step.target,
            step.action.label(),
            if step.bytes == 0 {
                "—".to_string()
            } else {
                format_size(step.bytes)
            },
            step.note()
        );
    }
    println!(
        "原块备份  {} · 回滚 {}",
        format_size(plan.backup_bytes),
        if plan.reversible() {
            "可用"
        } else if plan.backup_bytes > 0 {
            "只对备份过的分区可用"
        } else {
            "不可用（没有备份步骤）"
        }
    );
    for w in &plan.warnings {
        println!("! {w}");
    }
}

fn print_triage(report: &Triage) {
    println!(
        "诊断      {} 个问题 · 读取 {} 项 · 只读",
        report.problems(),
        report.checks
    );
    for f in &report.findings {
        println!("  [{}] {}", f.level.tag(), f.title);
        println!("       {}", f.detail);
        println!("       {}", f.evidence);
    }
}

// ---------------------------------------------------------------------------
// json output (hand-rolled: three shapes, no dependency)
// ---------------------------------------------------------------------------

fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    for c in s.chars() {
        match c {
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

fn package_json(f: &PackageFacts) -> String {
    let parts: Vec<String> = f
        .partitions
        .iter()
        .map(|p| format!("{{\"name\":\"{}\",\"bytes\":{}}}", esc(&p.name), p.bytes))
        .collect();
    let notes: Vec<String> = f.notes.iter().map(|n| format!("\"{}\"", esc(n))).collect();
    format!(
        "{{\"kind\":\"package\",\"name\":\"{}\",\"format\":\"{}\",\"size\":{},\"sha256\":\"{}\",\"delta\":{},\"expanded\":{},\"partitions\":[{}],\"notes\":[{}]}}",
        esc(&f.name),
        f.format.label(),
        f.size,
        f.sha256,
        f.is_delta,
        f.expanded_bytes,
        parts.join(","),
        notes.join(",")
    )
}

fn plan_json(p: &Plan) -> String {
    let steps: Vec<String> = p
        .steps
        .iter()
        .map(|s| {
            format!(
                "{{\"target\":\"{}\",\"action\":\"{}\",\"bytes\":{},\"risk\":\"{}\",\"reversible\":{}}}",
                esc(&s.target),
                s.action.label(),
                s.bytes,
                match s.risk {
                    Risk::Ok => "ok",
                    Risk::Tight { .. } => "tight",
                    Risk::NoSpace { .. } => "no-space",
                    Risk::Missing => "missing",
                },
                s.reversible
            )
        })
        .collect();
    let warnings: Vec<String> = p
        .warnings
        .iter()
        .map(|w| format!("\"{}\"", esc(w)))
        .collect();
    format!(
        "{{\"kind\":\"plan\",\"package\":\"{}\",\"slot\":{},\"bytes\":{},\"backup\":{},\"eta_secs\":{},\"dry_run\":{},\"blocking\":{},\"steps\":[{}],\"warnings\":[{}]}}",
        esc(&p.package),
        p.slot,
        p.write_bytes,
        p.backup_bytes,
        p.eta_secs,
        p.dry_run,
        p.blocking(),
        steps.join(","),
        warnings.join(",")
    )
}

fn triage_json(t: &Triage) -> String {
    let items: Vec<String> = t
        .findings
        .iter()
        .map(|f| {
            format!(
                "{{\"code\":\"{}\",\"level\":\"{}\",\"title\":\"{}\",\"detail\":\"{}\",\"evidence\":\"{}\"}}",
                f.code,
                f.level.tag(),
                esc(&f.title),
                esc(&f.detail),
                esc(&f.evidence)
            )
        })
        .collect();
    format!(
        "{{\"kind\":\"triage\",\"problems\":{},\"checks\":{},\"findings\":[{}]}}",
        t.problems(),
        t.checks,
        items.join(",")
    )
}

fn device_json(d: &DeviceSpec) -> String {
    format!(
        "{{\"kind\":\"device\",\"codename\":\"{}\",\"model\":\"{}\",\"soc\":\"{}\",\"firmware\":\"{}\",\"ab\":{},\"slots\":{},\"avb\":{},\"fbe\":{},\"active_slot\":{},\"boot_count\":{},\"max_boot_count\":{},\"super_free\":{},\"data_free\":{},\"partitions\":{}}}",
        esc(&d.codename),
        esc(&d.model),
        esc(&d.soc),
        esc(&d.firmware),
        d.ab,
        d.slots,
        d.avb,
        d.fbe,
        d.active_slot,
        d.boot_count,
        d.max_boot_count,
        d.super_free,
        d.data_free,
        d.partitions.len()
    )
}

/// 把一段字节翻成十六进制，用于把回复原样打出来。
#[cfg(unix)]
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// 在文件的某个偏移读一段字节，用来验文件系统魔数。
#[cfg(unix)]
fn read_at(path: &str, offset: u64, len: usize) -> std::io::Result<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};

    let mut file = std::fs::File::open(path)?;
    file.seek(SeekFrom::Start(offset))?;
    let mut buffer = vec![0u8; len];
    file.read_exact(&mut buffer)?;
    Ok(buffer)
}

/// 从密钥目录解出 `/data` 的卷密钥：`begin` 拿操作句柄，`update` 送密文，`finish` 收尾，
/// 再用 `exportKey` 换成内核要的密钥材料，交给 dm-default-key 建映射。
#[cfg(unix)]
fn cmd_fbe_key() -> Result<ExitCode, String> {
    use vela_host::dm;
    use vela_host::{keymaster, km41};

    /// The dm device the mapped view of `/data` lives on.
    const MAPPED: &str = "vela_data";

    let asked = std::env::args()
        .skip(1)
        .find(|arg| !arg.starts_with('-') && arg != "fbe-key")
        .unwrap_or_default();
    let dir = std::path::PathBuf::from(keymaster::METADATA_KEY_DIR);
    let keys = keymaster::read_key_dir(&dir).map_err(|why| why.zh())?;
    println!(
        "目录 {}，版本 {}，stretching {}",
        dir.display(),
        keys.version,
        keys.stretching
    );
    println!(
        "secdiscardable {} 字节，encrypted_key {} 字节",
        keys.secdiscardable.len(),
        keys.encrypted_key.len()
    );
    let blob = keys
        .keymaster_key_blob
        .as_deref()
        .ok_or("密钥目录里没有 keymaster_key_blob")?;
    println!("keymaster_key_blob {} 字节", blob.len());
    let app =
        keymaster::app_id(&keys.secdiscardable, &keys.stretching, &[]).map_err(|why| why.zh())?;
    println!("appId {} 字节", app.len());

    if asked != "open" && asked != "map" {
        return Ok(ExitCode::SUCCESS);
    }

    let handle = km41::service()?;
    let plain = km41::decrypt_with_keystore(handle, blob, &app, &keys.encrypted_key)?;
    // 整段打出来：这段明文是 TEE 封好的 blob，离开本机就没用，但字节本身要能逐位核对。
    println!(
        "encrypted_key 解封得到 {} 字节：{}",
        plain.len(),
        hex(&plain)
    );
    let material = km41::export_key(handle, &plain, &[], &[])?;
    // 这份材料是 TEE 封好的 wrapped key，内核连同尾部一起交给密钥管理单元；
    // 少一个字节密钥槽就装不进去，所以只能整段交出去，不能截断。
    if material.len() < 64 {
        return Err(format!("密钥材料只有 {} 字节，太短", material.len()));
    }
    println!("密钥材料 {} 字节：{}", material.len(), hex(&material));
    if asked == "open" {
        return Ok(ExitCode::SUCCESS);
    }

    let device = [
        "/dev/block/by-name/userdata",
        "/dev/block/bootdevice/by-name/userdata",
    ]
    .into_iter()
    .find(|path| std::path::Path::new(path).exists())
    .ok_or("找不到 userdata 块设备")?;
    let bytes = dm::device_bytes(device).map_err(|why| format!("读设备大小失败：{why}"))?;
    let sectors = (bytes / 512) & !7u64;
    println!("{device} {bytes} 字节，{sectors} 扇区");

    // 先建空的 dm 设备，再装上装载目标，最后激活。
    let _ = dm::remove(MAPPED); // 上一次跑剩下的，先清掉
    dm::create(MAPPED).map_err(|why| format!("建 {MAPPED} 失败：{}", why.zh()))?;
    if let Err(why) = dm::load_wrapped_default_key(MAPPED, sectors, device, &hex(&material)) {
        let _ = dm::remove(MAPPED);
        return Err(format!("装载 default-key 表失败：{}", why.zh()));
    }
    if let Err(why) = dm::resume(MAPPED) {
        let _ = dm::remove(MAPPED);
        return Err(format!("激活 {MAPPED} 失败：{}", why.zh()));
    }
    println!("{MAPPED} 已激活");

    let node = dm::ensure_node(MAPPED).map_err(|why| format!("建 /dev 节点失败：{why}"))?;
    // 整块 4 KiB 读：inline crypto 按 4 KiB 单位解密，只读 4 字节内核会回 EIO。
    let first = read_at(&node, 0, 4096).map_err(|why| format!("读 {node} 失败：{why}"))?;
    let head = &first[1024..1028];
    println!("偏移 1024 的 4 字节：{}", hex(head));
    if head != [0x10, 0x20, 0xf5, 0xf2] {
        println!("不是 f2fs —— 密钥材料或参数不对");
        return Ok(ExitCode::FAILURE);
    }
    println!("f2fs 魔数对上了");

    let _ = std::fs::create_dir_all("/mnt/vela-data");
    let mounted = std::process::Command::new("mount")
        .args([
            "-t",
            "f2fs",
            "-o",
            "ro,norecovery",
            node.as_str(),
            "/mnt/vela-data",
        ])
        .status();
    match mounted {
        Ok(status) if status.success() => {
            println!("已只读挂载到 /mnt/vela-data");
            if let Ok(entries) = std::fs::read_dir("/mnt/vela-data") {
                let names: Vec<String> = entries
                    .filter_map(|entry| entry.ok())
                    .map(|entry| entry.file_name().to_string_lossy().to_string())
                    .take(12)
                    .collect();
                println!("{}", names.join("  "));
            }
        }
        Ok(status) => println!("mount 退出码 {status}"),
        Err(why) => println!("起不来 mount：{why}"),
    }
    Ok(ExitCode::SUCCESS)
}

#[cfg(not(unix))]
fn cmd_fbe_key() -> Result<ExitCode, String> {
    Err("fbe-key 只在手机上跑".into())
}
