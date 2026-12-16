#!/bin/bash
# Builds a board's image rootless in the pinned container, run by `just cli <board>/build`, which
# passes every pin from the board's declaration as the environment.
#
#   images/build.sh <board> [make targets]
#
# exit 2: unknown board or a missing pin, 3: an input failed its pin, 4: a fragment symbol did not survive kconfig
set -euo pipefail
repo=$(cd "$(dirname "$0")/.." && pwd)
board=${1:?usage: images/build.sh <board> [make targets]}
shift
. "$repo/images/container.sh"
require_pins BEET_BOARD BEET_DATA_DEVICE BUILDROOT_URL BUILDROOT_VERSION BUILDROOT_SHA256 BEET_KERNEL_VERSION BEET_KERNEL_SHA256
[ "$BEET_BOARD" = "$board" ] || { echo "refused: pins are for $BEET_BOARD, not $board" >&2; exit 2; }
[ -f "$repo/boards/$board/buildroot.config" ] || { echo "refused: unknown board $board" >&2; exit 2; }

out=$repo/out
src=$out/src/buildroot-$BUILDROOT_VERSION
tarball=$src.tar.xz
objdir=$out/buildroot/$board
mkdir -p "$out/src" "$out/dl" "$objdir"

# fetch Buildroot and verify its pinned hash before anything reads it
if [ ! -f "$tarball" ]; then
	curl -fsSL -o "$tarball.part" "$BUILDROOT_URL"
	mv "$tarball.part" "$tarball"
fi
if ! echo "$BUILDROOT_SHA256  $tarball" | sha256sum -c --quiet >/dev/null 2>&1; then
	echo "refused: $tarball does not match BUILDROOT_SHA256" >&2
	exit 3
fi
[ -d "$src" ] || tar -C "$out/src" -xf "$tarball"

# the kernel pin must be the hash this Buildroot checks the download against
if ! grep -Eq "^sha256 +$BEET_KERNEL_SHA256 +linux-$BEET_KERNEL_VERSION\.tar\.xz\$" "$src/linux/linux.hash"; then
	echo "refused: linux-$BEET_KERNEL_VERSION with BEET_KERNEL_SHA256 is not in Buildroot $BUILDROOT_VERSION's linux.hash" >&2
	exit 3
fi

ensure_container
# the board pins reach post-build.sh through make's environment
in_container() {
	podman run --rm --userns=keep-id --user "$(id -u):$(id -g)" -e HOME=/tmp -e "BR2_DL_DIR=$out/dl" \
		-e BEET_BOARD -e BEET_DATA_DEVICE -v "$repo:$repo" -w "$src" "$container_image" "$@"
}

# merge the shared userspace with the board fragment and the pinned kernel
defconfig=$objdir/beet_defconfig
{
	cat "$repo/images/userspace.config" "$repo/boards/$board/buildroot.config"
	printf 'BR2_LINUX_KERNEL_CUSTOM_VERSION=y\nBR2_LINUX_KERNEL_CUSTOM_VERSION_VALUE="%s"\n' "$BEET_KERNEL_VERSION"
} >"$defconfig"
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
