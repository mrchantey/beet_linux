"""Bounded QEMU boot of a built image, reporting the guest's readiness line.

A `QemuDirect` board is QEMU's own `virt` machine. An `RpiNetboot` board is its
`raspi3b`, given the files the Pi's firmware loads: the same kernel, device tree
and userspace with no Ethernet, which QEMU does not emulate.

The built images are only ever read: a root disk boots from a throwaway qcow2
overlay and the data partition from a fresh blank disk, both deleted on exit.

A guest boots with `beet.smoke`, powering off once it reports. Given steps it
boots without and stays up: each step runs in turn once the guest is ready, over
QEMU's control channel, and the last one stops it.

wait:<regex>          until a line of the console matches, from the last one waited for on
screenshot:<name>     the guest's screen, as <log dir>/<name>.png
shows:<rrggbb>        until the guest's screen shows that color anywhere, printing the
                      seconds it took
hides:<rrggbb>        until it shows that color nowhere, printing the same
beside:<rrggbb>,<rrggbb>  until each shows and the first lies wholly left of the second
above:<rrggbb>,<rrggbb>   the same, the first wholly above the second
cells:<file>,<screen>,<x>,<y>,<width>,<height>  that a terminal shows a screen of a file
                      `tmux capture-pane -e` recorded, its first cell at <x>,<y> and each of
                      that size: a character in a style is one picture wherever it is, and no
                      two are the same
type:<text>           a line typed on the console, which a recovery shell reads
key:<qcode>[-<qcode>..]  press keys together and release them, ie `a` or
                      `ctrl-alt-f2`
keys:<text>           a line typed on the guest's own keyboard, a key a character
move:<x>,<y>          the pointer, each from 0 to 32767 across the screen
point:<rrggbb>        the pointer, at the middle of that color on the screen
click:<button>        press and release a pointer's button, ie `left`

exit 0: BEET_READY, then a clean power off or every step passed
exit 3: BEET_FAILED, with the failed units and their journal
exit 4: no readiness line before the timeout, with the last serial lines
exit 5: QEMU stopped before a readiness line, ie a kernel panic
exit 6: ready, but no clean power off
exit 7: ready, but a step failed
"""

import argparse
import collections
import json
import re
import selectors
import socket
import subprocess
import sys
import tempfile
import time
from pathlib import Path

SHUTDOWN_GRACE = 60
# seconds one step may take, a guest without KVM being slow
STEP_TIMEOUT = 60
# seconds between one key and the next, as a person's are apart: QEMU's keyboard holds 64 events the
# guest's kernel has yet to take, 16 keys, and forgets them all where more come first
KEY_GAP = 0.05
# the keys of a US keyboard that are not named by the character they type, alone and with shift
KEYS = {" ": "spc", ".": "dot", ",": "comma", "/": "slash", "-": "minus", "=": "equal", ";": "semicolon",
        "'": "apostrophe", "\n": "ret", "\t": "tab"}
SHIFTED_KEYS = {":": ";", "_": "-", "+": "=", "?": "/", '"': "'", ">": ".", "<": ",", "$": "4", "&": "7", "*": "8"}
# serial lines worth showing in a bounded report
REPORT_PREFIXES = ("diag ", "BEET_", "Kernel panic", "reboot: ")


# the virtio device behind each device a fragment asks the guest for
DEVICES = {"Screen": "virtio-gpu-pci", "Keyboard": "virtio-keyboard-pci", "Pointer": "virtio-tablet-pci"}
# the same on the emulated Pi's USB port, whose display hardware QEMU has none of, so its screen is
# the board's alone to show
USB_DEVICES = {"Keyboard": "usb-kbd", "Pointer": "usb-tablet"}


def virt(args: argparse.Namespace, command_line: str, tmp: Path) -> list:
    """the `virt` machine over a throwaway root overlay and a blank data disk"""
    root = tmp / "root.qcow2"
    data = tmp / "data.qcow2"
    qemu_img = ["qemu-img", "create", "-q", "-f", "qcow2"]
    subprocess.run([*qemu_img, "-F", "raw", "-b", str(args.images / "rootfs.ext4"), str(root)], check=True)
    subprocess.run([*qemu_img, str(data), "256M"], check=True)
    return [
        "qemu-system-aarch64", "-M", "virt", "-cpu", "cortex-a53", "-smp", "2", "-m", "1024",
        "-display", "none", "-serial", "stdio", "-monitor", "none", "-no-reboot", "-nic", "none",
        "-kernel", str(args.images / "Image"),
        "-append", command_line,
        "-drive", f"file={root},if=virtio,format=qcow2",
        "-drive", f"file={data},if=virtio,format=qcow2",
        *(arg for device in args.device for arg in ("-device", DEVICES[device])),
    ]


def raspi3b(args: argparse.Namespace, command_line: str, tmp: Path) -> list:
    """the `raspi3b` machine from RAM, its second serial port the mini UART the board's console is

    Arming the SoC's watchdog resets this machine at once, so systemd leaves it alone here. Its USB hub
    drops off and returns every few seconds, so the kernel says only its warnings and worse on the
    console, or a line of the report has the hub's in it. `--append loglevel=7` has them all.
    """
    userspace = args.images / "rootfs.cpio.zst"
    if args.damaged_userspace:
        # a zstd frame ends in the checksum of what it holds
        damaged = bytearray(userspace.read_bytes())
        damaged[-1] ^= 1
        userspace = tmp / userspace.name
        userspace.write_bytes(damaged)
    return [
        "qemu-system-aarch64", "-M", "raspi3b", "-display", "none", "-no-reboot", "-nic", "none",
        "-serial", "null", "-serial", "stdio", "-monitor", "none",
        "-kernel", str(args.images / "Image"),
        "-dtb", str(args.images / args.device_tree),
        "-initrd", str(userspace),
        "-append", f"loglevel=5 systemd.watchdog_sec=0 {command_line}",
        *(arg for device in args.device if device in USB_DEVICES for arg in ("-device", USB_DEVICES[device])),
    ]


MACHINES = {"QemuDirect": virt, "RpiNetboot": raspi3b}


class StepFailed(Exception):
    """a step the guest did not answer as asked"""


class Control:
    """QEMU's control channel, QMP over a unix socket"""

    def __init__(self, path: Path):
        self.sock = socket.socket(socket.AF_UNIX)
        self.sock.settimeout(STEP_TIMEOUT)
        self.sock.connect(str(path))
        self.lines = self.sock.makefile("r")
        self.lines.readline()
        self.run("qmp_capabilities")

    def run(self, command: str, **arguments) -> None:
        self.sock.sendall(json.dumps({"execute": command, "arguments": arguments}).encode() + b"\n")
        # events arrive between a command and its answer
        while "return" not in (answer := json.loads(self.lines.readline())):
            if "error" in answer:
                raise StepFailed(answer["error"]["desc"])

    def send(self, *events: dict) -> None:
        self.run("input-send-event", events=list(events))

    def key(self, key: str, down: bool) -> None:
        self.send({"type": "key", "data": {"down": down, "key": {"type": "qcode", "data": key}}})

    def press(self, *keys: str) -> None:
        """press keys together, in order, and release them"""
        for key in keys:
            self.key(key, True)
        for key in reversed(keys):
            self.key(key, False)
        time.sleep(KEY_GAP)

    def type(self, text: str) -> None:
        """type each character of a text"""
        for character in text:
            unshifted = SHIFTED_KEYS.get(character, character.lower())
            shift = () if unshifted == character else ("shift",)
            self.press(*shift, KEYS.get(unshifted, unshifted))


class Picture:
    """the PPM QEMU writes of a guest's screen"""

    def __init__(self, ppm: Path):
        # `P6`, the size and the greatest value, a line each, then three bytes a pixel
        _, size, _, self.pixels = ppm.read_bytes().split(b"\n", 3)
        self.width, self.height = map(int, size.split())

    def holds(self, color: str) -> bool:
        """whether any pixel is `rrggbb`"""
        return any(True for _ in self.places(color))

    def middle_of(self, color: str):
        """the middle of every pixel of `rrggbb`, `None` where there is none"""
        places = list(self.places(color))
        if not places:
            return None
        return tuple((min(axis) + max(axis)) // 2 for axis in zip(*places))

    def are_in_order(self, axis: int, first: str, second: str) -> bool:
        """whether both are shown, every pixel of `first` before any of `second` along `axis`"""
        ends, starts = ([place[axis] for place in self.places(color)] for color in (first, second))
        return bool(ends and starts) and max(ends) < min(starts)

    def cell(self, left: int, top: int, width: int, height: int) -> bytes:
        """the pixels of a part of the screen"""
        rows = ((top + row) * self.width + left for row in range(height))
        return b"".join(self.pixels[start * 3:(start + width) * 3] for start in rows)

    def places(self, color: str):
        """where each pixel of `rrggbb` is, row by row"""
        wanted, found = bytes.fromhex(color), -1
        while (found := self.pixels.find(wanted, found + 1)) != -1:
            if found % 3 == 0:
                row, column = divmod(found // 3, self.width)
                yield column, row


def recorded_cells(screen: dict):
    """the row, the column and what is drawn of each cell of a recorded screen, as wide as its longest row"""
    parts = [re.split(r"(\x1b\[[0-9;]*m)", line) for line in screen["rows"]]
    lengths = [sum(len(part) for part in line if not part.startswith("\x1b")) for line in parts]
    for row, (line, length) in enumerate(zip(parts, lengths)):
        style, column = (), 0
        for part in [*line, "\x1b[0m", " " * (max(lengths) - length)]:
            if part.startswith("\x1b"):
                codes = part[2:-1]
                style = () if codes in ("", "0") else (*style, codes)
                continue
            for character in part:
                # the cursor is drawn over whatever is there
                is_cursor = [column, row] == screen["cursor"]
                yield row, column, "cursor" if is_cursor else (character, style)
                column += 1


class Guest:
    """a running guest: its console, logged line by line, and its control channel"""

    def __init__(self, cmd: list, log_dir: Path, control: Path):
        self.start = time.monotonic()
        self.log_dir = log_dir
        self.log_path = log_dir / f"serial-{time.strftime('%Y%m%dT%H%M%S')}.log"
        self.log = open(self.log_path, "wb")
        self.tail = collections.deque(maxlen=30)
        # read but not yet taken
        self.pending = collections.deque()
        self.buffered = b""
        self.in_journal = False
        self.control_path = control
        self.proc = subprocess.Popen(
            [*cmd, "-qmp", f"unix:{control},server=on,wait=off"],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
        )
        self.sel = selectors.DefaultSelector()
        self.sel.register(self.proc.stdout, selectors.EVENT_READ)

    def elapsed(self) -> float:
        return time.monotonic() - self.start

    def lines(self, deadline: float):
        """take the console's lines as they arrive, until the deadline or QEMU ends"""
        while True:
            while self.pending:
                yield self.pending.popleft()
            if time.monotonic() >= deadline or not self.read():
                return

    def read(self, wait: float = 1) -> bool:
        """log and report what the console holds within `wait` seconds, false once QEMU ends"""
        if not self.sel.select(timeout=wait):
            return self.proc.poll() is None
        chunk = self.proc.stdout.read1(4096)
        self.log.write(chunk)
        self.buffered += chunk
        *lines, self.buffered = self.buffered.split(b"\n")
        for raw in lines:
            line = raw.decode(errors="replace").rstrip("\r")
            self.tail.append(line)
            self.pending.append(line)
            if line.startswith("BEET_JOURNAL_BEGIN"):
                self.in_journal = True
            if self.in_journal or line.startswith(REPORT_PREFIXES):
                print(f"{self.elapsed():6.1f}s {line}", flush=True)
            if line.startswith("BEET_JOURNAL_END"):
                self.in_journal = False
        return bool(chunk)

    def stop(self) -> int:
        if self.proc.poll() is None:
            self.proc.kill()
        self.log.close()
        return self.proc.wait()

    def screenshot(self, control: Control, name: str) -> None:
        """keep the guest's screen as it is"""
        control.run("screendump", filename=str(self.log_dir / f"{name}.png"), format="png")

    def picture(self, control: Control) -> Picture:
        """the guest's screen as it is"""
        ppm = self.log_dir / "look.ppm"
        control.run("screendump", filename=str(ppm))
        return Picture(ppm)

    def until(self, control: Control, holds, wanted: str) -> None:
        """wait until the screen `holds`, printing how long it took"""
        since = time.monotonic()
        while True:
            # the console is read meanwhile, since a guest whose console is full waits on it
            self.read(wait=0)
            if holds(self.picture(control)):
                break
            if time.monotonic() - since > STEP_TIMEOUT:
                self.screenshot(control, "failed")
                raise StepFailed(f"the screen never showed {wanted}")
            time.sleep(0.05)
        print(f"{self.elapsed():6.1f}s seen after {time.monotonic() - since:.2f}s", flush=True)

    def compare_cells(self, control: Control, file: str, name: str, x: str, y: str, width: str, height: str) -> None:
        """hold a terminal on the guest's screen to a recorded one"""
        [screen] = (screen for screen in json.loads(Path(file).read_text()) if screen["name"] == name)
        picture, x, y, width, height = self.picture(control), *map(int, (x, y, width, height))
        drawn, pictured, count = {}, {}, 0
        for row, column, cell in recorded_cells(screen):
            pixels = picture.cell(x + column * width, y + row * height, width, height)
            # two styles may leave a space the same
            is_blank = cell[0] == " "
            same = drawn.setdefault(cell, pixels) == pixels and (is_blank or pictured.setdefault(pixels, cell) == cell)
            if not same:
                self.screenshot(control, "failed")
                raise StepFailed(f"the cell at row {row}, column {column} is not {cell}")
            count += 1
        print(f"{self.elapsed():6.1f}s {count} cells match, {len(drawn)} characters by their style", flush=True)

    def move(self, control: Control, x: int, y: int) -> None:
        """put the pointer at a part of the screen"""
        control.send(*(
            {"type": "abs", "data": {"axis": axis, "value": position}} for axis, position in (("x", x), ("y", y))
        ))

    def drive(self, steps: list) -> None:
        """run each step in turn, raising on the first that fails"""
        control = Control(self.control_path)
        for step in steps:
            verb, _, value = step.partition(":")
            if verb == "wait":
                if not any(re.search(value, line) for line in self.lines(time.monotonic() + STEP_TIMEOUT)):
                    raise StepFailed(f"no line matching {value} within {STEP_TIMEOUT}s")
            elif verb == "type":
                self.proc.stdin.write(f"{value}\r".encode())
                self.proc.stdin.flush()
            elif verb == "screenshot":
                self.screenshot(control, value)
            elif verb == "shows":
                self.until(control, lambda picture: picture.holds(value), value)
            elif verb == "hides":
                self.until(control, lambda picture: not picture.holds(value), f"a picture without {value}")
            elif verb == "beside":
                self.until(control, lambda picture: picture.are_in_order(0, *value.split(",")), f"{value} side by side")
            elif verb == "above":
                self.until(control, lambda picture: picture.are_in_order(1, *value.split(",")), f"{value} one above the other")
            elif verb == "cells":
                self.compare_cells(control, *value.split(","))
            elif verb == "key":
                control.press(*value.split("-"))
            elif verb == "keys":
                control.type(value)
            elif verb == "click":
                for down in (True, False):
                    control.send({"type": "btn", "data": {"down": down, "button": value}})
            elif verb == "point":
                picture = self.picture(control)
                middle = picture.middle_of(value)
                if middle is None:
                    raise StepFailed(f"the screen shows no {value}")
                self.move(control, *(
                    round(position * 32767 / extent)
                    for position, extent in zip(middle, (picture.width, picture.height))
                ))
            elif verb == "move":
                self.move(control, *map(int, value.split(",")))
            else:
                raise StepFailed("no such step")
            print(f"{self.elapsed():6.1f}s step {step}", flush=True)


def boot(args: argparse.Namespace) -> int:
    with tempfile.TemporaryDirectory() as tmp:
        smoke = "" if args.step else "beet.smoke"
        command_line = " ".join(filter(None, [args.command_line, smoke, args.append]))
        cmd = MACHINES[args.boot](args, command_line, Path(tmp))
        args.log_dir.mkdir(parents=True, exist_ok=True)
        guest = Guest(cmd, args.log_dir, Path(tmp) / "qmp")
        try:
            return settle(guest, args.step, args.timeout)
        finally:
            guest.stop()
            print(f"serial log {guest.log_path}, {guest.elapsed():.0f}s")


def settle(guest: Guest, steps: list, timeout: int) -> int:
    """follow the guest to its readiness line, then through its steps or its power off"""
    readiness = None
    seen = []
    for line in guest.lines(time.monotonic() + timeout):
        seen.append(line)
        if line.startswith(("BEET_READY", "BEET_FAILED")):
            readiness = line.split()[0]
            break
    if readiness is None:
        print("last serial lines:\n  " + "\n  ".join(guest.tail))
        if guest.elapsed() >= timeout:
            print(f"no readiness line within {timeout}s")
            return 4
        print(f"QEMU exited with {guest.stop()} before a readiness line")
        return 5
    if readiness == "BEET_READY" and steps:
        # a step may wait for what the guest said as it started
        guest.pending.extendleft(reversed(seen))
        try:
            guest.drive(steps)
        except StepFailed as err:
            print(f"step failed: {err}")
            return 7
        return 0
    # to its end, so a failed boot's log is whole too
    for _ in guest.lines(time.monotonic() + SHUTDOWN_GRACE):
        pass
    if readiness == "BEET_FAILED":
        return 3
    if guest.stop() != 0 or not any(line.startswith("reboot: Power down") for line in guest.tail):
        print("ready, but the guest did not power off cleanly")
        return 6
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--boot", choices=MACHINES, required=True, help="the board's boot method")
    parser.add_argument("--command-line", required=True, help="the board's kernel command line")
    parser.add_argument("--device-tree", help="the board's device tree, among its images")
    parser.add_argument("--images", type=Path, required=True)
    parser.add_argument("--log-dir", type=Path, required=True)
    parser.add_argument("--append", default="", help="extra kernel command line arguments")
    parser.add_argument("--damaged-userspace", action="store_true", help="one bit of an `RpiNetboot` userspace's checksum changed, in a copy")
    parser.add_argument("--timeout", type=int, default=600, help="seconds before giving up on a readiness line")
    parser.add_argument("--device", choices=DEVICES, action="append", default=[], help="a device to give the guest")
    parser.add_argument("--step", action="append", default=[], help="what to do once ready, in order, see above")
    args = parser.parse_args()
    if args.damaged_userspace and args.boot != "RpiNetboot":
        parser.error("--damaged-userspace is a board's that boots from RAM")
    return boot(args)


if __name__ == "__main__":
    sys.exit(main())
