# Images

A Buildroot external tree that builds every image from the same shared userspace. An image is its layers in order: the shared userspace here, its board under `boards/`, then each fragment it names under `fragments/`. Its runtime and package come last.

An image is declared beside its board and a fragment beside the shared userspace, each named by its folder:

```bsx
<!-- boards/virt/board.bsx -->
<Image name="screen" fragments=["screen"] package="images/base"/>
<!-- images/userspace.bsx -->
<ImageFragment name="screen" devices=["Screen", "Keyboard", "Pointer"]/>
```

Every layer is a folder with the same parts, each optional:

| Part | What it adds |
| --- | --- |
| `buildroot.config` | Buildroot symbols, ie the packages it installs |
| `linux.config` | kernel symbols, merged over the board's |
| `overlay/` | units and files, over the layers before it |
| `additions.txt` | the list of everything it puts in an image, which the audit holds it to |

A symbol kconfig drops for an unmet dependency fails the build, whichever layer asked for it.

Every pin is declared once, in BSX: the Buildroot release and the build container in `images/userspace.bsx`, a board's kernel and firmware in `boards/<board>/board.bsx`. The scripts hold none of their own. The board's route reads the declaration and passes the pins as the environment, refusing a board with an unpinned input before anything runs, and a script run without them refuses too.

Each pin is a file and its sha256, its url naming its revision: a release tarball, a commit's archive or a blob at a commit. `build.sh` fetches each into `out/dl` and refuses one that does not match its pin before Buildroot is read, falling back to Buildroot's mirror as Buildroot does. It also writes the pins as Buildroot hash files, so Buildroot checks every download against them, and runs `make source` so every input is verified before anything compiles.

```mermaid
flowchart TD
    Userspace[images/userspace.bsx: Buildroot, container, fragments] --> Route[just cli board/build]
    Board[boards/board/board.bsx: kernel, firmware, data device, images] --> Route
    Route -->|pins as env| Packages[images/build.sh packages: every layer's packages]
    Packages -->|sysroot| Runtime[the runtime cross built, its package laid out]
    Runtime --> Assemble[images/build.sh image: the layers, the runtime and the package]
    Assemble --> Audit[images/audit.sh over the finished root]
    Audit --> Images[out/buildroot/board/image/images]
    Images --> VM[images/vm.sh: QEMU boot with readiness markers]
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

The first build compiles the glibc toolchain and takes the better part of an hour on 12 cores. Later builds reuse `out/`, where every image shares one compiler cache, `out/ccache`. Another `.config` starts an image over from that cache, since Buildroot neither rebuilds a package whose options changed nor removes one dropped. Every download is checked against Buildroot's hashes and cached in `out/dl`, which is gitignored with everything else under `out/`.

## The shared userspace

- **Init.** systemd 256 on glibc, with a read-only root, an ext4 disk or an initramfs by the board, and `/var` a tmpfs populated from a factory. Networking daemons are off.
- **Runtime.** `beet-runtime.service` runs the image's package, `/usr/share/beet/package`, as the `beet` account. The root is read only, so the runtime compiles the package in memory. An image that declares no package runs none.
- **Data.** The board's `data_device` is mounted at `/data`: a partition formatted by `systemd-makefs` when blank, or `tmpfs` to hold it in RAM.
- **Accounts.** `beet` is the non-root service account. Root has no login, and the getty generator is masked and a preset disables `getty@.service`, so no console offers one. Recovery is `systemd.debug_shell` on the kernel command line, which only whoever boots the image controls.
- **Secrets.** `beet-secrets.service` generates the installation identity in `/data/secrets` on first boot. Nothing shared is baked into the image.
- **Diagnostics.** `beet-diag` prints the build, root and data mounts, secret presence, network interfaces, forwarding, memory and failed units, never a secret or unique identifier. `/usr/libexec/beet/report` waits for startup to finish and for the runtime to answer, then prints the diagnostics, a journal excerpt and `BEET_READY <build>` or `BEET_FAILED <build> ..`, which `beet-ready.service` puts on the console. It powers off when `beet.smoke` is on the kernel command line.
- **Build marker.** `/etc/beet-build` holds the board and a content hash of everything the image is made from: the configuration, every file of its layers, its runtime and its package. `build.sh` computes it once, passes it to the post-build script as `BEET_BUILD` and writes it to `images/beet-build`.

## The runtime

An image's `package` is a folder whose entry declares one `<Runtime>` for the board's platform. The build lays out the package's own files, refusing one that does not compile from those alone, and builds the runtime against the libraries of the image itself, so a binding links the version the image holds.

A package answers its image's marker on one route, over the folder the image keeps it in:

```bsx
<Route path="image" {(FsStore{path:"/usr/share/beet/image"}, ServeBlobs)}/>
```

`BEET_READY` waits for `/image/build` to answer the image's own marker, never for the unit to start, so a runtime that starts and then serves nothing is a failed boot.

## The audit

`audit.sh` runs over the finished root as each filesystem is made, so an image that fails is never written. It refuses a login of any kind, anything turning forwarding on, a missing marker and a runtime needing a library the image lacks.

It then takes the image's inventory: each package, kernel driver, enabled unit, account and setuid file. Every line must be in the `additions.txt` of one of the image's layers and every line of those in the image. A layer that adds something says so in the same change, and a build it did not declare fails with the lines missing, ie `undeclared driver virtio_gpu`. A board with rules of its own adds an audit beside its image, ie `boards/rpi3/audit.sh`.

## VM exit codes

| Code | Meaning |
| --- | --- |
| 0 | `BEET_READY` and a clean power off |
| 3 | `BEET_FAILED`, with each failed unit's journal |
| 4 | no marker before the timeout, with the last serial lines |
| 5 | QEMU stopped before a marker, ie a kernel panic |
| 6 | a marker, but no clean power off |
| 7 | ready, but a step failed |

A guest has the devices its image's fragments ask for and no network. `--step`, one per action, drives it over QEMU's control channel once it is ready: a screenshot, one pixel's color, a key, a pointer move, or a wait for a line of its console. `vm.py` lists them. The `virt` board's `smoke-guest` prints what the guest's kernel makes of each, which `virt/test` reads.

A board boots on the QEMU machine nearest it, `virt` its own and `rpi3` the emulated `raspi3b`, whose Ethernet QEMU does not emulate. Each boot writes its full serial log to `out/vm/`. A root disk boots from a throwaway qcow2 overlay and `/data` from a blank disk, so the built images are never written.
