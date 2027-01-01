# rpi3

A Raspberry Pi 3 Model B on a BCM2837, the Cortex-A53 running Beet's `linux-arm64` platform. Its BootROM checks no signatures and loads `bootcode.bin` from the SD card's first FAT partition. A card holding that file alone makes the second stage boot everything after it over Ethernet, so a build is one reboot and the card is written once. The micro USB port is power only, so unlike a USB download board the server reaches it through a USB Ethernet adapter cabled to the Pi alone.

```mermaid
flowchart TD
    rom[BootROM] -->|first FAT partition| bc[bootcode.bin, the card's one file]
    bc -->|DHCP, then TFTP over the adapter| server[dnsmasq on the adapter alone]
    server -->|start.elf, fixup.dat, config.txt| gpu[VideoCore firmware]
    gpu -->|Image, device tree, rootfs.cpio.zst, cmdline.txt| linux[mainline kernel, userspace in RAM]
    linux -->|its kernel log and its build marker| server
    linux --> runtime[Beet runtime]
    runtime -->|its package's routes| server
```

## Files

| File | What it is |
| --- | --- |
| `board.bsx` | the board, its pinned firmware and its `NetbootServer`: the server's address on the adapter and the TFTP root |
| `config.txt` | the firmware's configuration, served over TFTP: the kernel, device tree and userspace by name, the mini UART console and the watchdog |
| `buildroot.config` | the board's Buildroot config over the shared userspace's: CPU, kernel, device tree and an initramfs |
| `linux.config` | the mainline kernel's configuration, with no storage, radio, bridge or NAT driver |
| `overlay/` | the board's userspace: the kernel log sent to the server, the answer to it, the runtime's address on the cable and the watchdog |
| `audit.sh` | the audit every build passes before it can be served, past the one every image passes, `images/audit.sh` |
| `additions.txt` | what the board adds past the shared userspace, its kernel's drivers and its units |
| `post-image.sh` | runs the audit, then puts `config.txt` beside the images |
| `netboot-setup.sh` | the one-time root setup, reviewed, printed by `rpi3/setup` for the operator to run with sudo |
| `beet-rpi3-netboot.service` | the dnsmasq unit `netboot-setup.sh` installs from this template |

## The loop

```sh
just cli rpi3/inspect                 # the adapter, the netboot unit and the card, read only
just cli rpi3/netboot-card            # name the card and the one write, dry run
just cli rpi3/netboot-card --execute  # write bootcode.bin and read it back by hash
just cli rpi3/setup                   # print the root setup for the adapter found
just cli rpi3/build                   # the kernel, device tree and userspace, audited
just cli rpi3/vm                      # boot them in QEMU's emulated Pi, with no Ethernet
just cli rpi3/test                    # the audit's self-test, the emulated boots, and the kernel and image made again
just cli rpi3/serve                   # fill the TFTP root, follow the boot and prove its build
just cli rpi3/runtime/image/build     # what its runtime answers at a path of its package
just cli rpi3/serve --recovery        # the same boot with a root shell on the serial console
```

`netboot-card` refuses a fixed disk, a card with more or fewer than one FAT partition, and a card holding anything but a `bootcode.bin`. Its write is the only one the card takes. `serve` prints each lease, each TFTP request and the kernel's log as the boot's progress, redacting the Pi's serial, the folder its firmware asks for first, and MAC addresses.

## Proving a build

`serve` passes only once the Pi answers with the marker of the build served, the content hash `/etc/beet-build` holds, of the image and the firmware served beside it. The server asks, sending its marker to the Pi on port 7341, and `recovery` after it where it serves a [shell](#recovery):

| Answer | Meaning |
| --- | --- |
| a report ending `BEET_READY <build>` | the build served, started clean |
| a report ending `BEET_FAILED <build> ..` | the build served, with its failed units and their journal, the jobs a startup over two minutes waits on, or `unpacking_failures=1` where its root filesystem reached the board damaged |
| `BEET_STALE <build>` | another build, or a shell where none is served or the reverse, which reboots to fetch the boot served |
| `BEET_REFUSED ..` | a question that is no build marker |

The board waits for its own runtime before it reports, then `serve` asks that runtime for the marker itself, over the adapter at `http://<board_address>:8337/image/build`, and passes only on the build served. `rpi3/runtime/<path>` reads any other route of its package the same way.

So a new build is one `rpi3/build` and one `rpi3/serve`, with no hand on the board. A hang resets by the SoC's watchdog, started by the firmware before the kernel and kept by systemd, and a panic reboots after 10 s. Only the firmware itself has no watchdog, so a load it stops within waits for a hand on the power: `serve` refuses a file over `largest_file`, the largest this board is known to load.

The kernel's log reaches the mini UART from its first line, and the server by netconsole. netconsole starts once the Ethernet is up and replays everything before it, so a boot that dies before then is read on the UART alone.

The server opens both conversations, sending the Pi a datagram a second that its log answers, so the firewall needs no rule for either.

## Recovery

No image opens a login or a shell. `serve --recovery` adds `systemd.debug_shell=ttyS1` to the `cmdline.txt` it serves, which opens a root shell on the mini UART, read through a serial adapter on GPIO 14 and 15, until the next `serve` without it. That file in the server's TFTP root is the only place to ask for one: the build is refused if its kernel or device tree holds a command line of its own. A boot says whether a shell is open in its report, `diag recovery active` or `inactive`.

## The server

The root setup takes the least the loop needs, and nothing after it runs as root:

- **The name.** A USB interface's own name is its port path, so a systemd `.link` names the adapter `beet-rpi3` on every port, matching its hardware address, which stays in `/etc` on the server.
- **The address.** A NetworkManager connection gives `beet-rpi3` a private `/24` with no gateway, DNS or IPv6, kept through a lost carrier, since the Pi resets its Ethernet between boot stages. NetworkManager's shared mode is never used, since it adds NAT.
- **DHCP and TFTP.** dnsmasq runs as its own user under a systemd sandbox, enabled to start only while the adapter is plugged in. It answers on the adapter alone, with DNS off and no router or DNS server offered, and reads the TFTP root without writing it.
- **The firewall.** When ufw is active, DHCP and TFTP are allowed in on the adapter alone.
- **The TFTP root.** Owned by the operator and outside their home, which the sandboxed dnsmasq cannot read. `serve` writes it as the operator, and follows dnsmasq through the journal, which `wheel` reads.
- **The Pi's address.** Its firmware leases one by DHCP. Its kernel takes `board_address` from the command line `serve` writes, with no gateway.
- **Forwarding.** The setup refuses to run while IPv4 forwarding is on and never turns it on, so the Pi reaches the server and nothing else. `serve` refuses while the adapter forwards, which something else on the server may have turned on since.

`sudo boards/rpi3/netboot-setup.sh remove` undoes everything but the TFTP root, the adapter taking its port's name when next plugged in.

## Never

- Program the OTP (`program_usb_boot_mode` or any other) without the operator's explicit approval: it is a one-time fuse.
- Keep the Pi's serial, MAC address or card identifiers in Git, a record or a fixture.
