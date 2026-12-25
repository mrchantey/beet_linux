#!/bin/bash
# Boots a built board image in QEMU inside the pinned container, see images/vm.py. Run by
# `just cli <board>/vm`, which passes the container pins from the board's declaration.
#
#   images/vm.sh <board> [vm.py options]
set -euo pipefail
repo=$(cd "$(dirname "$0")/.." && pwd)
board=${1:?usage: images/vm.sh <board> [vm.py options]}
shift
. "$repo/images/container.sh"
require_pins BEET_BOOT
ensure_container
mkdir -p "$repo/out/vm"
exec podman run --rm --userns=keep-id --user "$(id -u):$(id -g)" -e HOME=/tmp --network none \
	-v "$repo:$repo:ro" -v "$repo/out/vm:$repo/out/vm" "$container_image" \
	python3 -I "$repo/images/vm.py" --boot "$BEET_BOOT" --images "$repo/out/buildroot/$board/images" --log-dir "$repo/out/vm" "$@"
