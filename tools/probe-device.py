#!/usr/bin/env python3
"""Build a Vela device descriptor from a live Android phone (read-only).

Every value comes from properties, /proc, by-name or `lpdump`; nothing is
written. The output is the same TOML format `vela -d` already understands, so
a new phone becomes a fixture instead of a code change.

    python tools/probe-device.py --out fixtures/probe-mars.toml

Set ADB to the adb executable; root is used only for `lpdump` and block sizes.
"""

import argparse
import os
import re
import shlex
import shutil
import subprocess
import sys
from pathlib import Path

PROPS = [
    "ro.product.brand",
    "ro.product.model",
    "ro.product.device",
    "ro.product.marketname",
    "ro.soc.model",
    "ro.board.platform",
    "ro.build.version.incremental",
    "ro.boot.slot_suffix",
    "ro.boot.verifiedbootstate",
    "ro.boot.flash.locked",
    "ro.boot.dynamic_partitions",
    "ro.boot.virtual_ab",
    "ro.crypto.type",
    "ro.crypto.state",
]

MIB = 1024 * 1024


def adb_path() -> str:
    for candidate in (os.environ.get("ADB"), shutil.which("adb")):
        if candidate and Path(candidate).exists():
            return candidate
    raise SystemExit("adb not found; set ADB to the executable")


def shell(adb: str, command: str, root: bool = False) -> str:
    line = f"su -c {shlex.quote(command)}" if root else command
    proc = subprocess.run(
        [adb, "shell", line],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    if proc.returncode != 0:
        raise RuntimeError(f"{line}: {proc.stderr.strip() or proc.returncode}")
    return proc.stdout


def get_props(adb: str) -> dict[str, str]:
    text = shell(adb, "getprop")
    out: dict[str, str] = {}
    for line in text.splitlines():
        m = re.match(r"^\[([^\]]+)\]: \[(.*)\]$", line.strip())
        if m:
            out[m.group(1)] = m.group(2)
    return out


def cmdline(adb: str) -> dict[str, str]:
    out: dict[str, str] = {}
    try:
        text = shell(adb, "cat /proc/cmdline")
    except RuntimeError:
        return out
    for token in text.split():
        if "=" in token:
            key, value = token.split("=", 1)
            out[key] = value
    return out


def partition_sizes(adb: str) -> list[tuple[str, int]]:
    # by-name only has GPT/ufs partitions; logical names live in lpdump
    script = (
        'for f in /dev/block/by-name/*; do n=${f##*/}; '
        's=$(blockdev --getsize64 "$f" 2>/dev/null) || continue; '
        'echo "$n $s"; done'
    )
    out = []
    for line in shell(adb, script, root=True).splitlines():
        fields = line.split()
        if len(fields) == 2 and fields[1].isdigit():
            name = fields[0]
            # by-name also exposes whole-disk aliases; they would double-count
            if re.fullmatch(r"sd[a-z]|mmcblk\d+|nvme\d+n\d+", name):
                continue
            out.append((name, int(fields[1])))
    return out


def lpdump(adb: str) -> str:
    try:
        return shell(adb, "lpdump", root=True)
    except RuntimeError:
        return ""


def logical_partitions(text: str) -> tuple[bool, list[tuple[str, int]], int]:
    """(virtual_ab, [(name, bytes)], physical_end_bytes)."""
    virtual_ab = "virtual_ab_device" in text
    parts: list[tuple[str, int]] = []
    name = None
    logical_end = 0
    phys_end = 0
    for raw in text.splitlines():
        line = raw.strip()
        if line.startswith("Name:"):
            if name and logical_end:
                parts.append((name, (logical_end + 1) * 512))
            name = line.split(":", 1)[1].strip()
            logical_end = 0
        elif name:
            m = re.match(r"^(\d+)\s*\.\.\s*(\d+)\s+linear\s+\S+\s+(\d+)$", line)
            if m:
                start, end, physical = (int(g) for g in m.groups())
                logical_end = max(logical_end, end)
                phys_end = max(phys_end, (physical + end - start + 1) * 512)
    if name and logical_end:
        parts.append((name, (logical_end + 1) * 512))
    return virtual_ab, parts, phys_end


def data_free(adb: str) -> int:
    text = shell(adb, "df -k /data")
    for line in text.splitlines():
        fields = line.split()
        if len(fields) >= 6 and fields[3].isdigit() and fields[4].endswith("%"):
            return int(fields[3]) * 1024
    return 0


def vbmeta_flags(adb: str, slot: int) -> int | None:
    name = "vbmeta_b" if slot == 1 else "vbmeta_a"
    text = shell(
        adb,
        f"dd if=/dev/block/by-name/{name} bs=1 count=124 2>/dev/null | od -An -tx1",
        root=True,
    )
    try:
        raw = bytes(int(token, 16) for token in text.split())
    except ValueError:
        return None
    if len(raw) < 124 or raw[:4] != b"AVB0":
        return None
    return int.from_bytes(raw[120:124], "big")


def pick(props: dict[str, str], *keys: str) -> str:
    for key in keys:
        value = props.get(key, "").strip()
        if value:
            return value
    return ""


def human(bytes_: int) -> str:
    if bytes_ % MIB == 0:
        return f"{bytes_ // MIB}M"
    return str(bytes_)


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--out", type=Path, help="write TOML here instead of stdout")
    ap.add_argument("--no-lpdump", action="store_true", help="skip the root lpdump read")
    args = ap.parse_args()

    adb = adb_path()
    props = get_props(adb)
    cmd = cmdline(adb)
    sizes = partition_sizes(adb)
    dump = "" if args.no_lpdump else lpdump(adb)
    virt, logicals, phys_end = logical_partitions(dump)

    slot_suffix = pick(props, "ro.boot.slot_suffix") or cmd.get("androidboot.slot_suffix", "")
    ab = slot_suffix in ("_a", "_b")
    active_slot = 1 if slot_suffix == "_b" else 0
    locked = props.get("ro.boot.flash.locked") == "1"
    verified = pick(props, "ro.boot.verifiedbootstate")
    avb = locked and verified == "green"
    fbe = props.get("ro.crypto.type") == "file"
    brand = pick(props, "ro.product.brand")
    market = pick(props, "ro.product.marketname", "ro.product.model")
    model = f"{brand} {market}".strip() or pick(props, "ro.product.model")

    by_name = dict(sizes)
    super_size = by_name.get("super", 0)
    super_free = max(0, super_size - phys_end) if super_size and dump else 0
    flags = vbmeta_flags(adb, active_slot)
    flags_line = (
        f"vbmeta_flags  = 0x{flags:x}"
        if flags is not None
        else "# vbmeta flags unavailable"
    )

    lines = [
        "# Generated by tools/probe-device.py from a live phone; read-only.",
        "",
        f"codename      = {pick(props, 'ro.product.device')}",
        f"model         = {model}",
        f"soc           = {pick(props, 'ro.soc.model', 'ro.board.platform')}",
        f"firmware      = {pick(props, 'ro.build.version.incremental')}",
        "",
        f"ab            = {'true' if ab else 'false'}",
        f"virtual_ab    = {'true' if virt else 'false'}",
        f"slots         = {2 if ab else 1}",
        f"avb           = {'true' if avb else 'false'}",
        f"fbe           = {'true' if fbe else 'false'}",
        flags_line,
        "",
        f"super_free    = {super_free}",
        f"data_free     = {data_free(adb)}",
        "",
        f"active_slot   = {active_slot}",
        "boot_count    = 0",
        "max_boot_count = 5",
        "",
    ]
    for name, size in sorted(sizes):
        lines.append(f"[partition {name}]")
        lines.append(f"size = {human(size)}")
        lines.append("")
    for name, size in sorted(logicals):
        if name in by_name:
            continue
        lines.append(f"[partition {name}]")
        lines.append(f"size = {size}")
        lines.append("logical = true")
        lines.append("")

    text = "\n".join(lines)
    if args.out:
        args.out.parent.mkdir(parents=True, exist_ok=True)
        args.out.write_text(text, encoding="utf-8", newline="\n")
        print(f"{args.out} · {len(sizes)} partitions · {len(logicals)} logical")
    else:
        sys.stdout.write(text)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
