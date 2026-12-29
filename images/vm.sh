#!/bin/bash
# Boots one of a board's built images in QEMU inside the pinned container, see images/vm.py. Run by
# `just cli <board>/vm`, which passes the container pins and the devices its fragments ask for.
#
#   images/vm.sh <board> <image> [vm.py options]
set -euo pipefail
repo=$(cd "$(dirname "$0")/.." && pwd)
usage="usage: images/vm.sh <board> <image> [vm.py options]"
board=${1:?$usage} image=${2:?$usage}
shift 2
. "$repo/images/container.sh"
pin_image_container
require_pins BEET_BOOT
ensure_container
mkdir -p "$repo/out/vm"
devices=()
for device in ${BEET_GUEST_DEVICES:-}; do devices+=(--device "$device"); done
exec podman run --rm --userns=keep-id --user "$(id -u):$(id -g)" -e HOME=/tmp --network none \
	-v "$repo:$repo:ro" -v "$repo/out/vm:$repo/out/vm" "$container_image" \
	python3 -I "$repo/images/vm.py" --boot "$BEET_BOOT" --images "$repo/out/buildroot/$board/$image/images" --log-dir "$repo/out/vm" "${devices[@]}" "$@"
