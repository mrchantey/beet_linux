"""Bounded QEMU boot of a built image, reporting the guest's readiness line.

A `QemuDirect` board is QEMU's own `virt` machine. An `RpiNetboot` board is its
`raspi3b`, given the files the Pi's firmware loads: the same kernel, device tree
and userspace with no Ethernet, which QEMU does not emulate.

The built images are only ever read: a root disk boots from a throwaway qcow2
overlay and the data partition from a fresh blank disk, both deleted on exit.

A guest boots with `beet.smoke`, powering off once it reports. Given steps it
boots with `beet.drive` in its place and stays up: each step runs in turn once
the guest is ready, over QEMU's control channel, and the last one stops it.

wait:<regex>          until a line of the console matches, from the last one waited for on
screenshot:<name>     the guest's screen, as <log dir>/<name>.png
pixel:<x>,<y>=<rrggbb>  refuse the last screenshot unless its pixel is that color
shows:<x>,<y>=<rrggbb>  until the screen's pixel is that color, printing the seconds it took
type:<text>           a line typed on the console, which a recovery shell reads
key:<qcode>           press and release a key, ie `a` or `ret`
move:<x>,<y>          the pointer, each from 0 to 32767 across the screen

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
import struct
import subprocess
import sys
import tempfile
import time
import zlib
from pathlib import Path

SHUTDOWN_GRACE = 60
# seconds one step may take, a guest without KVM being slow
STEP_TIMEOUT = 60
# serial lines worth showing in a bounded report
REPORT_PREFIXES = ("diag ", "BEET_", "Kernel panic", "reboot: ")


# the virtio device behind each device a fragment asks the guest for
DEVICES = {"Screen": "virtio-gpu-pci", "Keyboard": "virtio-keyboard-pci", "Pointer": "virtio-tablet-pci"}


def virt(images: Path, append: str, devices: list, tmp: Path) -> list:
    """the `virt` machine over a throwaway root overlay and a blank data disk"""
    root = tmp / "root.qcow2"
    data = tmp / "data.qcow2"
    qemu_img = ["qemu-img", "create", "-q", "-f", "qcow2"]
    subprocess.run([*qemu_img, "-F", "raw", "-b", str(images / "rootfs.ext4"), str(root)], check=True)
    subprocess.run([*qemu_img, str(data), "256M"], check=True)
    return [
        "qemu-system-aarch64", "-M", "virt", "-cpu", "cortex-a53", "-smp", "2", "-m", "1024",
        "-display", "none", "-serial", "stdio", "-monitor", "none", "-no-reboot", "-nic", "none",
        "-kernel", str(images / "Image"),
        "-append", f"root=/dev/vda ro console=ttyAMA0 {append}",
        "-drive", f"file={root},if=virtio,format=qcow2",
        "-drive", f"file={data},if=virtio,format=qcow2",
        *(arg for device in devices for arg in ("-device", DEVICES[device])),
    ]


def raspi3b(images: Path, append: str, devices: list, _tmp: Path) -> list:
    """the `raspi3b` machine from RAM, its second serial port the mini UART the board's console is

    Arming the SoC's watchdog resets this machine at once, so systemd leaves it alone here.
    """
    if devices:
        raise SystemExit(f"refused: the emulated raspi3b takes no {', '.join(devices)}")
    return [
        "qemu-system-aarch64", "-M", "raspi3b", "-display", "none", "-no-reboot", "-nic", "none",
        "-serial", "null", "-serial", "stdio", "-monitor", "none",
        "-kernel", str(images / "Image"),
        "-dtb", str(images / "bcm2837-rpi-3-b.dtb"),
        "-initrd", str(images / "rootfs.cpio.gz"),
        "-append", f"console=ttyS1,115200 systemd.watchdog_sec=0 {append}",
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


def pixel(png: Path, column: int, row: int) -> str:
    """one pixel of a PNG as `rrggbb`, of the 8 bit RGB QEMU writes"""
    data = png.read_bytes()
    chunks, at = {}, 8
    while at < len(data):
        size, kind = struct.unpack(">I4s", data[at : at + 8])
        chunks[kind] = chunks.get(kind, b"") + data[at + 8 : at + 8 + size]
        at += size + 12
    width, height, depth, color = struct.unpack(">IIBB", chunks[b"IHDR"][:10])
    if (depth, color) != (8, 2) or column >= width or row >= height:
        raise StepFailed(f"no pixel {column},{row} in {width}x{height}, depth {depth}, color type {color}")
    raw = zlib.decompress(chunks[b"IDAT"])
    stride = width * 3
    above = bytearray(stride)
    for index in range(row + 1):
        start = index * (stride + 1)
        kind, line = raw[start], bytearray(raw[start + 1 : start + 1 + stride])
        for i in range(stride):
            left, up, corner = line[i - 3] if i > 2 else 0, above[i], above[i - 3] if i > 2 else 0
            guess = left + up - corner
            paeth = min((left, up, corner), key=lambda value: abs(guess - value))
            line[i] = (line[i] + (0, left, up, (left + up) // 2, paeth)[kind]) & 255
        above = line
    return above[column * 3 : column * 3 + 3].hex()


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

    def drive(self, steps: list) -> None:
        """run each step in turn, raising on the first that fails"""
        control = Control(self.control_path)
        shot = None
        for step in steps:
            verb, _, value = step.partition(":")
            if verb == "wait":
                if not any(re.search(value, line) for line in self.lines(time.monotonic() + STEP_TIMEOUT)):
                    raise StepFailed(f"no line matching {value} within {STEP_TIMEOUT}s")
            elif verb == "type":
                self.proc.stdin.write(f"{value}\r".encode())
                self.proc.stdin.flush()
            elif verb == "screenshot":
                shot = self.log_dir / f"{value}.png"
                shot.unlink(missing_ok=True)
                control.run("screendump", filename=str(shot), format="png")
            elif verb == "pixel":
                where, _, color = value.partition("=")
                found = pixel(shot, *map(int, where.split(",")))
                if found != color:
                    raise StepFailed(f"the pixel is {found}")
            elif verb == "shows":
                where, _, color = value.partition("=")
                since = time.monotonic()
                shot = self.log_dir / "shows.png"
                while True:
                    # the console is read meanwhile, since a guest whose console is full waits on it
                    self.read(wait=0)
                    control.run("screendump", filename=str(shot), format="png")
                    found = pixel(shot, *map(int, where.split(",")))
                    if found == color:
                        break
                    if time.monotonic() - since > STEP_TIMEOUT:
                        raise StepFailed(f"the pixel is still {found} after {STEP_TIMEOUT}s")
                    time.sleep(0.05)
                print(f"{self.elapsed():6.1f}s shown after {time.monotonic() - since:.2f}s", flush=True)
            elif verb == "key":
                key = {"type": "qcode", "data": value}
                control.send(*({"type": "key", "data": {"down": down, "key": key}} for down in (True, False)))
            elif verb == "move":
                control.send(*(
                    {"type": "abs", "data": {"axis": axis, "value": int(position)}}
                    for axis, position in zip("xy", value.split(","))
                ))
            else:
                raise StepFailed("no such step")
            print(f"{self.elapsed():6.1f}s step {step}", flush=True)


def boot(args: argparse.Namespace) -> int:
    with tempfile.TemporaryDirectory() as tmp:
        append = f"{'beet.drive' if args.step else 'beet.smoke'} {args.append}".strip()
        cmd = MACHINES[args.boot](args.images, append, args.device, Path(tmp))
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
    parser.add_argument("--images", type=Path, required=True)
    parser.add_argument("--log-dir", type=Path, required=True)
    parser.add_argument("--append", default="", help="extra kernel command line arguments")
    parser.add_argument("--timeout", type=int, default=600, help="seconds before giving up on a readiness line")
    parser.add_argument("--device", choices=DEVICES, action="append", default=[], help="a device to give the guest")
    parser.add_argument("--step", action="append", default=[], help="what to do once ready, in order, see above")
    return boot(parser.parse_args())


if __name__ == "__main__":
    sys.exit(main())
