# Pidgeot

A Frameo photo frame on a Rockchip RK3326S (PX30S) with 1 GiB LPDDR3, raw NAND, an SD slot and an 800×1280 MIPI DSI panel with Silead touch. Its stock Android stays untouched but for its declared profile: the [kiosk APK](../../android/kiosk/README.md) as HOME, the vendor's packages disabled or uninstalled, and the proxy box's Wi-Fi network as its only network, which also sets its clock. Its BootROM's USB download reaches maskrom but runs no loader of ours, most likely because secure boot is fused, so nothing of ours boots below Android.

## Host setup

USB access to the frame's Rockchip loader and maskrom, both `2207:330d`, needs a udev rule and `rkdeveloptool`, the fallback should Android need restoring. ADB access comes from the distribution's `android-udev` rules.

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

`pidgeot/usb-stage` reports the stage the frame shows, or with `--until` follows it to one, refusing any other identity and any mass-storage interface. It only reads the bus.

Every stage returns to Android with a DC power cycle. Never use `adb reboot bootloader`, `recovery` or `fastboot`, which write a boot instruction to internal storage, and never the `ums` boot mode, which exposes internal storage to the host.
