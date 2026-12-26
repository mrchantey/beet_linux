# beet_linux

Linux image and board tooling for [Beet](https://github.com/mrchantey/beet), an OS for homegrown technology.

A board profile describes what boots on the hardware. An image combines that profile with a Linux userspace and a Beet runtime. The runtime runs BSX scenes independently of the board.

**Status**: no board runs a Beet runtime yet. The boards:

- `virt`, a QEMU guest, the shared userspace's test bed.
- [Pidgeot](boards/pidgeot/README.md), a Rockchip RK3326S photo frame whose BootROM runs no loader of ours, kept on its stock Android with the [kiosk APK](android/kiosk/README.md) as HOME.
- [rpi3](boards/rpi3/README.md), a Raspberry Pi 3 Model B booted over Ethernet from the host into RAM, its card holding `bootcode.bin` alone.

An existing Arch Linux machine installs the runtime as a Pacman package, [`arch/`](arch/README.md).

## Development

The Rust package depends on the Beet facade by path. Check out `beet` and `beet_linux` side by side. With Rust and `just` installed, run these commands from `beet_linux`.

```sh
just cli --help
just test
```

`main.bsx` is the host CLI entry. The `beet-linux` binary adds `LinuxPlugin` to the Beet runner.
