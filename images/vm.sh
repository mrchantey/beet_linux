#!/bin/bash
# Boots a built board image in QEMU inside the pinned container, see images/vm.py.
#
#   images/vm.sh <board> [vm.py options]
set -euo pipefail
repo=$(cd "$(dirname "$0")/.." && pwd)
board=${1:?usage: images/vm.sh <board> [vm.py options]}
shift
. "$repo/images/inputs.env"
mkdir -p "$repo/out/vm"
image=localhost/beet-linux-build:$(cat "$repo/images/container/Containerfile" "$repo/images/inputs.env" | sha256sum | cut -c1-12)
exec podman run --rm --userns=keep-id --user "$(id -u):$(id -g)" -e HOME=/tmp --network none \
	-v "$repo:$repo:ro" -v "$repo/out/vm:$repo/out/vm" "$image" \
	python3 -I "$repo/images/vm.py" --images "$repo/out/buildroot/$board/images" --log-dir "$repo/out/vm" "$@"
