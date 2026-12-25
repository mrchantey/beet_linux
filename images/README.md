# Images

A Buildroot external tree that builds every board's image from the same shared userspace. The board directories under `boards/` add only what differs: CPU, kernel, root filesystem format, storage and board overlay.

Every pin is declared once, in BSX: the Buildroot release and the build container in `images/userspace.bsx`, a board's kernel and firmware in `boards/<board>/board.bsx`. The scripts hold none of their own. The board's route reads the declaration and passes the pins as the environment, refusing a board with an unpinned input before anything runs, and a script run without them refuses too.

Each pin is a file and its sha256, its url naming its revision: a release tarball, a commit's archive or a blob at a commit. `build.sh` fetches each into `out/dl` and refuses one that does not match its pin before Buildroot is read, falling back to Buildroot's mirror as Buildroot does. It also writes the pins as Buildroot hash files, so Buildroot checks every download against them, and runs `make source` so every input is verified before anything compiles.

```mermaid
flowchart TD
    Userspace[images/userspace.bsx: Buildroot, container base, apt snapshot] --> Route[just cli board/build]
    Board[boards/board/board.bsx: kernel, firmware, data device] --> Route
    Route -->|pins as env| Build[images/build.sh board]
    Shared[userspace.config, overlay, users.table] --> Build
    Config[boards/board: buildroot.config, overlay] --> Build
    Build --> Images[out/buildroot/board/images]
    Images --> VM[images/vm.sh: QEMU boot with readiness markers]
    Images --> Serve[just cli rpi3/serve: netboot of the Pi]
```

## Commands

```sh
just cli virt/manifest        # the board's inputs, pins and outputs
just cli virt/build --dry-run # print the script and pins the build would run with
just cli virt/build           # build out/buildroot/virt, rootless in the pinned container
just cli virt/vm              # boot it in QEMU with no network, exit 0 on BEET_READY and power off
just cli virt/test            # acceptance tests against the built image
```

The first build compiles the glibc toolchain and takes the better part of an hour on 12 cores. Later builds reuse `out/`. Every download is checked against Buildroot's hashes and cached in `out/dl`, which is gitignored with everything else under `out/`.

## The shared userspace

- **Init.** systemd 256 on glibc, with a read-only root, an ext4 disk or an initramfs by the board, and `/var` a tmpfs populated from a factory. Networking daemons are off.
- **Data.** The board's `data_device` is mounted at `/data`: a partition formatted by `systemd-makefs` when blank, or `tmpfs` to hold it in RAM.
- **Accounts.** `beet` is the non-root service account. Root has no login, and the getty generator is masked so no console offers one. Recovery is `systemd.debug_shell` on the kernel command line, which only whoever boots the image controls.
- **Secrets.** `beet-secrets.service` generates the installation identity in `/data/secrets` on first boot. Nothing shared is baked into the image.
- **Diagnostics.** `beet-diag` prints the build, root and data mounts, secret presence, network interfaces, forwarding, memory and failed units, never a secret or unique identifier. `/usr/libexec/beet/report` waits for startup to finish, then prints the diagnostics, a journal excerpt and `BEET_READY <build>` or `BEET_FAILED <build> ..`, which `beet-ready.service` puts on the console. It powers off when `beet.smoke` is on the kernel command line.
- **Build marker.** `/etc/beet-build` holds the board and a content hash of the configuration and every file under `images/` and the board directory. `build.sh` computes it once, passes it to the post-build script as `BEET_BUILD` and writes it to `images/beet-build`.

## VM exit codes

| Code | Meaning |
| --- | --- |
| 0 | `BEET_READY` and a clean power off |
| 3 | `BEET_FAILED`, with each failed unit's journal |
| 4 | no marker before the timeout, with the last serial lines |
| 5 | QEMU stopped before a marker, ie a kernel panic |
| 6 | a marker, but no clean power off |

A board boots on the QEMU machine nearest it, `virt` its own and `rpi3` the emulated `raspi3b`, whose Ethernet QEMU does not emulate. Each boot writes its full serial log to `out/vm/`. A root disk boots from a throwaway qcow2 overlay and `/data` from a blank disk, so the built images are never written.
