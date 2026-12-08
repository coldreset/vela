#!/usr/bin/env python3
"""Install a gzipped raw GSI through Android's DSU, with checks before the write.

Read-only until the final steps: it checks the device, the image size, free
space and the gzip header before pushing anything. The install itself is done by
`gsi_tool`, which owns the DSU partitions and its separate userdata.

    python tools/dsu-install.py target/dsu/lineage-...img.gz --check
    python tools/dsu-install.py target/dsu/lineage-...img.gz --yes
"""

import argparse
import hashlib
import os
import re
import struct
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_ADB = ROOT.parent / "tools" / "platform-tools" / "adb.exe"
TMP = ROOT / "target" / "adbtmp"
REMOTE = "/data/local/tmp/vela-dsu.img.gz"
USERDATA_BYTES = 8 * 1024**3


def run(args, **kw):
    return subprocess.run(args, text=True, encoding="utf-8", errors="replace", **kw)


def adb(adb_path, *args, **kw):
    return run([str(adb_path), *args], **kw)


def shell(adb_path, command, **kw):
    return adb(adb_path, "shell", command, **kw)


def need(adb_path, what, command):
    out = shell(adb_path, command, capture_output=True)
    text = (out.stdout + out.stderr).strip()
    if out.returncode != 0 or not text:
        fail(f"{what}: {text or 'no output'}")
    return text


def getprop(adb_path, name):
    return need(adb_path, f"getprop {name}", f"getprop {name}")


def gzip_raw_size(path):
    size = path.stat().st_size
    if size < 18:
        fail("file is too small to be gzip")
    with path.open("rb") as f:
        f.seek(-4, os.SEEK_END)
        raw = struct.unpack("<I", f.read(4))[0]
    return raw


def first_magic(path):
    import gzip

    with gzip.open(path, "rb") as f:
        return f.read(4)


def sha256(path):
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(8 * 1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def human(n):
    for unit in ("B", "KiB", "MiB", "GiB"):
        if n < 1024 or unit == "GiB":
            return f"{n:.1f} {unit}" if unit != "B" else f"{n} B"
        n /= 1024


def fail(message):
    print(f"error: {message}")
    sys.exit(2)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("image", type=Path)
    ap.add_argument("--adb", type=Path, default=DEFAULT_ADB)
    ap.add_argument("--userdata-gb", type=int, default=8)
    ap.add_argument("--check", action="store_true", help="only verify, do not push or install")
    ap.add_argument("--yes", action="store_true", help="actually install and reboot")
    ap.add_argument("--keep", action="store_true", help="keep the pushed .gz on the phone")
    args = ap.parse_args()

    image = args.image.resolve()
    if not image.exists():
        fail(f"missing {image}")
    if not args.adb.exists():
        fail(f"missing adb at {args.adb}")
    TMP.mkdir(parents=True, exist_ok=True)
    env = dict(os.environ)
    env["TMP"] = env["TEMP"] = str(TMP)

    size = image.stat().st_size
    raw_size = gzip_raw_size(image)
    magic = first_magic(image)
    digest = sha256(image)
    userdata = args.userdata_gb * 1024**3

    print(f"image     {image.name}")
    print(f"compressed{human(size)} · raw {human(raw_size)} · sha256 {digest}")
    print(f"magic     {magic.hex()} {'(sparse - not supported)' if magic == bytes.fromhex('3aff26ed') else '(raw)'}")
    if magic == bytes.fromhex("3aff26ed"):
        fail("this is a sparse image; convert it with simg2img first")
    if raw_size < 512 * 1024**2:
        fail("raw size looks wrong; refusing to install")

    adb_path = args.adb
    out = adb(adb_path, "devices", env=env, capture_output=True)
    if "device" not in out.stdout:
        fail(f"no adb device:\n{out.stdout}{out.stderr}")

    product = getprop(adb_path, "ro.product.device")
    model = getprop(adb_path, "ro.product.model")
    locked = getprop(adb_path, "ro.boot.flash.locked")
    state = getprop(adb_path, "ro.boot.verifiedbootstate")
    status = need(adb_path, "/system/bin/gsi_tool status", "/system/bin/gsi_tool status")
    df = need(adb_path, "df /data", "df -k /data")
    avail_kb = None
    for line in df.splitlines():
        fields = line.split()
        # on Android `df -k /data` resolves to the /storage/.../obb mount,
        # so take the first real block-device line instead of matching "$6"
        if len(fields) >= 6 and fields[0].startswith("/dev/"):
            avail_kb = int(fields[3])
            break
    if avail_kb is None:
        fail(f"cannot parse df:\n{df}")
    avail = avail_kb * 1024

    print(f"device    {model} · {product} · locked {locked} · boot {state}")
    print(f"dsu       {status.splitlines()[0] if status else '?'}")
    print(f"data      {human(avail)} free · need {human(raw_size + userdata + 2 * 1024**3)}")
    if locked != "0":
        fail("bootloader is locked; a custom GSI will not boot")
    if status.splitlines() and status.splitlines()[0] != "normal":
        fail("a DSU guest is already installed; run `gsi_tool wipe` first")
    if avail < raw_size + userdata + 2 * 1024**3:
        fail("not enough free space in /data")

    uid = need(adb_path, "root check", "su -c id")
    if "uid=0" not in uid:
        fail("root is required to install a GSI")

    if args.check:
        print("check ok: nothing was written")
        return
    if not args.yes:
        fail("refusing to write without --yes")

    print("pushing ...")
    pushed = adb(adb_path, "push", str(image), REMOTE, env=env)
    if pushed.returncode != 0:
        fail(f"push failed:\n{pushed.stdout}{pushed.stderr}")

    # gsi_tool reads the raw image from stdin; the pushed file is gzip, so
    # decompress it on the phone and pipe it in.
    install = (
        f"su -c '/system/bin/gzip -dc {REMOTE} | /system/bin/gsi_tool install "
        f"--no-reboot --gsi-size {raw_size} --userdata-size {userdata}'"
    )
    print("installing (this can take 10-20 minutes) ...")
    started = time.time()
    result = shell(adb_path, install, env=env)
    print(f"install exit {result.returncode} in {int(time.time() - started)}s")
    if result.returncode != 0:
        fail("gsi_tool install failed")

    status = need(adb_path, "/system/bin/gsi_tool status", "/system/bin/gsi_tool status")
    print(f"dsu       {status.replace(chr(10), ' · ')}")
    if "installed" not in status:
        fail("install finished but gsi_tool does not report `installed`")

    if not args.keep:
        shell(adb_path, f"rm -f {REMOTE}", env=env)
        print("removed the pushed .gz")

    print("enabling one-shot boot and rebooting ...")
    enabled = shell(adb_path, "su -c '/system/bin/gsi_tool enable -s'", env=env)
    if enabled.returncode != 0:
        fail(f"enable failed:\n{enabled.stdout}{enabled.stderr}")
    adb(adb_path, "reboot", env=env)
    print("rebooted. After one boot cycle, another reboot returns to stock.")


if __name__ == "__main__":
    main()
