"""Proves Beet as a desktop chosen at an Arch machine's login screen, by the keys and the pointer of
whoever logs in.

The guest is `guest.py`'s with a login screen, another desktop and a second person, booted with no
network and `screen.py`'s gpu, which is software on this machine. The console on the serial line only
watches, but for what its owner does as an administrator.

exit 0: every case passed, 1: a case failed, 5: the guest stopped answering
"""

import argparse
import re
import shutil
import sys
import tempfile
import time
from pathlib import Path

from guest import MACHINE, Proof, filesystem
from screen import Desk, on_screen

PACKAGE = "beet-desktop-bin"


def disks(work: Path, older: Path, newer: Path) -> list:
    """the machine, what it has downloaded and where its pictures go"""
    downloads, pictures = work / "downloads", work / "pictures"
    pictures.mkdir()
    # what a person installs, and the driver of the guest's gpu
    for folder in ("applications", "packages"):
        shutil.copytree(f"/{folder}", downloads / folder)
    shutil.copy(older, downloads / "older.pkg.tar.zst")
    shutil.copy(newer, downloads / "newer.pkg.tar.zst")
    for name in ("screen/picture.py", "session/shell.sh", "session/visitor.sh"):
        shutil.copy(Path(__file__).parent / name, downloads)
    shutil.copytree(Path(__file__).parent / "session/site", downloads / "site")
    return [filesystem(work, "root", Path("/desktop"), "8G"), filesystem(work, "downloads", downloads, "3G"),
            filesystem(work, "pictures", pictures, "64M")]


class Login:
    """The machine's login screen, by the keys of whoever is at it."""

    def __init__(self, proof: Proof, desk: Desk):
        self.proof, self.desk = proof, desk

    def shown(self, name: str, *lists: str, hides: tuple = ()):
        """the login screen is there, which lists each of `lists` once asked for its desktops"""
        self.proof.expect(name, "within 60 at_login_screen && sleep 4 && login_screen", shows=("Username",))
        self.desk.key("f3")
        self.proof.expect("..and lists the desktops there are", "sleep 2; login_screen", shows=lists, hides=hides)

    def choose(self, downs: int):
        """the desktop so many below the first of the list open"""
        # from the top, wherever the last choice left it
        for key in ["up"] * 4 + ["down"] * downs:
            self.desk.key(key)
            time.sleep(0.1)
        self.desk.key("ret")
        time.sleep(1)

    def enter(self, name: str, password: str):
        """the screen remembers who logged in last, and asks that one for no name"""
        _, screen = self.proof.guest.run("login_screen")
        for line in (password,) if "Password" in screen else (name, password):
            self.desk.type(f"{line}\n")
            time.sleep(4)


def prove(proof: Proof, desk: Desk):
    login = Login(proof, desk)
    # what the machine held is all still there, the same: nothing of `before` is missing now
    kept = "{ machine >/tmp/now; comm -23 /tmp/before /tmp/now | tee /tmp/changed; test ! -s /tmp/changed; }"
    binary = "sudo stat -Lc %s /proc/$(desktop_of ann)/exe"

    def shows(name: str, picture: str, *colors: str, hides: tuple = (), before: str = "sleep 3"):
        """the screen holds a block of each of `colors`, and answers where"""
        return proof.expect(name, f"{before}; picture {picture}", shows=(r"screen \d+x\d+", *(f"{color} at" for color in colors)),
                            hides=tuple(f"{color} at" for color in hides))

    def menu(nth: int, *presses: str):
        """opens what is so many past the first of the workspace's menu, `Terminal`, `Applications`,
        `Keys` and `Log out`, then presses what is there"""
        desk.chord("alt", "o")
        time.sleep(1)
        desk.type("\t" * nth + "\n")
        time.sleep(3)
        for text in presses:
            desk.type(text)

    # the first control of a page just opened, past its pane's tab and what closes that
    first = "\t\t\t\n"

    def enters_beet(name: str):
        """ann is at Beet, chosen at the login screen or remembered there"""
        proof.guest.run("mark=$(date +%s)")
        login.enter("ann", "beets")
        proof.expect(name, "within 90 desktop_of ann && within 90 shown_since $mark && sleep 5 && seat; told_since $mark | grep -E 'shown by|screens:'",
                     shows=("Name=ann", "Desktop=beet", "Type=wayland", "software one, slower than the cpu", "shown by the cpu"))

    def other_desktop(name: str, picture: str, below: int):
        """the machine's other desktop starts for ann, and is left"""
        desk.key("f3")
        login.choose(below)
        login.enter("ann", "beets")
        proof.expect(name, f"within 90 pgrep -u ann -x weston && sleep 12 && seat && picture {picture}; pkill -u ann -x weston",
                     shows=("Name=ann", "Desktop=weston", "green at"))

    # 1. installed beside another desktop
    proof.expect("a machine of two people, with a login screen and a desktop", "\n".join([
        "sudo mount -o ro /dev/vdb /mnt", "sudo mkdir /pictures", "sudo mount /dev/vdc /pictures",
        "export LC_ALL=C", MACHINE, ". /mnt/shell.sh",
        "sudo pacman --noconfirm --needed -U /mnt/packages/*.pkg.tar.zst >/tmp/install 2>&1 || tail /tmp/install", "machine >/tmp/before",
        "systemctl is-active greetd && pacman -Q linux systemd greetd greetd-tuigreet weston vulkan-virtio"]))
    login.shown("its login screen is up", "Weston", hides=("Beet",))
    desk.key("esc")
    other_desktop("..and its desktop starts", "weston-before", 0)
    proof.expect("installs", "sudo pacman --noconfirm --cachedir /mnt/applications -U /mnt/older.pkg.tar.zst")
    proof.expect("..the machine's own files and packages untouched, and nothing of it started or enabled",
                 f"{kept} && without pgrep -x beet-linux && find /etc/systemd ~/.config/systemd -name '*beet*' 2>/dev/null | wc -l", shows=(r"^0$",))
    proof.expect("..the runtime finds every library it links on the machine",
                 f"ldd /usr/lib/{PACKAGE}/beet-linux | grep 'not found'; test $? = 1")

    # 2. chosen at the login screen
    proof.expect("the login screen starts again", "sudo systemctl restart greetd; sleep 2")
    login.shown("..and is up", "Beet", "Weston")
    login.choose(0)
    enters_beet("chosen there, Beet has the screen as whoever logged in")
    shows("..and shows its workspace", "workspace")

    # 3. an application, installed while they are logged in and its list is open
    menu(1)
    proof.expect("a browser is installed from Arch's own repositories, which changes files of its own",
                 "sudo pacman --noconfirm --cachedir /mnt/applications -S firefox htop >/tmp/install 2>&1 || tail /tmp/install; "
                 "pacman -Q firefox htop && machine | grep -v beet >/tmp/before", shows=("firefox", "htop"))
    proof.guest.run("(cd /mnt/site && exec python3 -m http.server 8000 --bind 127.0.0.1 >/dev/null 2>&1) &")
    shows("..and is in the list that was open", "applications")
    desk.type(first)
    proof.expect("..it opens, run as them from its own arguments with no shell between",
                 "within 240 opened_by ann firefox && within 240 is_light && picture browser && sleep 30 "
                 "&& tr '\\0' ' ' </proc/$(pgrep -u ann -o -x firefox)/cmdline; systemctl --user --no-pager --plain list-units 'beet-env-*'",
                 shows=(r"/usr/lib/firefox/firefox", r"beet-env-applications\S+\.scope +loaded +active"))
    desk.chord("ctrl", "l")
    time.sleep(3)
    desk.type("localhost:8000\n")
    page = shows("..it shows a local page", "page", "green", hides=("blue", "orange"), before="sleep 30")
    desk.type("w")
    shows("..which takes a key", "key", "blue", hides=("green",), before="sleep 5")
    desk.type("d")
    time.sleep(5)
    size, green = (re.search(pattern, page) for pattern in (r"screen (\d+)x(\d+)", r"green at (\d+),(\d+) rows \d+-(\d+)"))
    if not size or not green:
        return
    width, height, across, middle, last = map(int, (*size.groups(), *green.groups()))
    desk.click(across / width, middle / height)
    clicked = shows("..and a click", "click", "blue", hides=("green",), before="sleep 5")
    # its menu is beneath the block
    desk.click(across / width, (last + 30) / height)
    popup = shows("..and opens a menu over itself", "popup", before="sleep 8")
    proof.report("..which covers some of it", popup.split("rows")[-1] != clicked.split("rows")[-1], popup, time.monotonic())
    desk.key("down")
    desk.key("ret")
    shows("..which gives what is chosen there", "chosen", "orange", hides=("blue", "green"), before="sleep 5")

    # 4. a terminal, and back
    menu(0)
    desk.type("kept=yes\ntouch /tmp/typed-$kept\n")
    proof.expect("a terminal beside it takes what is typed", "within 30 test -e /tmp/typed-yes && stat -c %U /tmp/typed-yes", shows=("ann",))
    desk.chord("alt", "left")
    time.sleep(2)
    desk.type("d")
    shows("..and back at the browser it takes keys again", "back", "green", hides=("orange",), before="sleep 5")

    # 5. the machine's other person, logged in beside them
    proof.guest.run("sudo sh -c 'ls /run/user/1000/beet/*/wayland-0 /home/ann/.local/state/beet/holder.sock' >/tmp/sockets; wc -l /tmp/sockets; sudo systemctl start getty@tty3")
    desk.chord("ctrl", "alt", "f3")
    proof.expect("Ctrl+Alt+F3 leaves for another terminal, the desktop left running", "mark=$(date +%s); sleep 4; cat /sys/class/tty/tty0/active; desktop_of ann", shows=("tty3",))
    for line in ("bob", "turnips"):
        desk.type(f"{line}\n")
        time.sleep(4)
    time.sleep(6)
    desk.type("bash /mnt/visitor.sh\n")
    proof.expect("another person reaches none of their sockets, by name", "within 60 grep -q tried /tmp/visitor; cat /tmp/sockets /tmp/visitor",
                 shows=(r"refused \S+wayland-0 Permission denied", r"refused \S+holder.sock Permission denied"), hides=("reached",))
    proof.expect("..and has a desktop of their own at once", "within 90 desktop_of bob && within 90 shown_since $mark && desktop_of ann && seat; told_since $mark | grep 'shown by'",
                 shows=("Name=bob", "shown by a software gpu"))
    shows("..with nothing of the first's on it", "visitor", hides=("green", "blue", "orange"), before="sleep 15")
    menu(3, first)
    proof.expect("..which they log out of", "within 60 without desktop_of bob && desktop_of ann")
    desk.chord("ctrl", "alt", "f1")
    shows("..the first's as it was left", "returned", "green", before="sleep 6")

    # 6. the runtime killed mid session
    proof.expect("a desktop killed starts again by itself", "mark=$(date +%s); lost=$(desktop_of ann); kill -KILL $lost; sleep 2; "
                 "within 60 desktop_of ann && test $(desktop_of ann) != $lost && within 60 shown_since $mark")
    time.sleep(5)
    desk.chord("alt", "right")
    time.sleep(3)
    desk.type("touch /tmp/still-$kept\n")
    proof.expect("..its terminal as it was", "sleep 3; picture restarted; within 30 test -e /tmp/still-yes")

    # 7. upgraded mid session
    proof.expect("an upgrade leaves a desktop in use running", "running=$(desktop_of ann); sudo pacman --noconfirm --cachedir /mnt/applications -U /mnt/newer.pkg.tar.zst "
                 f"&& sleep 2 && test $(desktop_of ann) = $running && {kept}")
    desk.type("touch /tmp/upgraded-$kept\n")
    proof.expect("..and used", f"within 30 test -e /tmp/upgraded-yes; {binary}; stat -c %s /usr/lib/{PACKAGE}/beet-linux")
    menu(3, first)
    login.shown("logged out of, the login screen is back", "Beet", "Weston")
    desk.key("esc")
    other_desktop("the other desktop starts after a crash and an upgrade", "weston", 1)
    login.shown("..and ends", "Beet")
    login.choose(0)
    enters_beet("Beet starts again")
    proof.expect("..the newer", f"test $({binary}) = $(stat -c %s /usr/lib/{PACKAGE}/beet-linux)")
    shows("..on the screen", "upgraded")

    # 8. removed
    proof.expect("its journal tells of no error", "without grep -E 'ERROR|panicked' <(told_since 0)")
    menu(3, first)
    login.shown("they log out", "Beet")
    desk.key("esc")
    proof.expect("removes", f"sudo pacman --noconfirm -Rs {PACKAGE}")
    proof.expect("..leaving no file of its own, and the machine's as they were",
                 f"{kept} && sudo find /usr /etc /opt /var/lib -xdev -path /var/lib/pacman -prune -o -name '*beet*' -print | wc -l", shows=(r"^0$",))
    proof.expect("..what it kept for them still theirs", "find ~/.local/share/beet ~/.local/state/beet -type f | tee /tmp/kept; test -s /tmp/kept")
    proof.expect("the login screen starts again", "sudo systemctl restart greetd; sleep 2")
    login.shown("..and lists it no longer", "Weston", hides=("Beet",))
    desk.key("esc")
    other_desktop("..and the other desktop starts", "weston-after", 0)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("older", type=Path)
    parser.add_argument("newer", type=Path)
    parser.add_argument("logs", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        with on_screen(work, disks(work, args.older, args.newer), Path("/desktop/boot"), args.logs, "session") as (guest, desk):
            proof = Proof(guest)
            prove(proof, desk)
    return 1 if proof.failed else 0


if __name__ == "__main__":
    sys.exit(main())
