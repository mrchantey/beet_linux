# Images

A Buildroot external tree that builds every image from the same shared userspace. An image is its layers in order: the shared userspace here, its board under `boards/`, then each fragment it names under `fragments/`. Its runtime and package come last.

An image is declared beside its board, naming its fragments and the package its runtime runs. A fragment is declared beside the shared userspace, named by its folder under `fragments/`:

```bsx
<!-- boards/virt/board.bsx -->
<Image name="screen" fragments=["screen"] package="images/packages/screen"/>
<!-- images/userspace.bsx -->
<ImageFragment name="screen" devices=["Screen", "Keyboard", "Pointer"]/>
```

Every layer is a folder with the same parts, each optional:

| Part | What it adds |
| --- | --- |
| `buildroot.config` | Buildroot symbols, ie the packages it installs |
| `linux.config` | kernel symbols |
| `users.table` | the accounts it adds, as Buildroot writes them |
| `patches/<package>/` | fixes to a package Buildroot builds, each until its upstream releases it |
| `overlay/` | units and files, over the layers before it |
| `additions.txt` | the packages, drivers, enabled units, accounts, setuid files, libraries and programs opened in a terminal it adds, which the audit holds it to |

A later layer's symbol replaces an earlier one's, so a fragment can turn on what its board turned off. A symbol kconfig then drops for an unmet dependency fails the build, whichever layer asked for it.

Every pin is declared once, in BSX: the Buildroot release and the build container in `images/userspace.bsx`, a board's kernel and firmware in `boards/<board>/board.bsx`. The scripts hold none of their own. The board's route reads the declaration and passes the pins as the environment, refusing a board with an unpinned input before anything runs, and a script run without them refuses too.

Each pin is a file and its sha256, its url naming its revision: a release tarball, a commit's archive or a blob at a commit. `build.sh` fetches each into `out/dl` and refuses one that does not match its pin before Buildroot is read, falling back to Buildroot's mirror as Buildroot does. It also writes the pins as Buildroot hash files, so Buildroot checks every download against them, and runs `make source` so every input is verified before anything compiles.

```mermaid
flowchart TD
    Userspace[images/userspace.bsx: Buildroot, container, fragments] --> Route[just cli board/build]
    Board[boards/board/board.bsx: kernel, firmware, data source, images] --> Route
    Route -->|pins as env| Sysroot[images/build.sh sysroot: every layer's Buildroot packages]
    Sysroot -->|its libraries| Runtime[the runtime cross built, its package laid out]
    Runtime --> Assemble[images/build.sh image: the layers, the runtime and the package]
    Assemble --> Audit[images/audit.sh over the finished root]
    Audit --> Images[out/buildroot/board/image/images]
    Images --> VM[images/vm.sh: QEMU boot to the readiness line]
    Images --> Serve[just cli rpi3/serve: netboot of the Pi]
```

## Commands

```sh
just cli virt/manifest        # the board's inputs, pins and outputs
just cli virt/build --dry-run # print the script and pins the build would run with
just cli virt/build           # build out/buildroot/virt/base, rootless in the pinned container
just cli virt/vm              # boot it in QEMU with no network, exit 0 on BEET_READY and power off
just cli virt/test            # acceptance tests against the built image
just cli virt/build --image=screen # any other of the board's images, for every verb
just cli virt/vm --image=screen --step=screenshot:guest --step=key:a # drive the guest once it is ready
```

A build needs `podman`, and an image with a runtime Beet's cross build: `zig`, `cargo-zigbuild` and the `aarch64-unknown-linux-gnu` Rust target.

The first build compiles the glibc toolchain and takes the better part of an hour on 12 cores. Later builds reuse `out/`, where every image shares one compiler cache, `out/ccache`. Another `.config` starts an image over from that cache, since Buildroot neither rebuilds a package whose options changed nor removes one dropped. A browser takes hours more the first time, and up to 4 GB of memory for each file compiled at once. `CARGO_BUILD_JOBS` caps both halves of a build, Buildroot's and the runtime's, on a machine with other work to do. Every download is checked against Buildroot's hashes and cached in `out/dl`, which is gitignored with everything else under `out/`.

Ctrl+C, or the end of the script by any other means, ends its container too, and the next build goes on from there: a package left half made starts over, and an image is refused by `virt/vm` and `virt/test` until a build of it finishes. `container_test.sh`, the first case of `virt/test`, proves the first half.

## The shared userspace

- **Init.** systemd 256 on glibc, with a read-only root, an ext4 disk or an initramfs by the board, and `/var` a tmpfs populated from a factory. Networking daemons are off.
- **Runtime.** `beet-runtime.service` runs the image's package, `/usr/share/beet/package`, as the `beet` account. That is a link into `/usr/share/beet/sources`, where the package and each path dependency lie as they do in their checkouts. The root is read only, so the runtime compiles them in memory. An image that declares no package runs none.
- **Data.** The board's `data_source` is mounted at `/data`: a partition formatted by `systemd-makefs` when blank, or `tmpfs` to hold it in RAM.
- **Accounts.** `beet` is the non-root service account. Root has no login, and the getty generator is masked and a preset disables `getty@.service`, so no console offers one. Recovery is `systemd.debug_shell=<console>` on the kernel command line, which only whoever boots the image controls: a root shell on the console the board declares, ie `ttyAMA0` on `virt` and `ttyS1` on `rpi3`. Bare, it opens on `/dev/tty9`, which nobody reads over serial.
- **Secrets.** `beet-secrets.service` generates the installation identity in `/data/secrets` on first boot. Nothing shared is baked into the image.
- **Diagnostics.** `beet-diag` prints the build, root and data mounts, secret presence, network interfaces, forwarding, whether a recovery shell is open, memory, whether a screen is plugged into each connector and its first mode, how many keyboards and pointers there are, and failed units, never a secret or unique identifier. `/usr/libexec/beet/report` waits up to two minutes for startup to finish and two more for the runtime to answer, then prints the diagnostics, how often the kernel failed to unpack its root filesystem, a journal excerpt and the readiness line, `BEET_READY <build>` or `BEET_FAILED <build> ..`, which `beet-ready.service` puts on the console. It powers off when `beet.smoke` is on the kernel command line.
- **Build marker.** `/etc/beet-build` holds the board and a content hash of everything the image is made from: the configuration, every file of its layers, its runtime and its package. `build.sh` computes it once, passes it to the post-build script as `BEET_BUILD` and writes it to `images/beet-build`.

## The runtime

An image's `package` is a folder whose entry declares one `<Runtime>` for the board's platform. The build lays out the package's own files, refusing one that does not compile from those alone, and builds the runtime against the libraries of the image itself, so a binding links the version the image holds.

A package answers its image's build marker on one route, over the folder the image keeps it in:

```bsx
<Route path="image" {(FsStore{path:"/usr/share/beet/image"}, ServeBlobs)}/>
```

`BEET_READY` waits for `/image/build` to answer the image's own build marker, never for the unit to start, so a runtime that starts and then serves nothing is a failed boot. So is a root filesystem whose archive was damaged on its way into RAM: the kernel logs it and boots what it unpacked, and the report refuses it.

A runtime listens on the loopback alone. A board with a network it should answer on says so in its `overlay/`, setting `BEET_HOST` in a drop-in of `beet-runtime.service`, ie `rpi3` for its cable to the host, so every image of that board answers there and its package is the one a guest is tested with.

## The kiosk

The `kiosk` fragment shows the package's own page full screen, over a board's screen fragment: `<Image name="kiosk" fragments=["screen", "kiosk"] package="images/packages/kiosk"/>`. The browser is WPE WebKit and its launcher Cog, both the pinned Buildroot's, drawing through the kernel's display driver with no compositor.

`beet-kiosk.service` runs it as the `kiosk` account, each web process in WebKit's own sandbox. It waits for the runtime to answer, shows a plain error in the page's place for as long as it does not, and starts the browser again when it ends, five starts in five minutes and then no more. A page that hangs in a browser still running stays as it is.

The unit reaches the loopback and no other host. Within it Cog's content filter, written from the page's address, holds the screen to that one page, put back in place of any other, and what the page loads to the runtime's own host.

A package a kiosk shows answers `/`, holds every screen it has in that page, and ships the runtime its page needs in the tab, which the build lays out with it.

## A Raspberry Pi's screen

The `screen` fragment takes a seat's display, keyboard and pointer, whatever drives them. A board with hardware of its own adds that as another fragment, so an image showing nothing is without it: `vc4` is a Raspberry Pi's HDMI, ie `fragments=["screen", "vc4"]`. A USB keyboard or pointer needs nothing more, the Pi's kernel having their drivers.

## Programs with windows of their own

The `wayland` fragment holds two programs Beet did not build, `foot` and `weston-terminal`, over a board's screen fragment: `<Image name="wayland" fragments=["screen", "counter", "wayland"] package="images/packages/wayland"/>`. The runtime is their Wayland server (`src/wayland`), so no other is in the image: `package/weston` leaves out the compositor its terminal comes with. Each draws by shared memory, on the CPU.

The package is a workspace, and what it opens is what it mounts: one `<WaylandLauncher/>` a program, naming its command and the page showing its window. A launch names no command, so any other program is refused, and so is a caller other than whoever is at the screen, the runtime's own `http` among them.

Each program runs in the `<Environment>` its launcher is beneath, held by Beet's sandbox. It sees the image read only, no screen, keyboard, pointer or data, and no network, the machine's loopback included, in the memory declared. `beet-runtime.service` is delegated its cgroup for this, so the kernel holds each sandbox to its ceiling with nobody logged in, ending a program past its own whole and leaving the others running.

A program's own keys are not in the audit's inventory. `foot` opens another window at `Ctrl+Shift+N`, running its account's shell and not what its launcher gave it, and `beet` in `users.table` has `/bin/false` for one, so nothing opens. An account given a shell would open it.

To offer another program or another version of one:

1. Add its Buildroot package to the fragment's `buildroot.config`, with the fonts and locale it needs. A version Buildroot does not pin is a package of its own under `package/`, with its hash.
2. Add its launcher to the package, under an environment declaring what it may have.
3. Build. The audit names each package, library and unit the fragment's `additions.txt` does not declare, and passes once it does.

The image then has a build marker of its own, `/etc/beet-build`, which its runtime answers.

## Measuring an image

The `measure` fragment is for a test image of a board with no shell, ie `rpi3/wayland-measure`. A unit writes what the runtime and each program in a sandbox use of memory and cpu, how long frames take to draw and what the page is on, a set of lines every five seconds. The package's own `/image/measure` answers them, so `just cli rpi3/runtime/image/measure` reads a board over its cable, and `images/fragments/measure/overlay/usr/libexec/beet/measure` says what each line holds. It opens no shell and takes no question, and no shipped image names it.

## The audit

`audit.sh` runs over the finished root as each filesystem is made, so an image that fails is never written. It refuses a login of any kind, anything turning forwarding on, a missing build marker, a declared package or its runtime absent, a runtime needing a library the image lacks, and a program the package opens that no layer adds.

It then takes the image's inventory: each package, kernel driver, enabled unit, account, setuid file, library the runtime links past the C library, and program its package lets a person open, with what it is given. Every line must be in the `additions.txt` of one of the image's layers and every line of those in the image, but for a library a fragment offers and the package's runtime does not link. A layer that adds something says so in the same change, and a build it did not declare fails with the lines missing, ie `undeclared driver virtio_gpu`. What a layer's `overlay/` and `linux.config` hold is declared there, so the inventory lists neither its files nor a kernel option that is no driver.

A board with rules of its own adds an audit beside its image, ie `boards/rpi3/audit.sh`. Both refuse and prove what they refuse through `refuse.sh`.

## Terminals

An image with the `terminal` fragment opens a program in a terminal of its workspace, as a PTY session its package's `<Shell>` starts, whatever program that names:

- **No shell a person can open.** `bash` is in every image, since its units are scripts, but nothing lets a person at the screen run it: no login, and no launcher naming it. Each program a `<Shell>` or a `<WaylandLauncher>` runs is a line of the inventory, ie `program /usr/libexec/beet/counter`, read of the package's documents by beet itself, so an image offering another is refused until a layer declares it.
- **The development image** is `shell`, the one with the `shell` fragment, which declares `bash`. Its package is the `terminal` image's with that program slotted in, so what is proved of the one holds of the other. No image a person is given is built from it.
- **The holder** is a unit of its own, `beet-holder.service`, keeping each program while the runtime showing it is left or started again. Both keep their state under `/run/beet`, where its socket is, and a session declared `held="service"` waits for it and never starts another, which would end with the runtime.
- **The program** the image opens is `counter`, the `counter` fragment's, which counts the keys it is given and shows what it has seen in blocks of color, for a test to read off the screen. The `wayland` image runs the same one in both its terminals. A key held in mind is the process's own memory, so a test finding it has found that process.
- **What a terminal costs** is printed as the `shell` image is tested, as the runtime's and the holder's processor time and memory at a prompt, thirty seconds later, and once sixty thousand lines are printed. The same case holds them to a bound far above what they are.
- **Each program's sandbox** is made in the holder's own cgroup, which its unit is delegated, so it needs no user's systemd either. It sees the image read only, no device and no data, and has no network but a loopback of its own, in the memory its environment declares.
- **A user's panes** are kept in `/data/beet`, so the next launch shows them where they were. Nothing is focused as it opens, and `Alt` with an arrow goes to a pane. The page `Keys` lists what each key does.

## The guest

A boot exits 0 on `BEET_READY` and a clean power off, and each way it fails has a code of its own, listed in `vm.py`.

A guest has the devices its image's fragments ask for and no network. `--step`, one per action, drives it over QEMU's control channel once it is ready: a screenshot, a wait for a color to be shown or gone, a line typed on its console, keys pressed or a line of them typed, the pointer moved or clicked, or a wait for a line of its console. `vm.py` lists them.

A board boots on the QEMU machine nearest it, `virt` its own and `rpi3` the emulated `raspi3b`, whose Ethernet and display QEMU does not emulate. Its keyboard and pointer are on its USB port, and what it shows is the board's alone to tell. Each boot writes its full serial log to `out/vm/`. A root disk boots from a throwaway qcow2 overlay and `/data` from a blank disk, so the built images are never written.
