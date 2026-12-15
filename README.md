# beet_linux

Linux image and board tooling for [Beet](https://github.com/mrchantey/beet), an OS for homegrown technology.

A board profile describes what boots on the hardware. An image combines that profile with a Linux userspace and a Beet runtime. The runtime runs BSX scenes independently of the board.

**Status**: CLI scaffold only. The first target is a Rockchip RK3326S photo frame, [Pidgeot](boards/pidgeot/README.md), running a minimal Buildroot system with systemd and Beet’s character-cell UI, booted from RAM over USB. There is no bootable image yet.

## Development

The Rust package depends on the Beet facade by path. Check out `beet` and `beet_linux` side by side. With Rust and `just` installed, run these commands from `beet_linux`.

```sh
just cli --help
just test
```

`main.bsx` is the host CLI entry. The `beet-linux` binary adds `LinuxPlugin` to the Beet runner.
