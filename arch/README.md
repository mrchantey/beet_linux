# Beet on Arch Linux

`beet-bin` is a Pacman package of the Beet runtime a green night built and tested, for `x86_64`. Nothing compiles as it installs: the `PKGBUILD` names one night's release by its checksum, and `makepkg` refuses any other bytes. It is not in the AUR.

**Status**: no night has released a runtime yet, so the `PKGBUILD` names none and `makepkg` refuses it. The package is proved with a beet built locally, below.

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

The package provides `beet`, and conflicts with any package named `beet` and with `beets`, the music library manager, which owns `/usr/bin/beet` too. Pacman cannot see a beet put in a home folder, by arch-config's `beet-release.sh` or by cargo, and whichever comes first in `PATH` is the one that runs. The package names each one it finds as it installs or upgrades, leaves it alone, and says how to stop `beet-release.sh`. Keep one of the two.

## Whose files

| Pacman's, gone once removed | The user's own, left by a removal |
| --- | --- |
| `/usr/bin/beet`, the runtime | `~/.local/share/beet/`, what they write on a page and their home, `todos/` the example's |
| `/usr/bin/beet-todos`, the example's command | `~/.config/beet/`, their age identity and sealed secrets |
| `/usr/share/beet-bin/`, the example's page | `~/.cache/beet/`, its log among it, safe to delete |
| `/usr/share/licenses/beet-bin/` | `.beet/` in a folder whose page they opened |

The example's page is read only and shared by everyone on the machine. `beet-todos` opens it through a replica, so what a person writes is laid over it in their own folder and an upgrade changes the page beneath.

## Build and prove it

These run rootless in a container pinned by `arch.bsx`, and need `podman`. `--dry-run` prints any of them.

```sh
just cli arch/pin --night=2026-12-27     # move the PKGBUILD to a released night, for review
just cli arch/build                      # build it into out/arch/packages, keeping each night built
just cli arch/test                       # prove the two newest built
just cli arch/test --beet=../beet/target/release/beet   # or a local beet standing for two nights
```

`arch/test` boots a disposable Arch machine in QEMU with no network, logs in on its console as an ordinary person, and types each case: a clean install, an upgrade, a rollback and a removal, an upgrade the disk has no room for refused, a damaged package file mended by a whole one, another beet in a home named, and the page opening after the install and after the rollback, with what was typed on it. Before that, a download altered or cut short since its pin is refused. The machine's other files and packages and the person's own are compared after each. The console is logged under `out/arch/logs`.
