"""Proves a page on an Arch machine's own screen, drawn and shown by its gpu, with no window server.

The guest is `guest.py`'s, booted with no network, a virtual gpu, a keyboard and a pointer. The page
runs as an ordinary person who logged in at the machine's own terminal, which is who logind gives a
seat. The console on the serial line only watches. The guest's gpu is a program on this machine, which proves
the path, its seat and its refusals, and says nothing of a real gpu's speed.

exit 0: every case passed, 1: a case failed, 5: the guest stopped answering
"""

import argparse
import json
import os
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from guest import Guest, Proof, filesystem

DEVICES = (
    "-vga", "none", "-display", "gtk,gl=on",
    "-device", "virtio-gpu-gl-pci,blob=on,hostmem=512M,venus=on",
    "-device", "virtio-keyboard-pci", "-device", "virtio-tablet-pci",
)

# what the person runs at the terminal: whatever the console hands it
DESK = "while :; do . /tmp/desk; done\n"

# typed once: `page` starts a runtime there and waits for what it says, `ended` interrupts it
SHELL = r"""
said() { for try in $(seq 1200); do grep -Eqs "$1" /tmp/page.log && return 0; sleep 0.1; done; tail -20 /tmp/page.log; return 1; }
page() { local waits=$1; shift; rm -f /tmp/page.log; echo "env $BEFORE /mnt/beet-linux --server=screen --entry=main.bsx --package=fs:$HOME/page $* >/tmp/page.log 2>&1; echo exited \$? >>/tmp/page.log" >/tmp/desk; said "$waits"; }
ended() { kill -INT $(pidof beet-linux); gone; }
gone() { for try in $(seq 100); do pidof beet-linux >/dev/null || return 0; sleep 0.1; done; return 1; }
held() { sudo ls -l /proc/$(pidof beet-linux)/fd | grep -c dri/card; }
picture() { sudo python3 /mnt/picture.py $1; }
"""


class Desk:
    """The guest's keyboard and pointer, over QMP."""

    def __init__(self, path: Path):
        self.sock = socket.socket(socket.AF_UNIX)
        self.sock.settimeout(60)
        self.sock.connect(str(path))
        self.lines = self.sock.makefile("r")
        self.lines.readline()
        self.run("qmp_capabilities")

    def run(self, command: str, **arguments):
        self.sock.sendall(json.dumps({"execute": command, "arguments": arguments}).encode() + b"\n")
        while "return" not in (answer := json.loads(self.lines.readline())):
            if "error" in answer:
                raise RuntimeError(answer["error"]["desc"])

    def key(self, key: str, *ways: bool):
        for down in ways or (True, False):
            self.run("input-send-event", events=[
                {"type": "key", "data": {"down": down, "key": {"type": "qcode", "data": key}}}])

    def chord(self, *keys: str):
        for key in keys:
            self.key(key, True)
        for key in reversed(keys):
            self.key(key, False)

    def type(self, text: str):
        """a line of lowercase words and paths"""
        for key in text:
            self.key({" ": "spc", ".": "dot", "/": "slash", "\n": "ret"}.get(key, key))
            time.sleep(0.1)

    def click(self, x: float, y: float):
        """at a part of the screen, each from 0 to 1"""
        self.run("input-send-event", events=[
            {"type": "abs", "data": {"axis": axis, "value": round(part * 32767)}} for axis, part in (("x", x), ("y", y))])
        time.sleep(1)
        for down in (True, False):
            self.run("input-send-event", events=[{"type": "btn", "data": {"down": down, "button": "left"}}])


def prove(proof: Proof, desk: Desk):
    def shows(name: str, picture: str, *colors: str, hides: tuple = (), before: str = "sleep 2"):
        """the screen holds a block of each of `colors`, and answers where"""
        return proof.expect(name, f"{before}; picture {picture}", shows=(r"screen \d+x\d+", *(f"{color} at" for color in colors)),
                            hides=tuple(f"{color} at" for color in hides))

    by_gpu = "shown by the gpu"
    proof.expect("a person's machine with a screen, a seat and no window server", "\n".join([
        "sudo mount -o ro /dev/vdb /mnt", "sudo mkdir /pictures", "sudo mount /dev/vdc /pictures",
        "sudo pacman --noconfirm --needed -U /mnt/packages/*.pkg.tar.zst >/tmp/install 2>&1 || tail /tmp/install",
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
    shows("..on the screen", "cpu", "green", hides=("blue", "orange"))
    proof.expect("..as it does where the gpu is only a program", "ended && page 'shown by the cpu' && ended")

    # worked
    proof.expect("the gpu shows the page", f"page '{by_gpu}' --screen-driver=gpu && grep -o 'shown by.*' /tmp/page.log")
    first = shows("..on the screen", "first", "green", hides=("blue", "orange"), before="sleep 4")
    desk.key("tab")
    desk.key("ret")
    shows("..a key opens a block", "key", "blue", "green", hides=("orange",))
    desk.key("ret")
    shows("..and closes it", "key-again", "green", hides=("blue",))
    size, green = (re.search(pattern, first) for pattern in (r"screen (\d+)x(\d+)", r"green at (\d+),(\d+)"))
    if size and green:
        desk.click(*(int(green[part]) / int(size[part]) for part in (1, 2)))
        output = shows("..a click where the pointer is drawn opens the other", "click", "orange", hides=("blue",))
        proof.report("..the pointer drawn by the device", "pointer drawn" in output, output, time.monotonic())

    # left and returned to, by the keys a person has for it
    def leaves(name: str):
        desk.chord("ctrl", "alt", "f3")
        proof.expect(name, "sleep 3; cat /sys/class/tty/tty0/active; held; test $(held) = 0", shows=("tty3",))
        desk.chord("alt", "f1")

    for turn in ("first", "second"):
        leaves(f"ctrl+alt+F3 leaves for another terminal a {turn} time, the screen given up")
        shows("..and alt+F1 returns to the page as it was", f"back-{turn}", "orange", hides=("blue",), before="sleep 6")
    # a frame is then on its way as the screen is taken
    desk.key("tab", True)
    leaves("..it is given up while each frame changes, a key held down")
    desk.key("tab", False)
    proof.expect("..the page still worked", "sleep 6; cat /sys/class/tty/tty0/active; pidof beet-linux && test $(held) -gt 0 && ! grep -i panicked /tmp/page.log; picture held")
    proof.expect("at rest it takes under a tenth of a second of cpu in ten",
                 "ticks() { awk '{print $14+$15}' /proc/$(pidof beet-linux)/stat; }\nsleep 5; from=$(ticks); sleep 10; "
                 "took=$(($(ticks) - from)); echo \"$took hundredths\"; test $took -lt 10")

    # ended, and taken by another
    # but for the frame the screen was taken from under
    proof.expect("it ends when interrupted, having said nothing went wrong", "ended && sleep 1; tail -1 /tmp/page.log; "
                 "! grep -E 'ERROR|panicked' /tmp/page.log | grep -v 'swap chain texture: Timeout'", shows=("exited",))
    proof.expect("a second run takes the seat", f"page '{by_gpu}' --screen-driver=gpu")
    shows("..its page on the screen", "second-run", "green", hides=("blue", "orange"), before="sleep 4")
    proof.expect("..and ends", "ended")
    # what a machine with a real gpu is asked to run
    proof.expect("`screen-here.sh` proves the same beside whatever has the screen",
                 "bash /mnt/screen-here.sh /mnt/beet-linux ~/page; code=$?; sleep 1; cat /sys/class/tty/tty0/active; sudo sync; (exit $code)",
                 shows=("the page returns", "nothing went wrong", "tty1"), hides=("FAIL",))


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("beet", type=Path, help="a beet-linux built with the `gpu_screen` feature")
    parser.add_argument("page", type=Path, help="the page's package")
    parser.add_argument("logs", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        args.logs.mkdir(parents=True, exist_ok=True)
        downloads, pictures = work / "downloads", work / "pictures"
        pictures.mkdir()
        shutil.copytree("/packages", downloads / "packages")
        shutil.copy(args.beet, downloads / "beet-linux")
        for script in ("screen/picture.py", "screen-here.sh"):
            shutil.copy(Path(__file__).parent / script, downloads)
        (downloads / "desk").write_text(DESK)
        shutil.copytree(args.page, downloads / "page")
        disks = [filesystem(work, "root", Path("/guest"), "6G"), filesystem(work, "downloads", downloads, "3G"),
                 filesystem(work, "pictures", pictures, "64M")]
        # the emulator's window, on a screen nobody sees
        os.environ.update(DISPLAY=":7", LIBGL_ALWAYS_SOFTWARE="1", XDG_RUNTIME_DIR=tmp)
        unseen = subprocess.Popen(["Xvfb", ":7", "-screen", "0", "1400x900x24", "-nolisten", "tcp"],
                                  stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        time.sleep(2)
        if not Path("/dev/udmabuf").exists():
            subprocess.run(["cc", "-shared", "-fPIC", "-o", work / "udmabuf.so",
                            Path(__file__).parent / "screen/udmabuf.c"], check=True)
            os.environ["LD_PRELOAD"] = str(work / "udmabuf.so")
        guest = Guest(disks, Path("/guest/boot"), args.logs / f"screen-{time.strftime('%Y%m%dT%H%M%S')}.log",
                      (*DEVICES, "-qmp", f"unix:{work / 'qmp'},server=on,wait=off"))
        os.environ.pop("LD_PRELOAD", None)
        try:
            guest.login("ann", "beets")
            proof = Proof(guest)
            prove(proof, Desk(work / "qmp"))
            guest.type("sudo poweroff\r")
            guest.process.wait(120)
        finally:
            guest.process.kill()
            unseen.kill()
        kept = args.logs / "pictures"
        shutil.rmtree(kept, ignore_errors=True)
        kept.mkdir()
        subprocess.run(["debugfs", "-R", f"rdump / {kept}", str(disks[2])], check=True, capture_output=True)
    return 1 if proof.failed else 0


if __name__ == "__main__":
    sys.exit(main())
