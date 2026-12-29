# beet_linux

Linux image and board tooling for [Beet](https://github.com/mrchantey/beet), an OS for homegrown technology, and the runtime an image runs.

A board describes the hardware an image boots on, and an image the software: a Linux userspace, a Beet runtime and the package it runs. The runtime runs BSX scenes independently of the board.

- **Image**: what a board boots, its kernel, the shared userspace, a runtime and a package, declared in BSX beside its board and built whole. A board's base image, the one a verb takes where none is named, adds nothing past the shared userspace, its board and, where the board runs one, a runtime.
- **Fragment**: part of an image's declaration that several images include, ie a screen's kernel drivers: Buildroot config text, kernel symbols, units and files, with a list of what it adds, which every image is audited against.
- **Guest**: the QEMU machine an image is tested in, the `virt` board.

[images/README.md](images/README.md) builds, audits and tests them.

**Status**: `virt` runs a Beet runtime, and no hardware board does yet. The boards:

- `virt`, the guest.
- [Pidgeot](boards/pidgeot/README.md), a Rockchip RK3326S photo frame whose BootROM runs no loader of ours, kept on its stock Android with the [kiosk APK](android/kiosk/README.md) as HOME.
- [rpi3](boards/rpi3/README.md), a Raspberry Pi 3 Model B booted over Ethernet from the host into RAM, its card holding `bootcode.bin` alone.

An existing Arch Linux machine installs Beet with Pacman, for its terminal or as a desktop its login screen lists: [`arch/`](arch/README.md).

## A page on a machine's screen

`--server=screen` shows an entry's pages on the machine's own screen, worked by its keyboard and pointer, with no window server beneath it. An entry declares it as `<ScreenServer/>`, whose entity is the seat it takes, and an image whose screen is its page's sets `default_boot`, as [`images/packages/screen`](images/packages/screen/main.bsx) does. Of several screens it shows on the first, or on the one its `connector` names. Another desktop's login session already holds its machine's seat, so a page there wants a window, `--server=window`, and Beet's own is [a login session itself](arch/README.md#the-desktop).

A runtime takes the seat through seatd, as an account in the `seat` group, or from a login of logind's. One that is refused says why and asks again, and one switched away from with ctrl+alt+F2 keeps its page for the return. The module docs of `src/display` say how it fits together.

The cpu shows the page, or with the `gpu_screen` feature the gpu the screen is plugged into, where the launch names the server:

```sh
beet-linux --server=screen                      # the gpu, or the cpu where there is none fit
beet-linux --server=screen --screen-driver=gpu  # the gpu, or its reason and no page
beet-linux --server=screen --screen-driver=cpu
```

It takes a Vulkan driver that shows on a screen itself, as Mesa's do for most gpus and from 26.3 for a virtual machine's; the docs of `GpuScreenPlugin` list what is asked of one. A software gpu, ie a virtual machine's, is used where it is asked for by name.

## The runtime

`beet-linux` is one binary for the machine building an image and for the image itself, by its features:

| Feature | What it holds |
| --- | --- |
| `tools`, on by default | what builds an image and drives a board |
| `cli` | the binary's own entry loading, which every build names |
| `display` | `<ScreenServer/>`, linking libseat, libinput, libudev and libxkbcommon |
| `gpu_screen` | `display`, its page drawn and shown by the gpu, opening the Vulkan loader as it starts |
| `wayland` | `--server=wayland`, linking libxkbcommon |
| `terminal` | `display`, a workspace whose programs run in terminals, each in a sandbox |
| `applications` | `wayland`, what a person has installed opened in a workspace, beside its shells |
| `login_session` | [a login session's desktop](arch/desktop/main.bsx): `cli`, `applications` and `gpu_screen` |
| `desktop` | [a desktop in a window](examples/desktop/main.bsx), `just desktop`: `cli` and `applications`, linking wgpu |

An image's package names its runtime's features with the defaults off, so `["cli"]` is a runtime with neither, and `["cli", "display"]` one with a screen.

## Development

The Rust package depends on the Beet facade by path. Check out `beet` and `beet_linux` side by side. With Rust and `just` installed, run these commands from `beet_linux`.

```sh
just cli --help
just test
```

`just test` includes the Wayland server's tests and a page on a screen's, which need the development files of `libseat`, `libinput`, `libudev` and `libxkbcommon`. The host CLI is built without them.

`main.bsx` is the host CLI entry. The `beet-linux` binary adds `LinuxPlugin` to the Beet runner.
