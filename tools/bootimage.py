"""An Android boot image: read it, look inside, write it back with a different
ramdisk and nothing else changed.

The header is copied byte for byte except for the two size fields a new ramdisk
invalidates, so a rebuild cannot quietly drop a field this file does not know
about. Images that cannot be rebuilt safely are refused with the reason instead
of being approximated:

* header v1 with a `recovery_dtbo` section: its offset is absolute, so a
  ramdisk that changes size would move it;
* header v4: it carries a signature and a vendor ramdisk, and this tool does
  not re-sign or re-lay those out.
"""

from __future__ import annotations

import struct

MAGIC = b"ANDROID!"
VENDOR_MAGIC = b"VNDRBOOT"

V3_PAGE_SIZE = 4096
V3_CMDLINE_OFFSET = 44
V3_CMDLINE_SIZE = 1536


class BootImageError(Exception):
    pass


def _u32(blob: bytes, at: int) -> int:
    return struct.unpack_from("<I", blob, at)[0]


def _u64(blob: bytes, at: int) -> int:
    return struct.unpack_from("<Q", blob, at)[0]


def _align(value: int, page: int) -> int:
    return (value + page - 1) // page * page


class BootImage:
    """A parsed boot image; `rebuild` puts a new ramdisk back in."""

    def __init__(self, blob: bytes) -> None:
        if len(blob) < 48:
            raise BootImageError("too short to be a boot image")
        self.blob = blob
        self.magic = blob[:8]
        if self.magic == VENDOR_MAGIC:
            raise BootImageError(
                "this is a vendor_boot image; the recovery program lives in the "
                "recovery image, not here"
            )
        if self.magic != MAGIC:
            raise BootImageError("not an Android boot image (bad magic)")

        # v3/v4 and v0-v2 disagree about what lives at 36 and 40, so the version
        # is decided by which reading makes a sane header
        version_field = _u32(blob, 40)
        header_v3 = _u32(blob, 20)
        if version_field in (3, 4) and 44 <= header_v3 <= 4096:
            self.version = version_field
            self.page_size = V3_PAGE_SIZE
            self.header_size = header_v3
            self.kernel_size = _u32(blob, 8)
            self.ramdisk_size = _u32(blob, 12)
            self.os_version = _u32(blob, 16)
            self.cmdline = _cstr(
                blob[V3_CMDLINE_OFFSET : V3_CMDLINE_OFFSET + V3_CMDLINE_SIZE]
            )
            self.second_size = 0
            self.dtb_size = 0
            self.recovery_dtbo_size = 0
            self.image_id = b""
        else:
            self.version = version_field if version_field in (0, 1, 2) else 0
            self.page_size = _u32(blob, 36)
            if self.page_size == 0:
                raise BootImageError("page size is zero")
            self.kernel_size = _u32(blob, 8)
            self.ramdisk_size = _u32(blob, 16)
            self.second_size = _u32(blob, 24)
            self.os_version = _u32(blob, 44) if self.version >= 1 else 0
            self.cmdline = _cstr(blob[64 : 64 + 512]) if self.version >= 1 else ""
            self.image_id = blob[576:608] if self.version >= 1 else b""
            self.header_size = (
                _u32(blob, 1644) if self.version >= 1 else self.page_size
            )
            self.recovery_dtbo_size = _u32(blob, 1632) if self.version >= 1 else 0
            self.dtb_size = _u32(blob, 1648) if self.version >= 2 else 0

        self._read_sections()

    # -- sections ---------------------------------------------------------
    def _read_sections(self) -> None:
        blob = self.blob
        page = self.page_size
        pos = _align(max(self.header_size, 1), page)
        self.kernel = self._take(pos, self.kernel_size, "kernel")
        pos = _align(pos + self.kernel_size, page)
        self.ramdisk = self._take(pos, self.ramdisk_size, "ramdisk")
        pos = _align(pos + self.ramdisk_size, page)
        self.second = b""
        self.dtb = b""
        if self.second_size:
            self.second = self._take(pos, self.second_size, "second")
            pos = _align(pos + self.second_size, page)
        if self.dtb_size:
            self.dtb = self._take(pos, self.dtb_size, "dtb")
            pos = _align(pos + self.dtb_size, page)
        # whatever follows is kept exactly as it was
        self.tail = blob[pos:]

    def _take(self, pos: int, size: int, what: str) -> bytes:
        end = pos + size
        if end > len(self.blob):
            raise BootImageError(
                f"{what} runs past the end of the image ({end} > {len(self.blob)})"
            )
        return self.blob[pos:end]

    # -- rebuild ----------------------------------------------------------
    def rebuildable(self) -> tuple[bool, str]:
        if self.version >= 4:
            return False, "header v4 carries a signature and a vendor ramdisk; this tool does not rebuild it"
        if self.recovery_dtbo_size:
            return False, "this image has a recovery_dtbo section at an absolute offset; a new ramdisk would move it"
        if self.version >= 3 and self.header_size > self.page_size:
            return False, f"header is {self.header_size} bytes, larger than one {self.page_size}-byte page"
        return True, ""

    def rebuild(
        self, ramdisk: bytes, trim: bool = False, cmdline_append: str = ""
    ) -> bytes:
        ok, why = self.rebuildable()
        if not ok:
            raise BootImageError(why)
        page = self.page_size
        header = bytearray(self.blob[: _align(max(self.header_size, 1), page)])
        # the two fields a new ramdisk invalidates
        if self.version >= 3:
            struct.pack_into("<I", header, 12, len(ramdisk))
        else:
            struct.pack_into("<I", header, 16, len(ramdisk))
            if self.version >= 1:
                # the id is a hash of the old contents; a stale one is worse
                # than none
                header[576:608] = b"\0" * 32

        if cmdline_append:
            # the command line is what tells init which mode this boot is; it
            # lives in the header, so it is rewritten in place
            if self.version >= 3:
                start, size = V3_CMDLINE_OFFSET, V3_CMDLINE_SIZE
            else:
                start, size = 64, 512
            current = self.cmdline.strip()
            line = (current + " " + cmdline_append).strip() if current else cmdline_append
            raw = line.encode()[: size - 1]
            header[start : start + size] = raw + b"\0" * (size - len(raw))
            self.cmdline = line

        out = bytearray()
        out += header
        out += self.kernel
        out += b"\0" * (_align(len(out), page) - len(out))
        out += ramdisk
        out += b"\0" * (_align(len(out), page) - len(out))
        for section in (self.second, self.dtb):
            if section:
                out += section
                out += b"\0" * (_align(len(out), page) - len(out))
        if not trim:
            out += self.tail
        return bytes(out)

    # -- reporting --------------------------------------------------------
    def describe(self) -> str:
        lines = [
            f"header version   {self.version}",
            f"page size        {self.page_size}",
            f"header size      {self.header_size}",
            f"kernel           {len(self.kernel):,} bytes",
            f"ramdisk          {len(self.ramdisk):,} bytes",
        ]
        if self.second:
            lines.append(f"second           {len(self.second):,} bytes")
        if self.dtb:
            lines.append(f"dtb              {len(self.dtb):,} bytes")
        if self.tail:
            lines.append(f"trailing bytes   {len(self.tail):,}")
        lines.append(f"os version       0x{self.os_version:08x}")
        if self.cmdline:
            lines.append(f"cmdline          {self.cmdline}")
        ok, why = self.rebuildable()
        lines.append(f"rebuildable      {'yes' if ok else 'no — ' + why}")
        return "\n".join(lines)


def _cstr(raw: bytes) -> str:
    return raw.split(b"\0", 1)[0].decode("utf-8", "replace")
