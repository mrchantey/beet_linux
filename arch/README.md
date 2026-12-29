# Beet on Arch Linux

Two Pacman packages, each of a runtime a green night released, for `x86_64`: built once from sources whose every test passed, and seen to start before it was uploaded. The tests ran on builds of their own, not on that file. Neither is in the AUR.

| Package | What it is |
| --- | --- |
| `beet-bin` | Beet's own runtime, for the terminal |
| `beet-desktop-bin` | Beet as a desktop, which a login screen lists beside any other |

Nothing compiles as one installs: its `PKGBUILD` names one night's release by its checksum, and `makepkg` refuses any other bytes. Neither needs the other.

**Status**: no night has released a runtime yet, so each `PKGBUILD` names none and `makepkg` refuses it. The packages are proved with runtimes built locally, below.

## Install, upgrade, roll back, remove

```sh
cd arch/beet-bin
makepkg -si                                          # install, or upgrade once the folder names a newer night
beet-todos                                           # open an example page in this terminal, Ctrl+C quits
sudo pacman -U beet-bin-<older version>.pkg.tar.zst  # roll back to a package kept in this folder
sudo pacman -Rs beet-bin                             # remove
```

Pacman verifies no unsigned package file named by hand, so a damaged one fails as it unpacks, with an error and the installed beet gone. Install a whole one to mend it.

The version is Beet's and the night's, ie `0.0.9.20261227`. Keep the package file of each night you may want back, since only the newest seven nights stay released.

Nothing starts by itself. The package holds no service, and a page opens only when `beet` or `beet-todos` is run.

## One installer a machine

`beet-bin` provides `beet`, and conflicts with any package named `beet` and with `beets`, the music library manager, which owns `/usr/bin/beet` too. Pacman cannot see a beet put in a home folder, by arch-config's `beet-release.sh` or by cargo, and whichever comes first in `PATH` is the one that runs. The package names each one it finds as it installs or upgrades, leaves it alone, and says how to stop `beet-release.sh`. Keep one of the two.

## Whose files

| Pacman's, gone once removed | The user's own, left by a removal |
| --- | --- |
| `/usr/bin/beet`, the runtime | `~/.local/share/beet/`, what they write on a page and their home, `todos/` the example's |
| `/usr/bin/beet-todos`, the example's command | `~/.config/beet/`, their age identity and sealed secrets |
| `/usr/share/beet-bin/`, the example's page | `~/.cache/beet/`, its log among it, safe to delete |
| `/usr/share/licenses/beet-bin/` | `.beet/` in a folder whose page they opened |

The example's page is read only and shared by everyone on the machine. `beet-todos` opens it through a replica, so what a person writes is laid over it in their own folder and an upgrade changes the page beneath.

## The desktop

`beet-desktop-bin` adds `Beet` to the login screen, and changes nothing else about the machine: every other desktop is there as it was, and stays the one each person last chose until they choose this.

```sh
cd arch/beet-desktop-bin
makepkg -si      # then log out, and choose `Beet` at the login screen
beet-desktop     # or, with no login screen, from a terminal of the machine's own (Ctrl+Alt+F3)
```

Its page is a workspace. `Applications` lists what is installed on the machine, by name, each opening in the place of that list: Pacman installs and removes them, and the list follows within a second or so. `Terminal` opens a shell. Each is in a pane, moved, resized and closed by the keys `Keys` lists. `Log out` ends it all and gives the login screen back.

### Whose it is

It runs as whoever logged in, with their files and their applications, and no other person of the machine reaches it. The sockets its applications draw through are in their own `$XDG_RUNTIME_DIR/beet`, the one its terminals are held by in `~/.local/state/beet`, each folder open to them alone. Two people logged in at once have a desktop each.

It asks for no administrator and starts no service of the machine's. The screen, the keyboard and the pointer are given to it by logind, as to any desktop, and taken back as it ends.

### What survives what

| When | Terminals | Applications |
| --- | --- | --- |
| the page of one is closed | go on | go on |
| the desktop crashes, and starts again by itself | go on | end |
| the package is upgraded | go on, on the older until next login | the same |
| the package is removed | go on until their last login ends | the same |
| they log out | end with their last login | end |

`beet-holder.service`, a unit of their own systemd, holds the terminals. The desktop starts it, and nothing enables it. A desktop lost three times in a row, each within half a minute of starting, is given up for the login screen. What it said is in the journal, `journalctl --user --identifier=beet-desktop`.

### Whose files

| Pacman's, gone once removed | The user's own, left by a removal |
| --- | --- |
| `/usr/lib/beet-desktop-bin/beet-linux`, the runtime | `~/.local/share/beet/desktop/`, which panes they had open and where |
| `/usr/bin/beet-desktop`, `/usr/share/wayland-sessions/beet.desktop`, the login screen's entry | `~/.local/state/beet/`, where their terminals are held |
| `/usr/lib/systemd/user/beet-holder.service`, their terminals' unit | `~/.cache/beet/`, safe to delete |
| `/usr/share/beet-desktop-bin/`, its pages, `/usr/share/licenses/beet-desktop-bin/` | |

### What it does not do yet

- The keyboard is laid out as a US one inside an application, whatever the machine's own layout.
- An application draws with the processor, whatever draws the page. One that needs OpenGL or Vulkan of a real GPU is slow, or does not start.
- What is copied in an application is pasted in that application alone.
- There is no screen lock, notification, file dialog of the desktop's own or X11 application.

## Build and prove them

These run rootless in a container pinned by `arch.bsx`, and need `podman`. `--dry-run` prints any of them. Those of `beet-desktop-bin` are the same under `arch/desktop/`.

```sh
just cli arch/pin --night=2026-12-27     # move its PKGBUILD to a released night, for review
just cli arch/build                      # build it into out/arch/packages, keeping each night built
just cli arch/test                       # prove the two newest built
just cli arch/test --runtime=../beet/target/release/beet   # or a local beet standing for two nights
```

`arch/test` boots a disposable Arch machine in QEMU with no network, logs in on its console as an ordinary person, and types each case: a clean install, an upgrade, a rollback and a removal, an upgrade the disk has no room for refused, a damaged package file mended by a whole one, another beet in a home named, and the page opening after the install and after the rollback, with what was typed on it. Before that, a download altered or cut short since its pin is refused. The machine's other files and packages and the person's own are compared after each. The console is logged under `out/arch/logs`.

## A page on the guest's screen

```sh
cargo build --release --features=cli,gpu_screen
just cli arch/screen --runtime=target/release/beet-linux
```

`arch/screen` boots the same guest with a screen, a keyboard, a pointer and a software GPU, logs in at its own terminal as an ordinary person, and opens [`images/packages/screen`](../images/packages/screen/main.bsx) there with no window server: the GPU refused and the CPU taking over, for want of a driver and of the right to its device, the page worked by key and by click, left with Ctrl+Alt+F3 and returned to, taken away while a frame is on its way, ended and run again. Each picture is read from the memory the guest's screen shows, and kept under `out/arch/logs/screen-pictures`.

On a machine with a GPU of its own, `just screen-here` shows the same page on that machine's own screen, with no guest: it asks for sudo, takes the screen from the desktop for about half a minute and gives it back. It checks that the GPU's frames reach the screen, that the page leaves for the desktop and returns, and that it ends well. What the page looks like, and that Tab and Enter work it, is for whoever watches.

The guest's GPU is software on the machine running the test. It proves how a page takes a screen, lets go of it and is refused one, and says nothing of a real GPU's driver or speed. It asks for Mesa 26.3 in the guest, which the pinned day has.

## The desktop's guest

```sh
cargo build --release --no-default-features --features login_session
just cli arch/desktop/test --runtime=target/release/beet-linux
```

`arch/desktop/test` boots an Arch machine with that screen, a login screen (greetd with tuigreet), another desktop (Weston) and two people, and works it by its keyboard and pointer alone, the console only watching and installing. Beet is installed and chosen at the login screen. Firefox comes from Arch's own repositories while the list of applications is open, is opened from it and shows a local page, which takes a key, a click and a menu of its own. A terminal is typed in beside it. The second person logs in at another terminal, is refused both of the first's sockets and has a desktop of their own at once. Then the runtime is killed, the package upgraded under a desktop in use, the runtime killed until it is given up, its script ended by a signal, and the package removed, Weston starting again after each and the machine's other files the same throughout. The pictures are kept under `out/arch/logs/login-pictures`.

The first person's desktop finds the guest's software GPU and passes it over for the CPU, as it should, and the second's asks for that GPU by name. So the guest proves both ways a desktop is drawn, and not a real GPU's driver. That is looked at on a machine with one: log out, choose `Beet`, and `journalctl --user --identifier=beet-desktop | grep 'shown by'` names what draws it.
