#!/bin/bash
# Builds a board's image rootless in the pinned container, run by `just cli <board>/build`, which
# passes every pin from the board's declaration as the environment.
#
#   images/build.sh <board> [make targets]
#
# exit 2: unknown board or a missing pin, 3: an input failed its pin, 4: a fragment or kernel symbol did not survive kconfig
set -euo pipefail
repo=$(cd "$(dirname "$0")/.." && pwd)
board=${1:?usage: images/build.sh <board> [make targets]}
shift
. "$repo/images/container.sh"
require_pins BEET_BOARD BEET_DATA_DEVICE BUILDROOT_URL BUILDROOT_VERSION BUILDROOT_SHA256 \
	BEET_KERNEL_URL BEET_KERNEL_VERSION BEET_KERNEL_SHA256
[ "$BEET_BOARD" = "$board" ] || { echo "refused: pins are for $BEET_BOARD, not $board" >&2; exit 2; }
[ -f "$repo/boards/$board/buildroot.config" ] || { echo "refused: unknown board $board" >&2; exit 2; }

out=$repo/out
src=$out/src/buildroot-$BUILDROOT_VERSION
objdir=$out/buildroot/$board
mkdir -p "$out/src" "$out/dl" "$objdir"

# fetch <url> <sha256 pin name> <dest> [mirror]: fetches a pinned file unless cached, refusing
# one that does not match its pin before anything reads it
fetch() {
	local url=$1 pin=$2 dest=$3 mirror=${4:-}
	if [ ! -f "$dest" ]; then
		mkdir -p "$(dirname "$dest")"
		curl -fsSL -o "$dest.part" "$url" || { [ -n "$mirror" ] && curl -fsSL -o "$dest.part" "$mirror"; } ||
			{ echo "refused: cannot fetch $url" >&2; exit 3; }
		mv "$dest.part" "$dest"
	fi
	if ! echo "${!pin}  $dest" | sha256sum -c --quiet >/dev/null 2>&1; then
		echo "refused: $dest does not match $pin, remove it to fetch it again" >&2
		exit 3
	fi
}

# every pinned input, verified before Buildroot is read: a source tarball where Buildroot looks for
# its download, falling back to Buildroot's own mirror as Buildroot does
mirror=https://sources.buildroot.net
fetch "$BUILDROOT_URL" BUILDROOT_SHA256 "$out/src/buildroot-$BUILDROOT_VERSION.tar.xz"
[ -d "$src" ] || tar -C "$out/src" -xf "$out/src/buildroot-$BUILDROOT_VERSION.tar.xz"
kernel=$(basename "$BEET_KERNEL_URL")
fetch "$BEET_KERNEL_URL" BEET_KERNEL_SHA256 "$out/dl/linux/$kernel" "$mirror/linux/$kernel"

# a kernel Buildroot itself pins must carry Buildroot's hash, so the two never disagree
if grep -Eq " $kernel\$" "$src/linux/linux.hash" &&
	! grep -Eq "^sha256 +$BEET_KERNEL_SHA256 +$kernel\$" "$src/linux/linux.hash"; then
	echo "refused: $kernel with BEET_KERNEL_SHA256 disagrees with Buildroot $BUILDROOT_VERSION's linux.hash" >&2
	exit 3
fi

# the pins as Buildroot hash files, so Buildroot checks every download against them too
pins=$objdir/pins
rm -rf "$pins"
mkdir -p "$pins/linux"
printf 'sha256  %s  %s\n' "$BEET_KERNEL_SHA256" "$kernel" >"$pins/linux/linux.hash"

ensure_container
# the board pins and marker reach the post-build script through make's environment
# Buildroot names its version by the git repository around it, which would put this one's commit
# in the toolchain, the kernel and os-release, so git looks no higher than Buildroot's own source
in_container() {
	podman run --rm --userns=keep-id --user "$(id -u):$(id -g)" -e HOME=/tmp -e "BR2_DL_DIR=$out/dl" \
		-e "GIT_CEILING_DIRECTORIES=$out/src" \
		-e BEET_BOARD -e BEET_DATA_DEVICE -e BEET_BUILD -v "$repo:$repo" -w "$src" "$container_image" "$@"
}

# merge the shared userspace with the board fragment and the pinned inputs, every path through a
# Buildroot variable so the configuration, and with it the marker, is the same in any checkout
defconfig=$objdir/beet_defconfig
{
	cat "$repo/images/userspace.config" "$repo/boards/$board/buildroot.config"
	printf 'BR2_GLOBAL_PATCH_DIR="%s"\n' '$(BASE_DIR)/pins'
	printf 'BR2_LINUX_KERNEL_CUSTOM_TARBALL=y\nBR2_LINUX_KERNEL_CUSTOM_TARBALL_LOCATION="%s"\n' "$BEET_KERNEL_URL"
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

# the build marker, a content hash of the configuration and every image input
BEET_BUILD=$(
	{
		sha256sum "$objdir/.config" | cut -d' ' -f1
		cd "$repo" && find images "boards/$board" -type f -print0 | sort -z | xargs -0 sha256sum
	} | sha256sum | cut -c1-12
)
export BEET_BUILD

# every download checked against its hash before anything builds
in_container make -s O="$objdir" source
# Buildroot does not rebuild a kernel whose configuration file changed
kernel_config=$repo/boards/$board/linux.config
if [ -f "$kernel_config" ] && ! cmp -s "$kernel_config" "$objdir/linux.config"; then
	in_container make -s O="$objdir" linux-dirclean
	cp "$kernel_config" "$objdir/linux.config"
fi
in_container make O="$objdir" "$@"

# as for Buildroot's own symbols, every one a board's kernel config asks for survived
if [ -f "$kernel_config" ]; then
	while IFS= read -r line; do
		if [[ $line =~ ^CONFIG_ ]] && ! grep -Fxq -- "$line" "$objdir/build/linux-custom/.config"; then
			echo "kernel symbol not in .config: $line" >&2
			missing=1
		fi
	done <"$kernel_config"
	[ "$missing" = 0 ] || exit 4
fi

# record what was resolved, fetched and produced, the marker beside the images it names
echo "$BEET_BUILD" >"$objdir/images/beet-build"
in_container make -s O="$objdir" show-info >"$objdir/show-info.json"
{
	for role in BUILDROOT BEET_KERNEL; do
		url=${role}_URL sha=${role}_SHA256 license=${role}_LICENSE
		[ -z "${!url:-}" ] || printf '%s %s %s\n' "${!sha}" "${!url}" "${!license:-}"
	done
} >"$objdir/inputs.txt"
(cd "$objdir/images" && sha256sum -- * >"$objdir/images.sha256")
echo "built $board $BEET_BUILD, images in $objdir/images"
