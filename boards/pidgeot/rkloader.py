"""Merges U-Boot's maskrom images into the Rockchip boot loader `rkdeveloptool db` sends.

    python3 -I rkloader.py <usb471.bin> <usb472.bin> <out>
    python3 -I rkloader.py --list <loader>   check the CRC and list the entries

The format is the one rkbin's boot_merger writes and rkdeveloptool's CRKBoot
reads: a header, one entry per image, the images each padded to 2 KiB, then a
CRC32 of everything before it. `db` sends the 471 entries (DDR init) then the
472 entries (SPL, BL31 and U-Boot) to the BootROM as they are, so RC4 is off,
as rkbin's RK3326 ini sets with `RC4_OFF`. The release time is
SOURCE_DATE_EPOCH, so a rebuild is byte for byte the same.
"""

import os
import struct
import sys
import time

TAG = 0x544F4F42  # "BOOT"
MERGER_VERSION = 0x01030000
# boot_merger's chip type for RK3326, "3326" as big-endian ascii
CHIP_RK3326 = 0x33333236
ENTRY_471, ENTRY_472 = 1, 2
ENTRY_ALIGN = 2048
HEADER = struct.Struct("<IHII HBBBBB I BIB BIB BIB BB 57s")
ENTRY = struct.Struct("<BI40sIII")
# the delay after the DDR init entry, as rkbin's RK3326 ini sets
DDR_DELAY_MS = 1


def crc32_rk(data: bytes) -> int:
    """boot_merger's CRC32: MSB first, polynomial 0x04C10DB7, no reflection or final xor."""
    table = []
    for i in range(256):
        crc = i << 24
        for _ in range(8):
            crc = ((crc << 1) ^ 0x04C10DB7) if crc & 0x80000000 else (crc << 1)
        table.append(crc & 0xFFFFFFFF)
    crc = 0
    for byte in data:
        crc = ((crc << 8) & 0xFFFFFFFF) ^ table[(crc >> 24) ^ byte]
    return crc


def padded(data: bytes) -> bytes:
    return data + bytes(-len(data) % ENTRY_ALIGN)


def entry(kind: int, name: str, offset: int, size: int, delay: int) -> bytes:
    return ENTRY.pack(ENTRY.size, kind, name.encode("utf-16-le").ljust(40, b"\0"), offset, size, delay)


def merge(usb471: bytes, usb472: bytes, epoch: int) -> bytes:
    released = time.gmtime(epoch)
    data471, data472 = padded(usb471), padded(usb472)
    offset471 = HEADER.size + 2 * ENTRY.size
    offset472 = offset471 + len(data471)
    header = HEADER.pack(
        TAG, HEADER.size, 0, MERGER_VERSION,
        released.tm_year, released.tm_mon, released.tm_mday,
        released.tm_hour, released.tm_min, released.tm_sec,
        CHIP_RK3326,
        1, HEADER.size, ENTRY.size,
        1, HEADER.size + ENTRY.size, ENTRY.size,
        0, HEADER.size + 2 * ENTRY.size, ENTRY.size,
        0, 1,  # unsigned, RC4 off
        bytes(57),
    )
    body = (
        header
        + entry(ENTRY_471, "usb471", offset471, len(data471), DDR_DELAY_MS)
        + entry(ENTRY_472, "usb472", offset472, len(data472), 0)
        + data471
        + data472
    )
    return body + struct.pack("<I", crc32_rk(body))


def entries(loader: bytes) -> list:
    """Each entry's kind, name and size, refusing a loader `db` would refuse."""
    body, crc = loader[:-4], struct.unpack("<I", loader[-4:])[0]
    if crc32_rk(body) != crc:
        raise SystemExit("refused: the loader's CRC does not match")
    fields = HEADER.unpack_from(loader)
    if fields[0] != TAG:
        raise SystemExit("refused: not a Rockchip boot loader")
    count471, offset471, count472, offset472 = fields[11], fields[12], fields[14], fields[15]
    found = []
    for kind, count, offset in ((ENTRY_471, count471, offset471), (ENTRY_472, count472, offset472)):
        for i in range(count):
            _, entry_kind, name, data_offset, size, delay = ENTRY.unpack_from(loader, offset + i * ENTRY.size)
            if entry_kind != kind or data_offset + size > len(body):
                raise SystemExit("refused: a malformed entry")
            found.append((kind, name.decode("utf-16-le").rstrip("\0"), size, delay))
    return found


def main() -> None:
    if sys.argv[1] == "--list":
        with open(sys.argv[2], "rb") as file:
            for kind, name, size, delay in entries(file.read()):
                code = "471" if kind == ENTRY_471 else "472"
                print(f"{code} {name} {size} bytes, {delay} ms")
        return
    usb471, usb472, out = sys.argv[1:4]
    with open(usb471, "rb") as file:
        data471 = file.read()
    with open(usb472, "rb") as file:
        data472 = file.read()
    epoch = int(os.environ["SOURCE_DATE_EPOCH"])
    with open(out, "wb") as file:
        file.write(merge(data471, data472, epoch))


if __name__ == "__main__":
    main()
