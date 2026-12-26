# beet_linux

Linux image and board tooling for [Beet](https://github.com/mrchantey/beet), an OS for homegrown technology.

A board describes the hardware an image boots on, and an image the software: a Linux userspace, a Beet runtime and the package it runs. The runtime runs BSX scenes independently of the board.

- **Image**: what a board boots, its kernel, the shared userspace, a runtime and a package, declared in BSX beside its board and built whole. A board's base image, the one a verb takes where none is named, adds nothing past the shared userspace, its board and, where the board runs one, a runtime.
- **Fragment**: part of an image's declaration that several images include, ie a screen's kernel drivers: Buildroot config text, kernel symbols, units and files, with a list of what it adds, which every image is audited against.
- **Guest**: the QEMU machine an image is tested in, the `virt` board.

[images/README.md](images/README.md) builds, audits and tests them.

**Status**: `virt` runs a Beet runtime, and no hardware board does yet. The boards:

- `virt`, the guest.
- [Pidgeot](boards/pidgeot/README.md), a Rockchip RK3326S photo frame whose BootROM runs no loader of ours, kept on its stock Android with the [kiosk APK](android/kiosk/README.md) as HOME.
- [rpi3](boards/rpi3/README.md), a Raspberry Pi 3 Model B booted over Ethernet from the host into RAM, its card holding `bootcode.bin` alone.

An existing Arch Linux machine installs the runtime as a Pacman package, [`arch/`](arch/README.md).

## Development

The Rust package depends on the Beet facade by path. Check out `beet` and `beet_linux` side by side. With Rust and `just` installed, run these commands from `beet_linux`.

```sh
just cli --help
just test
```

`just test` includes the Wayland server's tests, which link `libxkbcommon`. The host CLI is built without it.

`main.bsx` is the host CLI entry. The `beet-linux` binary adds `LinuxPlugin` to the Beet runner.
