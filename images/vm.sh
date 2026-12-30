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
require_pins BEET_BOOT BEET_COMMAND_LINE
images=$repo/out/buildroot/$board/$image/images
[ -f "$images/beet-build" ] || { echo "refused: $board/$image has no finished build, run \`just cli $board/build --image=$image\`" >&2; exit 2; }
ensure_container
mkdir -p "$repo/out/vm"
board_args=()
[ -z "${BEET_DEVICE_TREE:-}" ] || board_args+=(--device-tree "$BEET_DEVICE_TREE")
for device in ${BEET_GUEST_DEVICES:-}; do board_args+=(--device "$device"); done
exec "${container_run_as_user[@]}" --network none \
	-v "$repo:$repo:ro" -v "$repo/out/vm:$repo/out/vm" "$container_image" \
	python3 -I "$repo/images/vm.py" --boot "$BEET_BOOT" --command-line "$BEET_COMMAND_LINE" --images "$images" --log-dir "$repo/out/vm" "${board_args[@]}" "$@"
