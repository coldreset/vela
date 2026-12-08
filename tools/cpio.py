"""cpio `newc` archives and the compression a boot ramdisk arrives in.

Pure Python for the parts that matter (gzip and uncompressed), with `lz4` and
`zstd` shelled out to when they are installed — a ramdisk compressed with
either cannot be rewritten without them, and saying so is better than writing
something that will not boot.
"""

from __future__ import annotations

import bz2
import gzip
import io
import lzma
import os
import shutil
import struct
import subprocess
import zlib

MAGIC = b"070701"
TRAILER = "TRAILER!!!"


class CpioError(Exception):
    pass


class Entry:
    """One archive member: a file, a directory or a symlink."""

    __slots__ = ("name", "mode", "data", "uid", "gid", "mtime", "nlink", "ino")

    def __init__(
        self,
        name: str,
        mode: int,
        data: bytes = b"",
        uid: int = 0,
        gid: int = 0,
        mtime: int = 0,
        nlink: int = 1,
        ino: int = 0,
    ) -> None:
        self.name = name
        self.mode = mode
        self.data = data
        self.uid = uid
        self.gid = gid
        self.mtime = mtime
        self.nlink = nlink
        self.ino = ino

    @property
    def is_dir(self) -> bool:
        return (self.mode & 0o170000) == 0o040000

    @property
    def is_symlink(self) -> bool:
        return (self.mode & 0o170000) == 0o120000

    @property
    def is_file(self) -> bool:
        return (self.mode & 0o170000) == 0o100000

    def __repr__(self) -> str:  # pragma: no cover - debugging aid
        return f"Entry({self.name!r}, mode={self.mode:o}, {len(self.data)} bytes)"


def _pad(n: int) -> int:
    return (-n) % 4


def read(blob: bytes) -> list[Entry]:
    """Parse a `newc` archive into entries, trailer included as the end."""
    out: list[Entry] = []
    pos = 0
    while pos < len(blob):
        if blob[pos : pos + 6] != MAGIC:
            raise CpioError(f"not a newc header at {pos}")
        fields = blob[pos + 6 : pos + 110]
        if len(fields) < 104:
            raise CpioError("truncated header")
        values = [int(fields[i * 8 : i * 8 + 8], 16) for i in range(13)]
        (
            ino,
            mode,
            uid,
            gid,
            nlink,
            mtime,
            size,
            _devmajor,
            _devminor,
            _rdevmajor,
            _rdevminor,
            namesize,
            _check,
        ) = values
        name_start = pos + 110
        name = blob[name_start : name_start + namesize - 1].decode("utf-8", "replace")
        data_start = name_start + namesize
        data_start += _pad(data_start)
        data = blob[data_start : data_start + size]
        if len(data) < size:
            raise CpioError(f"{name}: truncated data")
        if name == TRAILER:
            break
        out.append(
            Entry(name, mode, data, uid=uid, gid=gid, mtime=mtime, nlink=nlink, ino=ino)
        )
        pos = data_start + size
        pos += _pad(pos)
    return out


def write(entries: list[Entry]) -> bytes:
    """Serialise entries back into a `newc` archive."""
    buf = io.BytesIO()
    ino = 1
    for e in entries:
        name = e.name.encode("utf-8") + b"\0"
        header = MAGIC + b"".join(
            f"{value:08X}".encode()
            for value in (
                e.ino or ino,
                e.mode,
                e.uid,
                e.gid,
                e.nlink,
                e.mtime,
                len(e.data),
                0,
                0,
                0,
                0,
                len(name),
                0,
            )
        )
        buf.write(header)
        buf.write(name)
        buf.write(b"\0" * _pad(buf.tell()))
        buf.write(e.data)
        buf.write(b"\0" * _pad(buf.tell()))
        ino += 1
    # the trailer is what tells a reader to stop
    name = TRAILER.encode() + b"\0"
    buf.write(MAGIC + b"".join(f"{value:08X}".encode() for value in (0,) * 11) + f"{len(name):08X}".encode() + f"{0:08X}".encode())
    buf.write(name)
    buf.write(b"\0" * _pad(buf.tell()))
    return buf.getvalue()


# ---------------------------------------------------------------------------
# compression
# ---------------------------------------------------------------------------

KINDS = ("none", "gzip", "lz4", "lz4-legacy", "zstd", "xz", "lzma", "bzip2")


def detect(blob: bytes) -> str:
    if blob.startswith(MAGIC):
        return "none"
    if blob.startswith(b"\x1f\x8b"):
        return "gzip"
    if blob.startswith(b"\x28\xb5\x2f\xfd"):
        return "zstd"
    if blob.startswith(b"\x04\x22\x4d\x18"):
        return "lz4"
    if blob.startswith(b"\x02\x21\x4c\x18"):
        return "lz4-legacy"
    if blob.startswith(b"\xfd7zXZ\x00"):
        return "xz"
    if blob.startswith(b"\x5d\x00\x00"):
        return "lzma"
    if blob.startswith(b"BZh"):
        return "bzip2"
    raise CpioError("unknown ramdisk compression")


def decompress(blob: bytes) -> tuple[bytes, str]:
    """Return the raw cpio and the kind it came in."""
    kind = detect(blob)
    if kind == "none":
        return blob, kind
    if kind == "gzip":
        return zlib.decompress(blob, 16 + zlib.MAX_WBITS), kind
    if kind in ("lz4", "lz4-legacy"):
        tool = shutil.which("lz4")
        if not tool:
            raise CpioError("this ramdisk is lz4 and lz4 is not installed")
        out = subprocess.run(
            [tool, "-d", "-c"], input=blob, capture_output=True, check=True
        )
        return out.stdout, kind
    if kind == "zstd":
        tool = shutil.which("zstd")
        if not tool:
            raise CpioError("this ramdisk is zstd and zstd is not installed")
        out = subprocess.run(
            [tool, "-d", "-c", "-q"], input=blob, capture_output=True, check=True
        )
        return out.stdout, kind
    if kind == "xz":
        return lzma.decompress(blob), kind
    if kind == "lzma":
        return lzma.decompress(blob, format=lzma.FORMAT_ALONE), kind
    if kind == "bzip2":
        return bz2.decompress(blob), kind
    raise CpioError(f"cannot decompress {kind}")


def compress(raw: bytes, kind: str) -> bytes:
    """Put the archive back into the compression it came in."""
    if kind == "none":
        return raw
    if kind == "gzip":
        out = io.BytesIO()
        with gzip.GzipFile(fileobj=out, mode="wb", compresslevel=6, mtime=0) as f:
            f.write(raw)
        return out.getvalue()
    if kind in ("lz4", "lz4-legacy"):
        tool = shutil.which("lz4")
        if not tool:
            raise CpioError("this ramdisk is lz4 and lz4 is not installed")
        args = [tool, "-9", "-c"] if kind == "lz4" else [tool, "-9", "-l", "-c"]
        out = subprocess.run(args, input=raw, capture_output=True, check=True)
        return out.stdout
    if kind == "zstd":
        tool = shutil.which("zstd")
        if not tool:
            raise CpioError("this ramdisk is zstd and zstd is not installed")
        out = subprocess.run(
            [tool, "-19", "-c", "-q"], input=raw, capture_output=True, check=True
        )
        return out.stdout
    if kind == "xz":
        return lzma.compress(raw, format=lzma.FORMAT_XZ)
    if kind == "lzma":
        return lzma.compress(raw, format=lzma.FORMAT_ALONE)
    if kind == "bzip2":
        return bz2.compress(raw)
    raise CpioError(f"cannot compress {kind}")
