#!/bin/bash
# Builds one of a board's images rootless in the pinned container, run by `just cli <board>/build`,
# which passes every pin and the image's fragments from their declaration as the environment.
#
#   images/build.sh <board> <image> packages  its packages and the sysroot its runtime links against
#   images/build.sh <board> <image> image     the image, its runtime and package staged by the route
#
# An image is its layers in order, each a folder with the same optional parts, `buildroot.config`,
# `linux.config`, `overlay/` and `additions.txt`: the shared userspace, the board, then each fragment.
#
# exit 2: unknown board or a missing pin, 3: an input failed its pin, 4: a fragment or kernel symbol did not survive kconfig
set -euo pipefail
repo=$(cd "$(dirname "$0")/.." && pwd)
usage="usage: images/build.sh <board> <image> packages|image"
board=${1:?$usage} image=${2:?$usage} stage=${3:?$usage}
. "$repo/images/container.sh"
require_pins BEET_BOARD BEET_IMAGE BEET_DATA_DEVICE BUILDROOT_URL BUILDROOT_VERSION BUILDROOT_SHA256 \
	BEET_KERNEL_URL BEET_KERNEL_VERSION BEET_KERNEL_SHA256
[ "$BEET_BOARD/$BEET_IMAGE" = "$board/$image" ] ||
	{ echo "refused: pins are for $BEET_BOARD/$BEET_IMAGE, not $board/$image" >&2; exit 2; }
[ -f "$repo/boards/$board/buildroot.config" ] || { echo "refused: unknown board $board" >&2; exit 2; }
layers=(images "boards/$board")
for fragment in ${BEET_FRAGMENTS:-}; do
	[ -d "$repo/images/fragments/$fragment" ] || { echo "refused: unknown fragment $fragment" >&2; exit 2; }
	layers+=("images/fragments/$fragment")
done

out=$repo/out
src=$out/src/buildroot-$BUILDROOT_VERSION
objdir=$out/buildroot/$board/$image
# the image's runtime and package, staged by the route
package=$objdir/package
mkdir -p "$out/src" "$out/dl" "$out/ccache" "$objdir"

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
# the declaration and marker reach the post-build and audit scripts through make's environment
# Buildroot names its version by the git repository around it, which would put this one's commit
# in the toolchain, the kernel and os-release, so git looks no higher than Buildroot's own source
in_container() {
	podman run --rm --userns=keep-id --user "$(id -u):$(id -g)" -e HOME=/tmp -e "BR2_DL_DIR=$out/dl" \
		-e "BR2_CCACHE_DIR=$out/ccache" -e CCACHE_RECACHE -e "GIT_CEILING_DIRECTORIES=$out/src" \
		-e BEET_BOARD -e BEET_FRAGMENTS -e BEET_DATA_DEVICE -e BEET_BUILD \
		-v "$repo:$repo" -w "$src" "$container_image" "$@"
}

# every layer's Buildroot config and overlay in order, then the pinned inputs, every path through a
# Buildroot variable so the configuration, and with it the marker, is the same in any checkout
defconfig=$objdir/beet_defconfig
external='$(BR2_EXTERNAL_BEET_LINUX_PATH)/..'
kernel_config=$objdir/linux.config.next
: >"$kernel_config"
overlays=() kernel_fragments=()
for layer in "${layers[@]}"; do
	[ ! -d "$repo/$layer/overlay" ] || overlays+=("$external/$layer/overlay")
	if [ -f "$repo/$layer/linux.config" ]; then
		cat "$repo/$layer/linux.config" >>"$kernel_config"
		# the board's own is the base the fragments' merge over
		[ "$layer" = "boards/$board" ] || kernel_fragments+=("$external/$layer/linux.config")
	fi
done
{
	for layer in "${layers[@]}"; do
		[ ! -f "$repo/$layer/buildroot.config" ] || cat "$repo/$layer/buildroot.config"
	done
	printf 'BR2_GLOBAL_PATCH_DIR="%s"\n' '$(BASE_DIR)/pins'
	printf 'BR2_LINUX_KERNEL_CUSTOM_TARBALL=y\nBR2_LINUX_KERNEL_CUSTOM_TARBALL_LOCATION="%s"\n' "$BEET_KERNEL_URL"
	[ "${#kernel_fragments[@]}" = 0 ] ||
		printf 'BR2_LINUX_KERNEL_CONFIG_FRAGMENT_FILES="%s"\n' "${kernel_fragments[*]}"
	[ -z "${BEET_IMAGE_PACKAGE:-}" ] || overlays+=('$(BASE_DIR)/package')
	printf 'BR2_ROOTFS_OVERLAY="%s"\n' "${overlays[*]}"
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

# Buildroot rebuilds no package whose options changed and removes none a config dropped, so another
# config starts over, from the compiler cache
if [ -d "$objdir/build" ] && ! cmp -s "$objdir/.config" "$objdir/built.config"; then
	rm -rf "$objdir/build" "$objdir/host" "$objdir/staging" "$objdir/target" "$objdir/images"
fi
cp "$objdir/.config" "$objdir/built.config"

# every download checked against its hash before anything builds
in_container make -s O="$objdir" source
# nor a kernel whose configuration file changed
if ! cmp -s "$kernel_config" "$objdir/linux.config" && [ -d "$objdir/build" ]; then
	in_container make -s O="$objdir" linux-dirclean
fi
mv "$kernel_config" "$objdir/linux.config"

if [ "$stage" = packages ]; then
	# one target per package, then `staging`, the link to the sysroot
	# shellcheck disable=SC2046
	in_container make O="$objdir" $(in_container make -s O="$objdir" show-targets | tr ' ' '\n' | grep -v '^rootfs-') staging-finalize
	echo "built the packages of $board/$image"
	exit
fi
[ "$stage" = image ] || { echo "$usage" >&2; exit 2; }
[ -z "${BEET_IMAGE_PACKAGE:-}" ] || [ -x "$package/usr/bin/beet" ] ||
	{ echo "refused: the runtime of $BEET_IMAGE_PACKAGE is not staged in $package" >&2; exit 2; }

# the build marker, a content hash of the configuration and every file the image is made from: each
# layer's parts, the scripts that assemble them, and the image's runtime and package
inputs=(images/{users.table,Config.in,external.desc,external.mk,build.sh,post-build.sh,audit.sh})
for layer in "${layers[@]}"; do
	if [ "$layer" = images ]; then
		inputs+=(images/{buildroot.config,additions.txt,overlay})
	else
		mapfile -t -O "${#inputs[@]}" inputs < <(cd "$repo" && find "$layer" -mindepth 1 -maxdepth 1 ! -name '*.md' ! -name '*.bsx')
	fi
done
hash_files() { find "$@" \( -type f -o -type l \) -print0 | sort -z | xargs -0 sha256sum; }
BEET_BUILD=$(
	{
		printf '%s\n' "$container_image" "$BUILDROOT_SHA256" "$BEET_KERNEL_SHA256" "$BEET_DATA_DEVICE" "${layers[@]}"
		sha256sum <"$objdir/.config"
		cd "$repo" && hash_files "${inputs[@]}"
		[ -z "${BEET_IMAGE_PACKAGE:-}" ] || { cd "$package" && hash_files .; }
	} | sha256sum | cut -c1-12
)
export BEET_BUILD

# nor does Buildroot remove what an earlier overlay left, so one that lost a file installs its
# packages again into an empty target
overlay_files() {
	for layer in "${layers[@]}"; do
		[ ! -d "$repo/$layer/overlay" ] || (cd "$repo/$layer/overlay" && find . ! -type d)
	done
	[ -z "${BEET_IMAGE_PACKAGE:-}" ] || (cd "$package" && find . ! -type d)
}
overlay_files | LC_ALL=C sort -u >"$objdir/overlay.next"
if [ -f "$objdir/overlay.txt" ] && LC_ALL=C comm -23 "$objdir/overlay.txt" "$objdir/overlay.next" | grep -q .; then
	rm -rf "$objdir/target"
	find "$objdir/build" -maxdepth 2 -name .stamp_target_installed -delete
	rm -f "$objdir"/build/host-gcc-final-*/.stamp_host_installed
fi
mv "$objdir/overlay.next" "$objdir/overlay.txt"

in_container make O="$objdir"

# as for Buildroot's own symbols, every one a layer's kernel config asks for survived
while IFS= read -r line; do
	if [[ $line =~ ^CONFIG_ ]] && ! grep -Fxq -- "$line" "$objdir/build/linux-custom/.config"; then
		echo "kernel symbol not in .config: $line" >&2
		missing=1
	elif [[ $line =~ ^#\ (CONFIG_[A-Z0-9_]+)\ is\ not\ set$ ]] &&
		grep -q "^${BASH_REMATCH[1]}=" "$objdir/build/linux-custom/.config"; then
		echo "a kernel config disables ${BASH_REMATCH[1]} but .config sets it" >&2
		missing=1
	fi
done <"$objdir/linux.config"
[ "$missing" = 0 ] || exit 4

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
echo "built $board/$image $BEET_BUILD, images in $objdir/images"
