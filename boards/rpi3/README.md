# rpi3

A Raspberry Pi 3 Model B on a BCM2837, the Cortex-A53 running Beet's `linux-arm64` platform. Its BootROM checks no signatures and loads `bootcode.bin` from the SD card's first FAT partition. A card holding that file alone makes the second stage boot everything after it over Ethernet, so a build is one reboot and the card is written once. The micro USB port is power only, so unlike a USB download board the host reaches it through a USB Ethernet adapter cabled to the Pi alone.

```mermaid
flowchart TD
    rom[BootROM] -->|first FAT partition| bc[bootcode.bin, the card's one file]
    bc -->|DHCP, then TFTP over the adapter| host[dnsmasq on the adapter alone]
    host -->|start.elf, fixup.dat, config.txt| gpu[VideoCore firmware]
    gpu --> next[the kernel, once a build serves one]
```

## Files

| File | What it is |
| --- | --- |
| `board.bsx` | the board, its pinned firmware and its `NetbootHost`: the host's address on the adapter and the TFTP root |
| `config.txt` | the firmware's configuration, served over TFTP: 64-bit, the mini UART console and the firmware's own boot log on it |
| `netboot-setup.sh` | the one-time root setup, reviewed, printed by `rpi3/setup` for the operator to run with sudo |
| `beet-rpi3-netboot.service` | the dnsmasq unit `netboot-setup.sh` installs from this template |

## The loop

```sh
just cli rpi3/inspect                 # the adapter, the netboot unit and the card, read only
just cli rpi3/netboot-card            # name the card and the one write, dry run
just cli rpi3/netboot-card --execute  # write bootcode.bin and read it back by hash
just cli rpi3/setup                   # print the root setup for the adapter found
just cli rpi3/serve                   # fill the TFTP root, then print each file the Pi asks for
```

`netboot-card` refuses a fixed disk, a card with more or fewer than one FAT partition, and a card holding anything but a `bootcode.bin`. Its write is the only one the card takes. `serve` prints each lease and each TFTP request as the boot's progress, redacting the Pi's serial, the folder its firmware asks for first, and MAC addresses.

## The host

The root setup takes the least the loop needs, and nothing after it runs as root:

- **The name.** A USB interface's own name is its port path, so a systemd `.link` names the adapter `beet-rpi3` on every port, matching its hardware address, which stays in `/etc` on the host.
- **The address.** A NetworkManager connection gives `beet-rpi3` a private `/24` with no gateway, DNS or IPv6, kept through a lost carrier, since the Pi resets its Ethernet between boot stages. NetworkManager's shared mode is never used, since it adds NAT.
- **DHCP and TFTP.** dnsmasq runs as its own user under a systemd sandbox, enabled to start only while the adapter is plugged in. It answers on the adapter alone, with DNS off and no router or DNS server offered, and reads the TFTP root without writing it.
- **The firewall.** When ufw is active, DHCP and TFTP are allowed in on the adapter alone.
- **The TFTP root.** Owned by the operator and outside their home, which the sandboxed dnsmasq cannot read. `serve` writes it as the operator, and follows dnsmasq through the journal, which `wheel` reads.
- **Forwarding.** The setup refuses to run while IPv4 forwarding is on and never turns it on, so the Pi reaches the host and nothing else.

`sudo boards/rpi3/netboot-setup.sh remove` undoes everything but the TFTP root, the adapter taking its port's name when next plugged in.

## Never

- Program the OTP (`program_usb_boot_mode` or any other) without the operator's explicit approval: it is a one-time fuse.
- Keep the Pi's serial, MAC address or card identifiers in Git, a record or a fixture.
