# Pidgeot

A Frameo photo frame on a Rockchip RK3326S (PX30S) with 1 GiB LPDDR3, raw NAND, an SD slot and an 800×1280 MIPI DSI panel with Silead touch. Its stock Android stays offline and untouched. The RAM boot over USB reaches maskrom, but this unit's BootROM runs no downloaded loader, most likely because secure boot is fused, so Beet does not run on it below Android.

## Host setup

USB access to the frame's Rockchip loader and maskrom, both `2207:330d`, and to our own gadgets on `1209:0001`, needs a udev rule and `rkdeveloptool`, plus `fastboot` from the distribution's `android-tools`. ADB access comes from the distribution's `android-udev` rules.

```sh
sudo install -m 644 boards/pidgeot/70-rockchip-usb.rules /etc/udev/rules.d/
sudo udevadm control --reload-rules

git clone https://github.com/rockchip-linux/rkdeveloptool
cd rkdeveloptool
git checkout 304f073
autoreconf -i
./configure --prefix="$HOME/.local"
make install
```

Building `rkdeveloptool` needs `libusb`, `autoconf`, `automake` and a C++ compiler, but no root.

## USB stages

The frame announces each boot stage as a distinct USB identity, so a host can follow it without a display or serial console.

| Stage | USB id | Distinguished by | Entered by |
| --- | --- | --- | --- |
| Android, photo transfer | `2207:0007` | id | default with ADB access off |
| Android, ADB | `2207:0006` | id | Frameo's beta ADB access |
| Loader, vendor U-Boot rockusb | `2207:330d` | `rkdeveloptool ld` reports `Loader`, bcdUSB 2.01 | `adb reboot loader` |
| Maskrom, the BootROM | `2207:330d` | `rkdeveloptool ld` reports `Maskrom`, bcdUSB 2.00 | `rkdeveloptool rd 3` from the loader |
| Our U-Boot, fastboot | `1209:0001` | interface `ff/42/03`, product `beet-uboot <marker>` | `rkdeveloptool db <loader>` from maskrom |
| Our kernel, CDC ACM | `1209:0001` | interface `02/02/*`, product `beet-linux <marker>`, console line `BEET_MARKER <marker>` | `fastboot boot <image>` from our U-Boot |

`pidgeot/ram-boot` walks these stages from Android ADB to our kernel and back, refusing any other identity and any mass-storage interface. It prints its walk unless given `--execute`.

Every stage returns to Android with a DC power cycle. Never use `adb reboot bootloader`, `recovery` or `fastboot`, which write a boot instruction to internal storage, and never the `ums` boot mode, which exposes internal storage to the host.

## RAM boot image

`just cli pidgeot/build` builds everything the RAM boot sends, rootless in the pinned container, every input pinned in `board.bsx`. Nothing in it can reach the frame's NAND, keep state or name the unit.

```mermaid
flowchart TD
    DDR[rkbin DDR init v2.12] --> UBoot[mainline U-Boot 2026.07: usb471 DDR init, usb472 SPL, BL31, U-Boot]
    BL31[rkbin BL31 v1.37] --> UBoot
    UBoot -->|merged by ram-boot| Loader[loader.bin]
    Kernel[Rockchip develop-6.1 kernel] --> Boot[boot.img, a FIT]
    DTS[dts/rk3326-pidgeot.dts] --> Boot
    Init[initramfs/init.c] --> Boot
    Loader -->|rkdeveloptool db| Fastboot[beet-uboot marker, fastboot]
    Boot -->|fastboot boot| Acm[beet-linux marker, ACM console]
```

| File | What it is |
| --- | --- |
| `buildroot.config` | the board's Buildroot fragment over the shared `images/userspace.config` |
| `linux.config` | the kernel fragment over `px30_linux_defconfig`: no MTD, vendor NAND or flash drivers, mass storage, radios or DDR frequency scaling |
| `uboot.config` | U-Boot over `evb-px30`: the maskrom images, fastboot on `1209:0001` straight from boot, the environment nowhere, no MMC, NAND, SPI flash, USB host, ums, rockusb or fastboot flash |
| `uboot/` | U-Boot's own device tree, only the SoC and the OTG port, without the OTP id cell |
| `patches/uboot/` | the fastboot gadget's product string from Kconfig, so it can carry the marker, and `SPL_MMC` defaulting on only with `MMC` |
| `dts/rk3326-pidgeot.dts` | the kernel's device tree, see below |
| `initramfs/` | the init and its initramfs list: an ACM gadget repeating `BEET_MARKER <marker>` once a second |
| `boot.its` | the FIT: kernel, device tree and initramfs, each hashed and checked by U-Boot before booting |
| `post-image.sh` | audits, then assembles `boot.img` and `beet-build` |
| `audit.sh` | the audit, and with `--self-test` proof that it refuses each forbidden variant |

The outputs land in `out/buildroot/pidgeot/images/`, their hashes in `images.sha256` beside it and every input with its license in `inputs.txt`. The rkbin blobs stay in `out/dl/firmware`. Their license allows using, copying and redistributing them, but not reverse engineering them.

```sh
just cli pidgeot/build
just cli pidgeot/test
just cli pidgeot/ram-boot
```

`pidgeot/ram-boot` reads the last build: it merges U-Boot's `usb471` and `usb472` images into the Rockchip boot loader `rkdeveloptool db` takes, written to `out/buildroot/pidgeot/ram-boot/loader.bin`, sends `boot.img`, and expects the marker in `beet-build` from both gadgets.

`pidgeot/test` runs the audit's self-test, checks the outputs against their recorded hashes and the FIT layout, refuses bad pins, and rebuilds the kernel, U-Boot and RAM boot from scratch to prove their outputs reproduce byte for byte. The rootfs is not compared, since `mke2fs` gives each build a fresh UUID and hash seed.

## Device tree

`dts/rk3326-pidgeot.dts` describes the frame for Rockchip's `develop-6.1` kernel. Its values come from the stock tree after the vendor U-Boot's PX30S fixups, so it carries those fixups itself: SCMI CPU and GPU clocks, the px30s OPP tables and pin drive strengths. Both NAND controller bindings, eMMC and SPI flash stay disabled, DDR frequency scaling stays off until it is seen to work under the 333 MHz DDR blob, and the tree holds no serial number, unique id cell, MAC address or bootargs.

The build compiles it with `cpp` and `dtc` against the pinned kernel and audits the result before it reaches the FIT. Besides the storage and identifier checks every tree gets, the audit requires the SD slot, USB OTG as a peripheral, the panel with its init sequence, backlight, PMIC regulators and touch, SCMI clocks and px30s OPP tables, and no dtc warning beyond those the vendor SoC tree raises alone.
