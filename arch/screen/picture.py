"""picture.py NAME: what the guest's screen shows, read from the memory its planes scan out, so it is
the driver's own flip that is seen and not what an emulator made of it. Leaves /pictures/NAME.png and
prints its size, whether a pointer is drawn over it, whether it is light or dark as a whole, and where
each block of the colors a page is known by is: its middle, and its first and last row.
"""

import ctypes
import fcntl
import mmap
import os
import struct
import sys
import zlib

COLORS = {
    "blue": (0x20, 0x60, 0xC0), "green": (0x20, 0xA0, 0x60), "orange": (0xC0, 0x60, 0x20),
    # what Firefox lights the choice at hand with, in a menu that is open
    "choice": (0x35, 0x84, 0xE4),
    # what Beet's own dark theme lies on, and nothing else on these machines does
    "beet": (0x17, 0x17, 0x1B),
}

card = os.open("/dev/dri/card0", os.O_RDWR)


def ask(number: int, layout: str, *values) -> tuple:
    """one of the drm's ioctls, its struct in and out"""
    data = bytearray(struct.pack(layout, *values))
    fcntl.ioctl(card, 3 << 30 | len(data) << 16 | ord("d") << 8 | number, data)
    return struct.unpack(layout, data)


def planes() -> list:
    """(width, height, pitch, handle) of what each lit plane shows"""
    # every kind of plane, the pointer's among them
    fcntl.ioctl(card, 1 << 30 | 16 << 16 | ord("d") << 8 | 0x0D, struct.pack("QQ", 2, 1))
    count = ask(0xB5, "QI4x", 0, 0)[1]
    ids = bytearray(4 * count)
    ask(0xB5, "QI4x", ctypes.addressof(ctypes.c_char.from_buffer(ids)), count)
    lit = []
    for plane in struct.unpack(f"{count}I", ids):
        shown = ask(0xB6, "6IQ", plane, 0, 0, 0, 0, 0, 0)[2]
        if shown:
            answer = ask(0xCE, "17I4x4Q", shown, *[0] * 20)
            lit.append((answer[1], answer[2], answer[9], answer[5]))
    return lit


def rows(width: int, height: int, pitch: int, handle: int) -> list:
    """the picture's rows, in rgb"""
    offset = ask(0x41, "QII", 0, handle, 0)[0]
    with mmap.mmap(card, pitch * height, mmap.MAP_SHARED, mmap.PROT_READ, offset=offset) as memory:
        shown = memory[:]
    made = []
    for start in range(0, pitch * height, pitch):
        row = shown[start:start + width * 4]
        rgb = bytearray(width * 3)
        rgb[0::3], rgb[1::3], rgb[2::3] = row[2::4], row[1::4], row[0::4]
        made.append(bytes(rgb))
    return made


def png(width: int, picture: list) -> bytes:
    def chunk(kind: bytes, data: bytes) -> bytes:
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", width, len(picture), 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(b"".join(b"\0" + row for row in picture))) + chunk(b"IEND", b""))


def main():
    lit = sorted(planes(), reverse=True)
    if not lit:
        sys.exit("nothing is lit")
    width, height, *_ = lit[0]
    picture = rows(*lit[0])
    with open(f"/pictures/{sys.argv[1]}.png", "wb") as file:
        file.write(png(width, picture))
    print(f"screen {width}x{height}", "pointer drawn" if len(lit) > 1 else "no pointer",
          "light" if sum(map(sum, picture)) > 128 * 3 * width * height else "dark")
    for name, color in COLORS.items():
        found = [(index, row) for index, row in enumerate(picture) if bytes(color) * 4 in row]
        if found:
            middle, row = found[len(found) // 2]
            left, right = row.index(bytes(color) * 4) // 3, row.rindex(bytes(color) * 4) // 3 + 3
            print(f"{name} at {(left + right) // 2},{middle} rows {found[0][0]}-{found[-1][0]}")


main()
