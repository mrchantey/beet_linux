"""Proves a Pacman package in a disposable Arch guest, as the person whose machine it is.

The guest is booted in QEMU from a fresh disk with no network, its console a login prompt. Each case
is typed at that prompt, the page read from the same terminal, and what the machine held before is
compared after every one.

exit 0: every case passed, 1: a case failed, 5: the guest stopped answering
"""

import argparse
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

# colors, cursor moves, modes, and systemd's marks around a login
ESCAPES = re.compile(rb"\x1b(\[[0-?]*[ -/]*[@-~]|\][^\x07\x1b]*(\x07|\x1b\\)|[()][0-9A-Za-z]|[=>78])")
DONE = "guest-done"


class Guest:
    """The guest's console: what is typed and what it shows."""

    def __init__(self, disks: list, boot: Path, log: Path, devices: tuple = ()):
        drives = [arg for disk in disks for arg in ("-drive", f"file={disk},if=virtio,format=raw")]
        self.log = open(log, "wb")
        self.shown = b""
        self.process = subprocess.Popen(
            ["qemu-system-x86_64", "-M", "q35", "-accel", "kvm", "-accel", "tcg", "-cpu", "max", "-smp", "4",
             "-m", "3072", "-nographic", "-no-reboot", "-nic", "none", *drives, *devices,
             "-kernel", str(boot / "vmlinuz-linux"), "-initrd", str(boot / "initramfs-linux.img"),
             "-append", "root=/dev/vda rw console=ttyS0 quiet systemd.show_status=false"],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        os.set_blocking(self.process.stdout.fileno(), False)

    def text(self) -> str:
        return ESCAPES.sub(b"", self.shown).decode(errors="replace").replace("\r", "")

    def type(self, text: str):
        self.shown = b""
        self.process.stdin.write(text.encode())
        self.process.stdin.flush()

    def wait(self, pattern: str, timeout: int) -> str:
        """what is shown once it matches, since the last thing typed"""
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            chunk = self.process.stdout.read()
            if chunk:
                self.shown += chunk
                self.log.write(chunk)
                self.log.flush()
                continue
            text = self.text()
            if re.search(pattern, text):
                return text
            if self.process.poll() is not None:
                break
            time.sleep(0.1)
        print(f"the guest never showed `{pattern}` in {timeout}s, last:\n{self.text()[-3000:]}")
        sys.exit(5)

    def login(self, name: str, password: str):
        self.wait(r"login: ", 400)
        self.type(f"{name}\r")
        self.wait(r"Password: ", 60)
        self.type(f"{password}\r")
        self.wait(r"\$ ", 120)
        # an unadorned shell the size of a terminal, each command's end marked
        self.type("exec env PS1= PS2= TERM=xterm-256color PAGER=cat bash --norc --noprofile\r")
        time.sleep(3)
        self.type(f"stty -echo rows 40 cols 120; echo {DONE[:5]}''{DONE[5:]} 0\r")
        self.wait(rf"{DONE} 0\n", 60)

    def run(self, command: str, timeout: int = 300) -> tuple:
        """the exit code and output of `command`, typed at the prompt"""
        self.type(f"{{ {command}\n}}; code=$?; echo; echo {DONE} $code\r")
        text = self.wait(rf"{DONE} \d+\n", timeout)
        output, code = text.rsplit(DONE, 1)
        return int(code), output.strip()


class Proof:
    """The cases, and how the last one left the guest."""

    def __init__(self, guest: Guest):
        self.guest = guest
        self.failed = 0

    def expect(self, name: str, command: str, code: int = 0, shows: tuple = (), hides: tuple = ()) -> str:
        """passes where the command exits `code` having shown each pattern and none it hides"""
        start = time.monotonic()
        exited, output = self.guest.run(command)
        passed = (
            (exited == 0) == (code == 0)
            and all(re.search(pattern, output) for pattern in shows)
            and not any(re.search(pattern, output) for pattern in hides)
        )
        self.report(name, passed, f"exit {exited}\n{output[-3000:]}", start)
        return output

    def report(self, name: str, passed: bool, detail: str, start: float):
        print(f"{'ok  ' if passed else 'FAIL'} {name} ({time.monotonic() - start:.0f}s)", flush=True)
        if not passed:
            self.failed += 1
            print("     " + detail.replace("\n", "\n     "), flush=True)

    def picture(self, name: str, picture: str, *colors: str, hides: tuple = (), before: str = "sleep 3") -> str:
        """passes where the screen holds a block of each of `colors` and none it hides, and answers where"""
        return self.expect(name, f"{before}; picture {picture}", shows=(r"screen \d+x\d+", *(f"{color} at" for color in colors)),
                           hides=tuple(f"{color} at" for color in hides))

    def page(self, name: str, shows: str, types: str = ""):
        """passes where the page opens in this terminal showing `shows` and Ctrl+C gives the prompt
        back, `types` typed into its first field"""
        start = time.monotonic()
        self.guest.type("beet-todos\r")
        text = self.guest.wait(rf"{shows}[\s\S]*walk dog", 300)
        if types:
            # a key a second: the page draws only what changed, so nothing shown says it was taken
            for key in ("\t", *types):
                self.guest.type(key)
                time.sleep(1)
            time.sleep(5)
        self.guest.type("\x03")
        time.sleep(3)
        code, _ = self.guest.run("true")
        self.report(name, code == 0, text[-3000:], start)


# every file outside a home, and every package but the one proved: what a change must leave alone
MACHINE = r"""machine() { sudo find /boot /etc /opt /usr /var/lib -xdev \
    \( -path /var/lib/pacman -o -path /var/lib/systemd -o -path /var/lib/private \) -prune -o \
    ! -name ld.so.cache ! -name .updated ! -name hwdb.bin \
    \( -type d -printf '%p %m %U\n' -o -printf '%p %m %U %s %l\n' \) | sort; pacman -Q; }"""


# what the machine held is all still there, the same: nothing of `/tmp/before` is missing now
KEPT = "{ machine >/tmp/now; comm -23 /tmp/before /tmp/now | tee /tmp/changed; test ! -s /tmp/changed; }"


def prove(proof: Proof):
    """install, upgrade, rollback and removal, each refusal between them"""
    package = "beet-bin"
    install = "sudo pacman --noconfirm --cachedir /mnt/depends -U"
    # and so are the files of the person whose machine it is
    home = "sha256sum -c --quiet /tmp/home"

    proof.expect("the guest is a machine in use, with no beet", "\n".join([
        "sudo mount -o ro /dev/vdb /mnt", "export LC_ALL=C", MACHINE,
        "mkdir -p ~/notes; echo 'water the beets' >~/notes/garden",
        "sha256sum ~/notes/garden ~/.bashrc >/tmp/home", "machine >/tmp/before",
        "wc -l </tmp/before; ! command -v beet"]))

    proof.expect("installs", f"{install} /mnt/older.pkg.tar.zst", hides=("another beet",))
    proof.expect("..the machine's own files and packages are untouched", f"{KEPT} && {home}")
    proof.expect("..the runtime finds every library it links on the machine",
                 "ldd /usr/bin/beet | grep 'not found'; test $? = 1")
    proof.page("..the page opens in the terminal", "buy milk", " and oats")
    proof.page("..and keeps what its user typed", "buy milk and oats")

    proof.expect("an upgrade the disk has no room for is refused", "\n".join([
        "sudo fallocate -l $(($(df --output=avail -B1 / | tail -1) - 8000000)) /var/full",
        f"{install} /mnt/newer.pkg.tar.zst; refused=$?", "sudo rm /var/full; (exit $refused)"]), 1, ("not enough free disk space",))
    proof.expect("..the installed package is whole and still the older",
                 f"pacman -Qkk {package} && pacman -Q {package} | grep -F \"$(pacman -Qp /mnt/older.pkg.tar.zst)\" && {KEPT} && {home}")

    proof.expect("another beet in a home is named and left alone", "\n".join([
        "mkdir -p ~/.cargo/bin ~/.local/state/beet-release; echo own >~/.cargo/bin/beet; touch ~/.local/state/beet-release/installed",
        f"{install} /mnt/newer.pkg.tar.zst && grep own ~/.cargo/bin/beet"]),
        shows=("another beet is installed at /home/ann/.cargo/bin/beet", "beet-release.timer"))
    proof.expect("..and the upgrade is the newer, whole", "rm -r ~/.cargo ~/.local/state/beet-release; "
                 f"pacman -Qkk {package} && pacman -Q {package} | grep -F \"$(pacman -Qp /mnt/newer.pkg.tar.zst)\" && {KEPT} && {home}")

    proof.expect("rolls back to the package kept", f"{install} /mnt/older.pkg.tar.zst", shows=("downgrading",))
    proof.expect("..whole, and the machine's own untouched",
                 f"pacman -Qkk {package} && pacman -Q {package} | grep -F \"$(pacman -Qp /mnt/older.pkg.tar.zst)\" && {KEPT} && {home}")
    proof.page("..the page opens after a rollback, with what its user typed", "buy milk and oats")

    # Pacman verifies no unsigned package file, so it finds one cut short only as it unpacks it
    proof.expect("a package file cut short fails, and says so", f"{install} /mnt/cut-short.pkg.tar.zst", 1, ("Truncated",))
    proof.expect("..which a whole one mends, the machine's own untouched",
                 f"{install} /mnt/older.pkg.tar.zst && pacman -Qkk {package} && {KEPT} && {home}")
    proof.page("..the page opening again", "buy milk and oats")

    proof.expect("removes", f"sudo pacman --noconfirm -Rs {package}")
    proof.expect("..no file of the package is left, and the machine is as it was",
                 f"hash -r; machine | diff /tmp/before - && ! command -v beet && {home}")
    proof.expect("..what the page kept for its user is still theirs",
                 "find ~/.local/share/beet -type f | tee /tmp/kept; test -s /tmp/kept")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("older", type=Path)
    parser.add_argument("newer", type=Path)
    parser.add_argument("logs", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        args.logs.mkdir(parents=True, exist_ok=True)
        guest = Guest(disks(Path(tmp), args.older, args.newer), Path("/guest/boot"),
                      args.logs / f"console-{time.strftime('%Y%m%dT%H%M%S')}.log")
        guest.login("ann", "beets")
        proof = Proof(guest)
        prove(proof)
        guest.type("sudo poweroff\r")
        guest.process.wait(120)
    return 1 if proof.failed else 0


def disks(work: Path, older: Path, newer: Path) -> list:
    """a fresh root, and a disk of what the machine has downloaded: both packages, one cut
    short, and what they depend on"""
    downloads = work / "downloads"
    (downloads / "depends").mkdir(parents=True)
    shutil.copy(older, downloads / "older.pkg.tar.zst")
    shutil.copy(newer, downloads / "newer.pkg.tar.zst")
    whole = newer.read_bytes()
    (downloads / "cut-short.pkg.tar.zst").write_bytes(whole[: len(whole) // 2])
    info = subprocess.run(["bsdtar", "-xOf", str(newer), ".PKGINFO"], check=True, capture_output=True, text=True).stdout
    depends = re.findall(r"^depend = (\S+)$", info, re.M)
    subprocess.run(["pacman", "--root", "/guest", "--cachedir", str(downloads / "depends"), "-Sw", "--noconfirm",
                    "--noprogressbar", "--disable-sandbox", *depends], check=True, stdout=subprocess.DEVNULL)
    return [filesystem(work, "root", Path("/guest"), "6G"), filesystem(work, "downloads", downloads, "2G")]


def filesystem(work: Path, name: str, folder: Path, size: str) -> Path:
    """a disk holding what `folder` does"""
    disk = work / f"{name}.ext4"
    subprocess.run(["mke2fs", "-q", "-t", "ext4", "-L", name, "-d", str(folder), str(disk), size], check=True)
    return disk


if __name__ == "__main__":
    sys.exit(main())
