# Images

A Buildroot external tree that builds every board's image from the same shared userspace. The board directories under `boards/` add only what differs: CPU, kernel, device tree, storage and board overlay.

```mermaid
flowchart TD
    Pins[inputs.env: Buildroot, container base, apt snapshot] --> Build[build.sh board]
    Shared[userspace.config, overlay, users.table] --> Build
    Board[boards/board: buildroot.config, board.env, overlay] --> Build
    Build --> Images[out/buildroot/board/images]
    Images --> VM[vm.sh: QEMU boot with readiness markers]
```

## Commands

```sh
images/build.sh virt   # build out/buildroot/virt, rootless in the pinned container
images/vm.sh virt      # boot it in QEMU with no network, exit 0 on BEET_READY and power off
images/test.sh virt    # acceptance tests against the built image
```

The first build compiles the glibc toolchain and takes the better part of an hour on 12 cores. Later builds reuse `out/`. Every download is checked against Buildroot's hashes and cached in `out/dl`, which is gitignored with everything else under `out/`.

## The shared userspace

- **Init.** systemd 256 on glibc, with a read-only ext4 root and `/var` a tmpfs populated from a factory. Networking daemons are off.
- **Data.** The board's data partition, named in `board.env`, is mounted at `/data` and formatted by `systemd-makefs` when blank.
- **Accounts.** `beet` is the non-root service account. Root has no login, and the getty generator is masked so no console offers one. Recovery is `systemd.debug_shell` on the kernel command line, which only whoever boots the image controls.
- **Secrets.** `beet-secrets.service` generates the installation identity in `/data/secrets` on first boot. Nothing shared is baked into the image.
- **Diagnostics.** `beet-diag` prints the build, root and data mounts, secret presence, network interfaces, memory and failed units, never a secret or unique identifier. `beet-ready.service` waits for startup to finish, then prints the diagnostics, a journal excerpt and `BEET_READY <build>` or `BEET_FAILED <build> ..` on the console. It powers off when `beet.smoke` is on the kernel command line.
- **Build marker.** `/etc/beet-build` holds the board and a content hash of the configuration and every file under `images/` and the board directory.

## VM exit codes

| Code | Meaning |
| --- | --- |
| 0 | `BEET_READY` and a clean power off |
| 3 | `BEET_FAILED`, with each failed unit's journal |
| 4 | no marker before the timeout, with the last serial lines |
| 5 | QEMU stopped before a marker, ie a kernel panic |
| 6 | a marker, but no clean power off |

Each boot writes its full serial log to `out/vm/`. The root boots from a throwaway qcow2 overlay and `/data` from a blank disk, so the built images are never written.
