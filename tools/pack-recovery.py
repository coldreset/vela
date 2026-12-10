"""Build a Vela recovery image from the phone's own recovery partition image.

Route B, in one command: keep the stock kernel and the stock init, replace only
the recovery program. The ramdisk gets

* `/vela/vela-drm` and `/vela/fonts/*.ttf`,
* `/init.vela.rc`, imported from `init.rc`, which starts Vela on boot and points
  it at the fonts,
* the stock recovery services commented out, so two programs do not fight over
  the panel.

Nothing here touches a partition: it reads an image file and writes an image
file. Booting the result with `fastboot boot` is a separate, deliberate step.

    python tools/pack-recovery.py --inspect stock-recovery.img
    python tools/pack-recovery.py --base stock-recovery.img \\
        --vela target/aarch64-unknown-linux-musl/release/vela-drm \\
        --fonts assets/fonts --out target/ramdisk/vela-recovery.img
    python tools/pack-recovery.py --selftest
"""

from __future__ import annotations

import argparse
import hashlib
import os
import re
import struct
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import bootimage  # noqa: E402
import cpio  # noqa: E402

# where init looks for its configuration, in the order it matters
INIT_RC = ("init.rc", "system/etc/init/hw/init.rc")

FONTS = (
    "MiSans-Regular.ttf",
    "MiSans-Medium.ttf",
    "MiSans-Semibold.ttf",
    "JetBrainsMono-Regular.ttf",
)

# services and commands that start the stock recovery program
RECOVERY_SERVICE = re.compile(
    r"^\s*service\s+(recovery|recovery_main|recovery_ui|recovery_fastboot)\b",
    re.MULTILINE,
)
RECOVERY_START = re.compile(
    r"^\s*start\s+(recovery|recovery_main|recovery_ui)\b", re.MULTILINE
)

LAUNCHER = """#!/system/bin/sh
# Vela launcher. A recovery boot has no terminal and often no adb, so every
# fact that explains a black screen goes into a log the next boot can read.
# /metadata is not always mounted this early, so /tmp is the fallback: a log in
# the wrong place still beats no log at all.
export VELA_FONTS_DIR=/vela/fonts
VELA_ARGS="--run --seconds 0"
# The touch controller probes only once the panel has power, and the panel gets
# power when the stock recovery brings its own display up — measured: stopping
# recovery at 2 s leaves /dev/input with the power key and the haptics and no
# touchscreen at all, for the whole session. So let recovery run until a touch
# node shows up, and only then take the panel from it.
n=0
while [ $n -lt 40 ]; do
  if grep -qiE 'touch|fts|synaptics|goodix|focaltech|novatek|himax' \
      /sys/class/input/event*/device/name 2>/dev/null; then
    break
  fi
  sleep 1
  n=$((n+1))
done
# Taking the panel means stopping the stock recovery, and its adbd goes with
# it: on TWRP the gadget never comes back, so a product image has no adb after
# this point (measured). The log below is what replaces it.
stop recovery
LOG=/metadata/vela/vela-boot.log
# /metadata is where the log and the FBE key directory live; the stock recovery
# normally mounts it on its way up, and this image takes the panel before that
mkdir -p /metadata 2>/dev/null
mount -t ext4 /dev/block/by-name/metadata /metadata 2>/dev/null
mkdir -p /metadata/vela 2>/dev/null
if ! : >> $LOG 2>/dev/null; then
  LOG=/tmp/vela-boot.log
fi
{
  echo "=== vela launcher ==="
  echo "--- id ---"; id
  echo "--- /vela ---"; ls -l /vela /vela/fonts
  echo "--- drm ---"; ls -l /dev/dri
  echo "--- input ---"; ls -l /dev/input | head -20
  echo "--- mounts ---"; cat /proc/mounts | grep -E " /data | /metadata "
  echo "--- dmesg tail ---"; dmesg | tail -30
} >> $LOG 2>&1
/vela/vela-drm $VELA_ARGS >> $LOG 2>&1
echo "=== vela exit=$? ===" >> $LOG
dmesg | tail -30 >> $LOG 2>&1
"""


def vela_rc(
    trigger: str,
    stop_recovery: bool,
    launcher: bool = False,
    seclabel: str = "",
    usb_config: str = "",
) -> str:
    """The init fragment: when to start Vela, and whether to stop the stock
    recovery program first.

    `trigger` is an init trigger, e.g. `boot` or
    `property:init.svc.recovery=running`. Waiting for a property is how a
    recovery that loads the display modules itself is left to finish its work
    before Vela takes the panel.
    """
    lines = [
        "# Vela: the recovery program for this image.",
        "# Written by tools/pack-recovery.py; the stock init stays in charge.",
        "service vela /system/bin/sh /vela/start.sh"
        if launcher
        else "service vela /vela/vela-drm --run --seconds 0",
        "    class late_start",
        "    user root",
        "    group root",
        "    oneshot",
        "    disabled",
    ]
    if seclabel:
        # without a domain init refuses to start the service at all
        lines.append(f"    seclabel {seclabel}")
    lines += [
        "",
        f"on {trigger}",
        "    setenv VELA_FONTS_DIR /vela/fonts",
    ]
    # the launcher script owns these steps: it can sleep between them, which
    # init cannot, and it is the only place that can start adbd back up after
    # the stock recovery has taken the USB gadget down with it
    if not launcher:
        if stop_recovery:
            lines.append("    stop recovery")
        if usb_config:
            lines.append(f"    setprop sys.usb.config {usb_config}")
            lines.append("    start adbd")
    lines.append("    start vela")
    return "\n".join(lines) + "\n"


class PackError(Exception):
    pass


def sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def patch_ramdisk(
    entries: list[cpio.Entry],
    vela: bytes,
    fonts: dict[str, bytes],
    trigger: str = "boot",
    stop_recovery: bool = True,
    keep_recovery: bool = False,
    no_init: bool = False,
    launcher: bool = False,
    seclabel: str = "",
    usb_config: str = "",
    android_version: tuple[str, str] | None = None,
) -> tuple[list[cpio.Entry], list[str]]:
    """Return the patched archive and a list of what changed."""
    changes: list[str] = []
    by_name = {e.name.lstrip("./"): e for e in entries}

    if "init" not in by_name:
        raise PackError("this ramdisk has no /init; it cannot be a recovery ramdisk")
    # a modern recovery ramdisk keeps its real init config under system/etc;
    # the top level only holds the recovery-specific fragments it imports
    init_rc = None
    init_name = ""
    for candidate in INIT_RC:
        entry = by_name.get(candidate)
        if entry is not None and entry.is_file:
            init_rc, init_name = entry, candidate
            break
    if init_rc is None:
        # say what is in there: the usual reason is that this is not the
        # recovery ramdisk at all
        names = sorted(n for n in by_name if "/" not in n)[:20]
        raise PackError(
            "this ramdisk has none of "
            + ", ".join(INIT_RC)
            + " to hook into; top level holds: "
            + ", ".join(names)
        )
    if any(name == "vela" or name.startswith("vela/") for name in by_name):
        raise PackError("this ramdisk already carries /vela; pack from a stock image")

    # 1. the payload
    out = list(entries)
    out.append(cpio.Entry("vela", 0o040755, b""))
    out.append(cpio.Entry("vela/fonts", 0o040755, b""))
    out.append(cpio.Entry("vela/vela-drm", 0o100755, vela))
    changes.append(f"added /vela/vela-drm ({len(vela):,} bytes)")
    for name in FONTS:
        data = fonts.get(name)
        if data is None:
            raise PackError(f"missing font {name}")
        out.append(cpio.Entry(f"vela/fonts/{name}", 0o100644, data))
    changes.append(f"added /vela/fonts/ ({len(FONTS)} files)")

    # 1.5 the version properties the keymaster TA binds keys to. Not an init
    # fragment: a recovery session answers -62 without this even when the image
    # runs none of our programs, so `--no-init` must not skip it.
    out, prop_changes = apply_version_props(out, android_version)
    changes.extend(prop_changes)

    if no_init:
        # files only: nothing in the init configuration is touched, which is how
        # a broken init fragment is told apart from a broken ramdisk
        changes.append("init configuration left untouched")
        return out, changes

    # 2. our own init fragment
    if launcher:
        out.append(cpio.Entry("vela/start.sh", 0o100755, LAUNCHER.encode()))
        changes.append("added /vela/start.sh (logs to /metadata/vela or /tmp)")
    out.append(
        cpio.Entry(
            "init.vela.rc",
            0o100644,
            vela_rc(trigger, stop_recovery, launcher, seclabel, usb_config).encode(),
        )
    )
    changes.append(f"added /init.vela.rc (on {trigger})")

    # 3. import it from init.rc, after the last import that is already there
    text = init_rc.data.decode("utf-8", "replace")
    lines = text.splitlines()
    import_at = None
    for i, line in enumerate(lines):
        if line.strip().startswith("import "):
            import_at = i
    insert_at = (import_at + 1) if import_at is not None else 0
    lines.insert(insert_at, "import /init.vela.rc")
    changes.append(f"{init_name}: import /init.vela.rc at line {insert_at + 1}")
    new_init = ("\n".join(lines) + "\n").encode()
    out = [
        e
        if e is not init_rc
        else cpio.Entry(
            e.name, e.mode, new_init, e.uid, e.gid, e.mtime, e.nlink, e.ino
        )
        for e in out
    ]

    # 4. the stock recovery program must not fight for the panel
    if keep_recovery:
        changes.append("stock recovery service left alone")
    for i, entry in enumerate(out if not keep_recovery else []):
        if not entry.name.endswith(".rc") or not entry.is_file:
            continue
        text = entry.data.decode("utf-8", "replace")
        if not (RECOVERY_SERVICE.search(text) or RECOVERY_START.search(text)):
            continue
        changed = []
        for line in text.splitlines():
            if RECOVERY_SERVICE.match(line) or RECOVERY_START.match(line):
                changed.append("# vela-off: " + line)
            else:
                changed.append(line)
        new_text = ("\n".join(changed) + "\n").encode()
        if new_text != entry.data:
            out[i] = cpio.Entry(
                entry.name,
                entry.mode,
                new_text,
                entry.uid,
                entry.gid,
                entry.mtime,
                entry.nlink,
                entry.ino,
            )
            changes.append(f"{entry.name}: stock recovery start disabled")

    return out, changes


def apply_version_props(
    entries: list[cpio.Entry], version: tuple[str, str] | None
) -> tuple[list[cpio.Entry], list[str]]:
    if version is None:
        return entries, [
            "prop.default: NOT patched, keymaster will answer -62 "
            "(pass --android-version; the default is on since this bit us)"
        ]
    entries, changes = patch_version_props(entries, *version)
    if not changes:
        changes = ["prop.default: nothing to patch, the keymaster key may come back -62"]
    return entries, changes


def patch_version_props(
    entries: list[cpio.Entry], release: str, patch_level: str
) -> tuple[list[cpio.Entry], list[str]]:
    """Write Android's version numbers into the ramdisk's `prop.default`.

    The keymaster TA binds every key to `(OS_VERSION, OS_PATCHLEVEL)`, which the
    HAL reads off `ro.build.version.release` / `ro.build.version.security_patch`
    at boot. A recovery ramdisk usually carries the recovery build's own numbers
    (TWRP on this phone says `127` and `2099-12-31`), and the storage key then
    comes back as `-62 KEY_REQUIRES_UPGRADE` — measured, and the upgrade path
    does not take it either. Setting these two properties to what Android had is
    what makes `begin` succeed, so the packer writes them.
    """
    wanted = {
        "ro.build.version.release": release,
        "ro.build.version.release_or_codename": release,
        "ro.build.version.security_patch": patch_level,
        "ro.vendor.build.security_patch": patch_level,
        "ro.system_ext.build.version.security_patch": patch_level,
        "ro.product.build.version.security_patch": patch_level,
    }
    changes: list[str] = []
    out = list(entries)
    for i, entry in enumerate(out):
        name = entry.name.lstrip("./")
        if name not in ("prop.default", "default.prop") or not entry.is_file:
            continue
        text = entry.data.decode("utf-8", "replace")
        lines, touched = [], []
        for line in text.splitlines():
            key, _, value = line.partition("=")
            if key in wanted and value.strip() != wanted[key]:
                touched.append(f"{key}={value.strip()} -> {wanted[key]}")
                lines.append(f"{key}={wanted[key]}")
            else:
                lines.append(line)
        if not touched:
            continue
        new_text = ("\n".join(lines) + "\n").encode()
        out[i] = cpio.Entry(
            entry.name,
            entry.mode,
            new_text,
            entry.uid,
            entry.gid,
            entry.mtime,
            entry.nlink,
            entry.ino,
        )
        changes.append(f"{name}: " + "; ".join(touched))
    if not changes:
        changes.append(f"no prop.default to set {release} / {patch_level} in")
    return out, changes


def parse_android_version(text: str) -> tuple[str, str] | None:
    """`13:2023-12-01` -> `("13", "2023-12-01")`; empty means leave props alone."""
    text = text.strip()
    if not text:
        return None
    for sep in (":", ",", "/"):
        if sep in text:
            release, _, patch = text.partition(sep)
            release, patch = release.strip(), patch.strip()
            if not release or not re.fullmatch(r"\d{4}-\d{2}(-\d{2})?", patch):
                raise PackError(f"--android-version wants RELEASE:YYYY-MM-DD, got {text!r}")
            return release, patch
    raise PackError(f"--android-version wants RELEASE:YYYY-MM-DD, got {text!r}")


def pack(
    base: bytes,
    vela: bytes,
    fonts: dict[str, bytes],
    trigger: str = "boot",
    stop_recovery: bool = True,
    keep_recovery: bool = False,
    trim: bool = False,
    cmdline_append: str = "",
    pad_to: int = 0,
    no_init: bool = False,
    launcher: bool = False,
    seclabel: str = "",
    usb_config: str = "",
    android_version: tuple[str, str] | None = None,
) -> tuple[bytes, list[str], bootimage.BootImage]:
    image = bootimage.BootImage(base)
    ok, why = image.rebuildable()
    if not ok:
        raise PackError(why)
    raw, kind = cpio.decompress(image.ramdisk)
    entries = cpio.read(raw)
    patched, changes = patch_ramdisk(
        entries,
        vela,
        fonts,
        trigger,
        stop_recovery,
        keep_recovery,
        no_init,
        launcher,
        seclabel,
        usb_config,
        android_version,
    )
    new_ramdisk = cpio.compress(cpio.write(patched), kind)
    changes.append(
        f"ramdisk {kind}: {len(image.ramdisk):,} -> {len(new_ramdisk):,} bytes"
    )
    if cmdline_append:
        changes.append(f"cmdline += {cmdline_append}")
    if trim and image.tail:
        changes.append(
            f"dropped {len(image.tail):,} trailing bytes from the partition dump"
        )
    out = image.rebuild(new_ramdisk, trim, cmdline_append)
    if pad_to:
        # the slack a partition dump carries can be cut to fit, but never a
        # section that carries data
        sections_end = len(out) - (0 if trim else len(image.tail))
        if len(out) > pad_to:
            if pad_to < sections_end:
                raise PackError(
                    f"the sections alone are {sections_end:,} bytes, more than the {pad_to:,} they must fit"
                )
            changes.append(
                f"cut {len(out) - pad_to:,} bytes of partition slack to fit {pad_to:,}"
            )
            out = out[:pad_to]
        elif len(out) < pad_to:
            changes.append(f"padded to {pad_to:,} bytes with zeroes")
            out += b"\0" * (pad_to - len(out))
    return out, changes, image


# ---------------------------------------------------------------------------
# self test: synthetic images, patched and checked, no phone involved
# ---------------------------------------------------------------------------


def _ramdisk_entries(init_rc: str = "init.rc") -> list[cpio.Entry]:
    return [
        cpio.Entry("init", 0o100755, b"ELF-ish fake init"),
        cpio.Entry(init_rc, 0o100644, b"import /init.recovery.rc\n"),
        cpio.Entry(
            "init.recovery.rc",
            0o100644,
            b"service recovery /system/bin/recovery\n    oneshot\non boot\n    start recovery\n",
        ),
        cpio.Entry("system", 0o040755, b""),
        cpio.Entry("system/bin", 0o040755, b""),
        cpio.Entry("system/bin/recovery", 0o100755, b"stock recovery"),
        cpio.Entry(
            "prop.default",
            0o100644,
            b"ro.build.version.sdk=30\n"
            b"ro.build.version.release=127\n"
            b"ro.build.version.security_patch=2099-12-31\n",
        ),
    ]


def _synthetic_v3() -> bytes:
    page = 4096
    ramdisk = cpio.compress(cpio.write(_ramdisk_entries()), "gzip")
    kernel = b"KERNEL" * 600

    header = bytearray(page)
    header[0:8] = bootimage.MAGIC
    struct.pack_into("<I", header, 8, len(kernel))  # kernel_size
    struct.pack_into("<I", header, 12, len(ramdisk))  # ramdisk_size
    struct.pack_into("<I", header, 16, 0x1A000000)  # os_version
    struct.pack_into("<I", header, 20, 1580)  # header_size
    struct.pack_into("<I", header, 40, 3)  # header_version

    out = bytearray(header)
    out += kernel
    out += b"\0" * (-len(out) % page)
    out += ramdisk
    out += b"\0" * (-len(out) % page)
    return bytes(out)


def _synthetic_v2() -> tuple[bytes, bytes, bytes, bytes]:
    """A v2 image with a second stage and a dtb, to prove they survive."""
    page = 4096
    kernel = b"KERNEL" * 700
    second = b"SECOND" * 40
    dtb = b"DTB" * 90
    entries = _ramdisk_entries("system/etc/init/hw/init.rc")
    for name in ("system", "system/etc", "system/etc/init", "system/etc/init/hw"):
        entries.append(cpio.Entry(name, 0o040755, b""))
    ramdisk = cpio.compress(cpio.write(entries), "gzip")

    header = bytearray(page)
    header[0:8] = bootimage.MAGIC
    struct.pack_into("<I", header, 8, len(kernel))
    struct.pack_into("<I", header, 16, len(ramdisk))
    struct.pack_into("<I", header, 24, len(second))
    struct.pack_into("<I", header, 36, page)
    struct.pack_into("<I", header, 40, 2)
    struct.pack_into("<I", header, 1632, 0)  # no recovery_dtbo
    struct.pack_into("<I", header, 1644, 1660)
    struct.pack_into("<I", header, 1648, len(dtb))
    header[576:608] = b"\xAA" * 32  # an id that must not survive

    out = bytearray(header)
    for section in (kernel, ramdisk, second, dtb):
        out += section
        out += b"\0" * (-len(out) % page)
    return bytes(out), kernel, second, dtb


def selftest_v2() -> list[str]:
    image, kernel, second, dtb = _synthetic_v2()
    fonts = {name: f"font-{name}".encode() for name in FONTS}
    out, _changes, _parsed = pack(image, b"VELA BINARY", fonts)
    again = bootimage.BootImage(out)

    problems = []
    if again.version != 2:
        problems.append(f"version came back as {again.version}")
    if again.kernel != kernel:
        problems.append("the kernel changed")
    if again.second != second:
        problems.append("the second stage changed")
    if again.dtb != dtb:
        problems.append("the dtb changed")
    if again.image_id != b"\0" * 32:
        problems.append("the stale id was not cleared")
    raw, _kind = cpio.decompress(again.ramdisk)
    entries = {e.name: e for e in cpio.read(raw)}
    if "vela/vela-drm" not in entries:
        problems.append("the binary is missing from the v2 image")
    # this case uses the modern layout: no top level init.rc at all
    if "init.rc" in entries:
        problems.append("the v2 case should not carry a top level init.rc")
    modern = entries.get("system/etc/init/hw/init.rc")
    if modern is None:
        problems.append("the system init.rc is missing from the v2 image")
    elif "import /init.vela.rc" not in modern.data.decode():
        problems.append("the system init.rc does not import the Vela fragment")
    return problems


def selftest() -> int:
    fonts = {name: f"font-{name}".encode() for name in FONTS}
    out, changes, parsed = pack(
        _synthetic_v3(),
        b"VELA BINARY",
        fonts,
        android_version=("13", "2023-12-01"),
    )

    reparsed = bootimage.BootImage(out)
    raw, kind = cpio.decompress(reparsed.ramdisk)
    assert kind == "gzip", kind
    result = {e.name: e for e in cpio.read(raw)}

    problems = []
    if result.get("vela/vela-drm") is None:
        problems.append("the binary is missing from the ramdisk")
    elif result["vela/vela-drm"].data != b"VELA BINARY":
        problems.append("the binary came out wrong")
    elif result["vela/vela-drm"].mode & 0o777 != 0o755:
        problems.append("the binary is not executable")
    for name in FONTS:
        if f"vela/fonts/{name}" not in result:
            problems.append(f"font {name} is missing")
    if "init.vela.rc" not in result:
        problems.append("init.vela.rc is missing")
    if "import /init.vela.rc" not in result["init.rc"].data.decode():
        problems.append("init.rc does not import the Vela fragment")
    # every line that would start the stock program must now be a comment
    for line in result["init.recovery.rc"].data.decode().splitlines():
        if RECOVERY_SERVICE.match(line) or RECOVERY_START.match(line):
            problems.append(f"the stock recovery is still active: {line.strip()}")
    if result["system/bin/recovery"].data != b"stock recovery":
        problems.append("an untouched file changed")
    props = result.get("prop.default")
    if props is None:
        problems.append("prop.default vanished")
    else:
        text = props.data.decode()
        # the version a recovery build ships is exactly what the TA refuses
        if "ro.build.version.release=13" not in text:
            problems.append("ro.build.version.release was not set to Android's")
        if "ro.build.version.security_patch=2023-12-01" not in text:
            problems.append("ro.build.version.security_patch was not set to Android's")
        if "release=127" in text or "2099-12-31" in text:
            problems.append("the recovery build's own version survived")
    if not any("prop.default:" in line for line in changes):
        problems.append("the change log does not mention prop.default")
    if parsed.kernel != reparsed.kernel:
        problems.append("the kernel changed")
    problems += selftest_v2()

    for line in changes:
        print("  " + line)
    if problems:
        for p in problems:
            print("FAIL: " + p)
        return 1
    print(f"selftest ok (v3 + v2): {len(out):,} bytes, sha256 {sha256(out)[:16]}")
    return 0


# ---------------------------------------------------------------------------


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--inspect", metavar="IMAGE", help="print the header and exit")
    ap.add_argument("--base", metavar="IMAGE", help="the stock recovery image")
    ap.add_argument("--vela", metavar="BINARY", help="the aarch64 vela-drm binary")
    ap.add_argument("--fonts", metavar="DIR", help="directory with the four .ttf files")
    ap.add_argument("--out", metavar="IMAGE", help="where the packed image goes")
    ap.add_argument("--dry-run", action="store_true", help="report, do not write")
    ap.add_argument(
        "--start-on",
        # `boot` runs before hwservicemanager knows keymaster and before ueventd
        # has created the touchscreen node; waiting for the stock recovery to
        # be running is what puts both in place (measured on mars).
        default="property:init.svc.recovery=running",
        metavar="TRIGGER",
        help="init trigger that starts Vela, e.g. property:init.svc.recovery=running",
    )
    ap.add_argument(
        "--keep-recovery",
        action="store_true",
        help="leave the stock recovery service alone (use with --start-on and --stop-recovery)",
    )
    ap.add_argument(
        "--cmdline-append",
        default="",
        metavar="TEXT",
        help="append to the kernel command line, e.g. androidboot.mode=recovery",
    )
    ap.add_argument(
        "--pad-to",
        type=int,
        default=0,
        metavar="BYTES",
        help="pad the image to this size; some bootloaders only accept a partition-sized image",
    )
    ap.add_argument(
        "--seclabel",
        default="",
        metavar="LABEL",
        help="SELinux domain for the service, e.g. u:r:recovery:s0; init refuses to start it without one",
    )
    ap.add_argument(
        "--usb-config",
        default="",
        metavar="CONFIG",
        help="set sys.usb.config when Vela starts, e.g. mtp,adb",
    )
    ap.add_argument(
        "--launcher",
        action="store_true",
        help="start Vela through a shell script that logs to /metadata/vela",
    )
    ap.add_argument(
        "--no-init",
        action="store_true",
        help="add the files but leave every init configuration untouched",
    )
    ap.add_argument(
        "--trim",
        action="store_true",
        help="drop the slack a partition dump carries after the last section",
    )
    ap.add_argument(
        "--stop-recovery",
        action="store_true",
        help="stop the stock recovery program right before Vela starts",
    )
    ap.add_argument(
        "--android-version",
        default="13:2023-12-01",
        metavar="RELEASE:PATCH",
        help="Android's own ro.build.version.release and security_patch, e.g. 13:2023-12-01 "
        "(default); the keymaster TA binds the storage key to these, recovery builds carry "
        "their own numbers and the key then comes back -62 — measured",
    )
    ap.add_argument("--selftest", action="store_true", help="pack synthetic images")
    args = ap.parse_args()

    if args.selftest:
        return selftest()

    if args.inspect:
        with open(args.inspect, "rb") as f:
            blob = f.read()
        print(f"{args.inspect}: {len(blob):,} bytes, sha256 {sha256(blob)}")
        print(bootimage.BootImage(blob).describe())
        return 0

    if not (args.base and args.vela and args.fonts and args.out):
        ap.error(
            "--base, --vela, --fonts and --out are needed (or --inspect / --selftest)"
        )

    with open(args.base, "rb") as f:
        base = f.read()
    with open(args.vela, "rb") as f:
        vela = f.read()
    fonts = {}
    for name in FONTS:
        path = os.path.join(args.fonts, name)
        if not os.path.exists(path):
            raise SystemExit(f"missing font: {path}")
        with open(path, "rb") as f:
            fonts[name] = f.read()

    try:
        out, changes, image = pack(
            base,
            vela,
            fonts,
            trigger=args.start_on,
            stop_recovery=args.stop_recovery,
            keep_recovery=args.keep_recovery,
            trim=args.trim,
            cmdline_append=args.cmdline_append,
            pad_to=args.pad_to,
            no_init=args.no_init,
            launcher=args.launcher,
            seclabel=args.seclabel,
            usb_config=args.usb_config,
            android_version=parse_android_version(args.android_version),
        )
    except (PackError, bootimage.BootImageError, cpio.CpioError) as e:
        raise SystemExit(f"refused: {e}")

    print("base:")
    print("\n".join("  " + line for line in image.describe().split("\n")))
    print("changes:")
    for line in changes:
        print("  " + line)
    print(f"result: {len(out):,} bytes, sha256 {sha256(out)}")
    if args.dry_run:
        print("dry run: nothing written")
        return 0
    os.makedirs(os.path.dirname(os.path.abspath(args.out)), exist_ok=True)
    with open(args.out, "wb") as f:
        f.write(out)
    print(f"wrote {args.out}")
    print("next: fastboot boot this image; flashing it is a separate decision")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
