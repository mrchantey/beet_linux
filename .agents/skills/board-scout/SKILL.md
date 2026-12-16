---
name: board-scout
description: Judge whether a device is worth hacking into a beet_linux board before buying or opening it, ie a photo frame, tablet, TV box or SBC. Use when asked to find, compare, shortlist or assess hackable devices, or when a device in hand is a candidate for a new `boards/<name>/`. Covers the gates that decide it, where the evidence lives, the read-only checks on a device in hand, and the verdict format.
---

# Board scout

A board is worth our time when Beet can run on it below the vendor's OS, recover from any mistake, and stay offline, all without a soldering iron if possible. Most of that is checkable before buying. Pidgeot, a Frameo frame on an RK3326S, failed two gates that were knowable up front: raw NAND, and a BootROM that runs no unsigned loader. Every gate below is there because skipping it cost days.

## The gates

Check them in order. A failed gate is a no unless the user accepts the cost it names.

1. **Storage is eMMC or SD, never raw NAND.** Raw NAND sits behind a closed vendor flash translation layer (Rockchip's `rk_nand`, Allwinner's `nand`), so mainline cannot read it without destroying it, and there is no `ums` backup, no mainline driver and no eMMC clock short to force maskrom. Evidence: a teardown photo (eMMC is a BGA labelled by Samsung, SK hynix, Kingston, Foresee and so on; raw NAND is a TSOP48), `ro.boot.storagemedia` or `storagemedia=` in the boot arguments, `/dev/block/mmcblk*` versus `rknand*`.
2. **The BootROM runs an unsigned loader on this exact SoC and board.** Secure boot fuses are per unit and per vendor, so evidence must be from the same model, ideally the same board revision: someone booting mainline or community U-Boot on it, or a UART log showing secure boot off (Rockchip prints `SecureBootEn` or similar in the DDR or SPL banner). A soft stock OS (unlocked AVB, permissive SELinux) is no evidence either way.
3. **A console.** UART pads or test points documented by someone who used them, or UART shared with the SD pins (many Rockchip and Allwinner SoCs mux it there, reachable with a microSD breakout). Without one, every failure is a black box.
4. **A recovery mode reachable without tweezers.** A maskrom or FEL button, a documented test pad, or a boot order that tries SD before internal storage. On Rockchip, a software path (`adb reboot loader`, `rkdeveloptool rd 3`) reaches maskrom but is warm, and a cold maskrom needs the button or a shorted eMMC clock.
5. **Mainline SoC support.** A device tree for the SoC in mainline Linux and U-Boot, ideally for this board or a close sibling. Vendor-only variants (the PX30S's SCMI clocks and OPP tables) mean carrying fixups by hand.
6. **Runs an existing Beet platform.** A board selects a runtime platform Beet already builds for (`linux-arm64` today), never a new one: a 64-bit Arm core, even where the vendor ships a 32-bit userspace.
7. **Nothing forces it online.** It boots and stays useful with no network, no account and no vendor activation.

## Where the evidence lives

- Mainline Linux `arch/arm64/boot/dts/<vendor>/` and U-Boot `configs/`, for the board or its SoC.
- postmarketOS wiki device pages (their "mainline" category and the per-device feature table), linux-sunxi wiki for Allwinner, Armbian and LibreELEC forums for TV boxes and SBCs.
- The photo-frame-dashboard docs (`wesbos/photo-frame-dashboard`, `docs/`), which record frames board by board, including UART, storage and boot results.
- XDA and vendor firmware dumps, for the stock boot chain: a `parameter.txt` or GPT naming partitions, an `idbloader`, the U-Boot banner.
- Teardowns and FCC ID filings (fccid.io), for board photos showing the storage chip and test pads.

Cite every claim with its source and say whether it was seen on this model, a sibling, or only the SoC.

## A device in hand

Only read. No flashing, no `ums`, no reboot into a mode that writes a boot instruction (`adb reboot bootloader`, `recovery`, `fastboot` on Android 11 write the misc partition), no network, and never record a serial, MAC or other identifier: the same rules as every board in this repo.

- Over ADB, if the stock OS offers it: `getprop ro.board.platform ro.boot.storagemedia ro.product.cpu.abilist ro.boot.verifiedbootstate`, `ls /dev/block`, `cat /proc/device-tree/compatible`, `uname -r`, `cat /proc/cpuinfo` for the core part number. A board with an existing `boards/<name>/` reads all of this through `just cli <name>/inspect`.
- Over USB: the vendor and product id of each mode it enumerates (`lsusb`, never `lsusb -v` against a BootROM mid-request).
- On the bench: photos of both board sides, the storage chip's marking, and any pads labelled `TX`, `RX`, `GND`, `MASK` or `RECOVERY`.

## The verdict

One table per candidate, one row per gate, then a one-line verdict and the cheapest next step.

| Gate | Finding | Source | Seen on |
| --- | --- | --- | --- |
| Storage | eMMC 8 GB, Foresee | teardown photo | this model |
| Unsigned BootROM | mainline U-Boot boots | postmarketOS page | sibling board |
| ... | | | |

A shortlist ranks candidates by gates passed, then price and availability, and names what would settle each unknown. A chosen board gets its own `boards/<name>/` with a README holding these findings, while raw captures and photos stay out of Git.
