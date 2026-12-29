"""Proves a page on an Arch machine's own screen, drawn and shown by its gpu, with no window server.

The guest is `guest.py`'s, booted with no network, a virtual gpu, a keyboard and a pointer. The page
runs as an ordinary person who logged in at the machine's own terminal, which is who logind gives a
seat. The console on the serial line only watches. The guest's gpu is software on this machine, which proves
the path, its seat and its refusals, and says nothing of a real gpu's speed.

exit 0: every case passed, 1: a case failed, 5: the guest stopped answering
"""

import argparse
import contextlib
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from guest import MACHINE, Guest, Proof, filesystem
# whose control channel an image booted for itself shares
from vm import Control

DEVICES = (
    "-vga", "none", "-display", "gtk,gl=on",
    "-device", "virtio-gpu-gl-pci,blob=on,hostmem=512M,venus=on",
    "-device", "virtio-keyboard-pci", "-device", "virtio-tablet-pci",
)

# what the person runs at the terminal: whatever the console hands it
DESK = "while :; do . /tmp/desk; done\n"

# typed once: what `disks` holds is mounted, its gpu's driver installed, and the machine noted
READY = "\n".join([
    "sudo mount -o ro /dev/vdb /mnt", "sudo mkdir /pictures", "sudo mount /dev/vdc /pictures", "export LC_ALL=C", MACHINE,
    "for script in /mnt/shell/*.sh; do . $script; done",
    "sudo pacman --noconfirm --needed -U /mnt/packages/*.pkg.tar.zst >/tmp/install 2>&1 || tail /tmp/install",
    "machine >/tmp/before"])

# typed once: `page` starts a runtime there and waits for what it says, `ended` interrupts it
SHELL = r"""
. /mnt/screen/checks.sh
said() { within 120 grep -Eqs "$1" /tmp/page.log || { tail -20 /tmp/page.log; return 1; }; }
page() { local waits=$1; shift; rm -f /tmp/page.log; echo "env $BEFORE /mnt/beet-linux --server=screen --entry=main.bsx --package=fs:$HOME/page $* >/tmp/page.log 2>&1; echo exited \$? >>/tmp/page.log" >/tmp/desk; said "$waits"; }
ended() { kill -INT $(pidof beet-linux); gone; }
gone() { within 10 without pidof beet-linux; }
held() { holds_screen $(pidof beet-linux); }
"""


class Desk:
    """The guest's keyboard and pointer, over QEMU's control channel."""

    def __init__(self, path: Path):
        self.control = Control(path)

    def key(self, key: str, *ways: bool):
        for down in ways or (True, False):
            self.control.send({"type": "key", "data": {"down": down, "key": {"type": "qcode", "data": key}}})

    def chord(self, *keys: str):
        for key in keys:
            self.key(key, True)
        for key in reversed(keys):
            self.key(key, False)

    def type(self, text: str):
        """a line of lowercase words and paths, on a US keyboard"""
        named = {" ": "spc", ".": "dot", "/": "slash", "-": "minus", "=": "equal", "\n": "ret", "\t": "tab"}
        shifted = {":": "semicolon", "$": "4", "_": "minus"}
        for key in text:
            if key in shifted:
                self.chord("shift", shifted[key])
            else:
                self.key(named.get(key, key))
            time.sleep(0.1)

    def click(self, x: float, y: float):
        """at a part of the screen, each from 0 to 1"""
        self.control.send(*({"type": "abs", "data": {"axis": axis, "value": round(part * 32767)}} for axis, part in (("x", x), ("y", y))))
        time.sleep(1)
        for down in (True, False):
            self.control.send({"type": "btn", "data": {"down": down, "button": "left"}})


def disks(work: Path, machine: str, downloads: dict) -> list:
    """the machine whose root is `machine`, what it has downloaded and where its pictures go. It has
    each of `downloads` by its name there, a file or a folder, beside its gpu's driver"""
    held, pictures = work / "downloads", work / "pictures"
    held.mkdir()
    pictures.mkdir()
    here = Path(__file__).parent / "screen"
    for name, source in {"packages": "/packages", "picture.py": here / "picture.py", "shell/0-screen.sh": here / "shell.sh", **downloads}.items():
        (held / name).parent.mkdir(exist_ok=True)
        (shutil.copytree if Path(source).is_dir() else shutil.copy)(source, held / name)
    return [filesystem(work, "root", Path(machine), "8G"), filesystem(work, "downloads", held, "3G"),
            filesystem(work, "pictures", pictures, "64M")]


@contextlib.contextmanager
def on_screen(work: Path, disks: list, boot: Path, logs: Path, name: str):
    """a guest with a screen, a keyboard and a pointer, logged in on its console, and its desk. What
    it leaves on its last disk, its pictures, is kept beside its log"""
    # the emulator's window, on a screen nobody sees
    os.environ.update(DISPLAY=":7", LIBGL_ALWAYS_SOFTWARE="1", XDG_RUNTIME_DIR=str(work))
    unseen = subprocess.Popen(["Xvfb", ":7", "-screen", "0", "1400x900x24", "-nolisten", "tcp"],
                              stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    time.sleep(2)
    if not Path("/dev/udmabuf").exists():
        subprocess.run(["cc", "-shared", "-fPIC", "-o", work / "udmabuf.so",
                        Path(__file__).parent / "screen/udmabuf.c"], check=True)
        os.environ["LD_PRELOAD"] = str(work / "udmabuf.so")
    logs.mkdir(parents=True, exist_ok=True)
    guest = Guest(disks, boot, logs / f"{name}-{time.strftime('%Y%m%dT%H%M%S')}.log",
                  (*DEVICES, "-qmp", f"unix:{work / 'qmp'},server=on,wait=off"))
    os.environ.pop("LD_PRELOAD", None)
    try:
        guest.login("ann", "beets")
        yield guest, Desk(work / "qmp")
        guest.type("sudo poweroff\r")
        guest.process.wait(120)
    finally:
        guest.process.kill()
        guest.process.wait()
        unseen.kill()
        kept = logs / f"{name}-pictures"
        shutil.rmtree(kept, ignore_errors=True)
        kept.mkdir()
        subprocess.run(["debugfs", "-R", f"rdump / {kept}", str(disks[-1])], check=True, capture_output=True)


def prove(proof: Proof, desk: Desk):
    # the guest's, and said to be: no run here is of a card
    by_gpu = "shown by a software gpu"
    proof.expect("a person's machine with a screen, a seat and no window server", "\n".join([
        READY,
        # which an installed Arch has at its terminal and the container's image leaves off
        "sudo systemctl start getty@tty1; cp -r /mnt/page ~/page && mkfifo /tmp/desk",
        "ls /dev/dri; ! pgrep -l 'Xorg|weston|sway'", "pacman -Q linux vulkan-virtio vulkan-icd-loader seatd"]),
        shows=("card0",))
    proof.guest.run(SHELL)
    for line, wait in (("ann\n", 5), ("beets\n", 20), ("bash /mnt/desk\n", 2)):
        desk.type(line)
        time.sleep(wait)
    proof.expect("the person logs in at its own terminal, which has a seat", "loginctl --no-pager", shows=(r"ann +seat0",))
    if proof.failed:
        return

    # refused, and survived
    proof.expect("with no driver a gpu asked for is refused, and why is said",
                 "BEFORE=VK_DRIVER_FILES=/none page 'no gpu shows this screen: .*no driver' --screen-driver=gpu && ended")
    proof.expect("..and the cpu shows the page where none was asked for", "BEFORE=VK_DRIVER_FILES=/none page 'shown by the cpu'")
    proof.picture("..on the screen", "cpu", "green", hides=("blue", "orange"))
    proof.expect("..as it does where the gpu is a software one", "ended && page 'shown by the cpu' && ended")
    # the device a gpu draws by, whose screen is another file
    proof.expect("a gpu whose device may not be opened is refused, and why is said",
                 "sudo chmod 0 /dev/dri/renderD128; page 'no gpu shows this screen' --screen-driver=gpu && grep -o 'no gpu shows this screen: .*' /tmp/page.log; ended")
    proof.expect("..and the cpu shows the page there too", "page 'shown by the cpu' && ended && sudo chmod 666 /dev/dri/renderD128")

    # worked
    proof.expect("the gpu shows the page", f"page 'first frames are on the screen' --screen-driver=gpu && grep -o 'shown by.*' /tmp/page.log", shows=(by_gpu,))
    first = proof.picture("..on the screen", "first", "green", hides=("blue", "orange"), before="sleep 4")
    desk.key("tab")
    desk.key("ret")
    proof.picture("..a key opens a block", "key", "blue", "green", hides=("orange",))
    desk.key("ret")
    proof.picture("..and closes it", "key-again", "green", hides=("blue",))
    size, green = (re.search(pattern, first) for pattern in (r"screen (\d+)x(\d+)", r"green at (\d+),(\d+)"))
    at = None
    if size and green:
        at = [int(green[part]) / int(size[part]) for part in (1, 2)]
        desk.click(*at)
        output = proof.picture("..a click where the pointer is drawn opens the other", "click", "orange", hides=("blue",))
        proof.report("..the pointer drawn by the device", "pointer drawn" in output, output, time.monotonic())

    # left and returned to, by the keys a person has for it
    def leaves(name: str):
        desk.chord("ctrl", "alt", "f3")
        proof.expect(name, "sleep 3; cat /sys/class/tty/tty0/active; ! held", shows=("tty3",))
        desk.chord("alt", "f1")

    for turn in ("first", "second"):
        leaves(f"ctrl+alt+F3 leaves for another terminal a {turn} time, the screen given up")
        proof.picture("..and alt+F1 returns to the page as it was", f"back-{turn}", "orange", hides=("blue",), before="sleep 6")
    # a frame is then on its way as the screen is taken
    desk.key("tab", True)
    leaves("..it is given up while each frame changes, a key held down")
    desk.key("tab", False)
    proof.expect("..the page still worked", "sleep 6; cat /sys/class/tty/tty0/active; pidof beet-linux && held && ! grep -i panicked /tmp/page.log && grep 'another login session' /tmp/page.log", shows=("tty1",))
    if at:
        desk.click(*at)
        proof.picture("..and is worked", "after-held", "green", hides=("orange",))
    proof.expect("at rest it takes under a tenth of a second of cpu in ten",
                 "ticks() { awk '{print $14+$15}' /proc/$(pidof beet-linux)/stat; }\nsleep 5; from=$(ticks); sleep 10; "
                 "took=$(($(ticks) - from)); echo \"$took hundredths\"; test $took -lt 10")

    # ended, and taken by another
    proof.expect("it ends when interrupted, having said nothing went wrong",
                 "ended && sleep 1; tail -1 /tmp/page.log; said_nothing_wrong /tmp/page.log", shows=("exited 130",))
    proof.expect("a second run takes the seat", f"page '{by_gpu}' --screen-driver=gpu")
    proof.picture("..its page on the screen", "second-run", "green", hides=("blue", "orange"), before="sleep 4")
    proof.expect("..and ends", "ended")
    # what a machine with a real gpu is asked to run
    proof.expect("`screen-here.sh` shows it, has it leave and return and ends it, beside whatever has the screen",
                 "bash /mnt/screen-here.sh /mnt/beet-linux ~/page; code=$?; sleep 1; cat /sys/class/tty/tty0/active; sudo sync; (exit $code)",
                 shows=("the page returns", "nothing went wrong", "tty1"), hides=("FAIL",))


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("runtime", type=Path, help="a beet-linux built with the `gpu_screen` feature")
    parser.add_argument("page", type=Path, help="the page's package")
    parser.add_argument("logs", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        here = Path(__file__).parent
        (work / "desk").write_text(DESK)
        machine = disks(work, "/guest", {
            "beet-linux": args.runtime, "page": args.page, "desk": work / "desk",
            "screen-here.sh": here / "screen-here.sh", "screen/checks.sh": here / "screen/checks.sh"})
        with on_screen(work, machine, Path("/guest/boot"), args.logs, "screen") as (guest, desk):
            proof = Proof(guest)
            prove(proof, desk)
    return 1 if proof.failed else 0


if __name__ == "__main__":
    sys.exit(main())
