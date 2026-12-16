#!/bin/bash
# Builds a board's image rootless in the pinned container. Phase 2's manifest route wraps this.
#
#   images/build.sh <board> [make targets]
#
# BEET_INPUTS names an alternative pins file, which the tests use to feed a bad hash.
# exit 2: unknown board, 3: an input failed its hash, 4: a fragment symbol did not survive kconfig
set -euo pipefail
repo=$(cd "$(dirname "$0")/.." && pwd)
board=${1:?usage: images/build.sh <board> [make targets]}
shift
inputs=${BEET_INPUTS:-$repo/images/inputs.env}
. "$inputs"
[ -f "$repo/boards/$board/buildroot.config" ] || { echo "refused: unknown board $board" >&2; exit 2; }

out=$repo/out
src=$out/src/buildroot-$BUILDROOT_VERSION
tarball=$src.tar.xz
objdir=$out/buildroot/$board
mkdir -p "$out/src" "$out/dl" "$objdir"

# fetch Buildroot and verify its pinned hash before anything reads it
if [ ! -f "$tarball" ]; then
	curl -fsSL -o "$tarball.part" "https://buildroot.org/downloads/buildroot-$BUILDROOT_VERSION.tar.xz"
	mv "$tarball.part" "$tarball"
fi
if ! echo "$BUILDROOT_SHA256  $tarball" | sha256sum -c --quiet >/dev/null 2>&1; then
	echo "refused: $tarball does not match BUILDROOT_SHA256" >&2
	exit 3
fi
[ -d "$src" ] || tar -C "$out/src" -xf "$tarball"

# the container, tagged by the hash of its definition and pins
image=localhost/beet-linux-build:$(cat "$repo/images/container/Containerfile" "$inputs" | sha256sum | cut -c1-12)
if ! podman image exists "$image"; then
	podman build -q --build-arg "CONTAINER_BASE=$CONTAINER_BASE" --build-arg "DEBIAN_SNAPSHOT=$DEBIAN_SNAPSHOT" \
		-t "$image" -f "$repo/images/container/Containerfile" "$repo/images/container" >/dev/null
fi
in_container() {
	podman run --rm --userns=keep-id --user "$(id -u):$(id -g)" -e HOME=/tmp -e "BR2_DL_DIR=$out/dl" \
		-v "$repo:$repo" -w "$src" "$image" "$@"
}

# merge the shared userspace with the board fragment
defconfig=$objdir/beet_defconfig
cat "$repo/images/userspace.config" "$repo/boards/$board/buildroot.config" >"$defconfig"
in_container make -s O="$objdir" BR2_EXTERNAL="$repo/images" BR2_DEFCONFIG="$defconfig" defconfig

# kconfig drops symbols whose dependencies fail, so check every one survived
missing=0
while IFS= read -r line; do
	if [[ $line =~ ^BR2_ ]] && ! grep -Fxq -- "$line" "$objdir/.config"; then
		echo "fragment symbol not in .config: $line" >&2
		missing=1
	elif [[ $line =~ ^#\ (BR2_[A-Z0-9_]+)\ is\ not\ set$ ]] && grep -q "^${BASH_REMATCH[1]}=" "$objdir/.config"; then
		echo "fragment disables ${BASH_REMATCH[1]} but .config sets it" >&2
		missing=1
	fi
done <"$defconfig"
[ "$missing" = 0 ] || exit 4

in_container make O="$objdir" "$@"

# record what was resolved and what was produced
in_container make -s O="$objdir" show-info >"$objdir/show-info.json"
(cd "$objdir/images" && sha256sum -- * >"$objdir/images.sha256")
echo "built $board, images in $objdir/images"
