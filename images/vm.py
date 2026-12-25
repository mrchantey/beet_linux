"""Bounded QEMU boot of a built image, reporting the guest's readiness markers.

A `QemuDirect` board is QEMU's own `virt` machine. An `RpiNetboot` board is its
`raspi3b`, given the files the Pi's firmware loads: the same kernel, device tree
and userspace with no Ethernet, which QEMU does not emulate.

The base images are only ever read: a root disk boots from a throwaway qcow2
overlay and the data partition from a fresh blank disk, both deleted on exit.

exit 0: BEET_READY and a clean power off
exit 3: BEET_FAILED, with the failed units and their journal
exit 4: no marker before the timeout
exit 5: QEMU stopped without a marker, ie a kernel panic
exit 6: a marker, but no clean power off before the timeout
"""

import argparse
import collections
import selectors
import subprocess
import sys
import tempfile
import time
from pathlib import Path

SHUTDOWN_GRACE = 60
# serial lines worth showing in a bounded report
REPORT_PREFIXES = ("diag ", "BEET_", "Kernel panic", "reboot: ")


def virt(images: Path, append: str, tmp: Path) -> list:
    """the `virt` machine over a throwaway root overlay and a blank data disk"""
    root = tmp / "root.qcow2"
    data = tmp / "data.qcow2"
    qemu_img = ["qemu-img", "create", "-q", "-f", "qcow2"]
    subprocess.run([*qemu_img, "-F", "raw", "-b", str(images / "rootfs.ext4"), str(root)], check=True)
    subprocess.run([*qemu_img, str(data), "256M"], check=True)
    return [
        "qemu-system-aarch64", "-M", "virt", "-cpu", "cortex-a53", "-smp", "2", "-m", "1024",
        "-nographic", "-no-reboot", "-nic", "none",
        "-kernel", str(images / "Image"),
        "-append", f"root=/dev/vda ro console=ttyAMA0 beet.smoke {append}".strip(),
        "-drive", f"file={root},if=virtio,format=qcow2",
        "-drive", f"file={data},if=virtio,format=qcow2",
    ]


def raspi3b(images: Path, append: str, _tmp: Path) -> list:
    """the `raspi3b` machine from RAM, its second serial port the mini UART the board's console is

    Arming the SoC's watchdog resets this machine at once, so systemd leaves it alone here.
    """
    return [
        "qemu-system-aarch64", "-M", "raspi3b", "-display", "none", "-no-reboot", "-nic", "none",
        "-serial", "null", "-serial", "stdio", "-monitor", "none",
        "-kernel", str(images / "Image"),
        "-dtb", str(images / "bcm2837-rpi-3-b.dtb"),
        "-initrd", str(images / "rootfs.cpio.gz"),
        "-append", f"console=ttyS1,115200 systemd.watchdog_sec=0 beet.smoke {append}".strip(),
    ]


MACHINES = {"QemuDirect": virt, "RpiNetboot": raspi3b}


def boot(machine: str, images: Path, append: str, timeout: int, log_dir: Path) -> int:
    with tempfile.TemporaryDirectory() as tmp:
        cmd = MACHINES[machine](images, append, Path(tmp))
        log_dir.mkdir(parents=True, exist_ok=True)
        log_path = log_dir / f"serial-{time.strftime('%Y%m%dT%H%M%S')}.log"
        return watch(cmd, timeout, log_path)


def watch(cmd: list, timeout: int, log_path: Path) -> int:
    """stream the serial console to a log, returning once the guest settles or the deadline passes"""
    start = time.monotonic()
    deadline = start + timeout
    marker = None
    in_journal = False
    tail = collections.deque(maxlen=30)
    proc = subprocess.Popen(cmd, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    sel = selectors.DefaultSelector()
    sel.register(proc.stdout, selectors.EVENT_READ)
    buffered = b""
    with open(log_path, "wb") as log:
        while proc.poll() is None and time.monotonic() < deadline:
            if not sel.select(timeout=1):
                continue
            chunk = proc.stdout.read1(4096)
            if not chunk:
                break
            log.write(chunk)
            buffered += chunk
            *lines, buffered = buffered.split(b"\n")
            for raw in lines:
                line = raw.decode(errors="replace").rstrip("\r")
                tail.append(line)
                if line.startswith("BEET_JOURNAL_BEGIN"):
                    in_journal = True
                if in_journal or line.startswith(REPORT_PREFIXES):
                    print(f"{time.monotonic() - start:6.1f}s {line}", flush=True)
                if line.startswith("BEET_JOURNAL_END"):
                    in_journal = False
                if line.startswith(("BEET_READY", "BEET_FAILED")) and marker is None:
                    marker = line.split()[0]
                    deadline = min(deadline, time.monotonic() + SHUTDOWN_GRACE)
        if proc.poll() is None:
            proc.kill()
        exited = proc.wait()
    elapsed = time.monotonic() - start
    print(f"serial log {log_path}, {elapsed:.0f}s")
    if marker == "BEET_FAILED":
        return 3
    if marker is None:
        print("last serial lines:\n  " + "\n  ".join(tail))
        if elapsed >= timeout:
            print(f"no readiness marker within {timeout}s")
            return 4
        print(f"QEMU exited with {exited} before a readiness marker")
        return 5
    if exited != 0 or not any(line.startswith("reboot: Power down") for line in tail):
        print("ready, but the guest did not power off cleanly")
        return 6
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--boot", choices=MACHINES, required=True, help="the board's boot method")
    parser.add_argument("--images", type=Path, required=True)
    parser.add_argument("--log-dir", type=Path, required=True)
    parser.add_argument("--append", default="", help="extra kernel command line arguments")
    parser.add_argument("--timeout", type=int, default=600, help="seconds before giving up on a marker")
    args = parser.parse_args()
    return boot(args.boot, args.images, args.append, args.timeout, args.log_dir)


if __name__ == "__main__":
    sys.exit(main())
