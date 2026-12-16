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
# its download, falling back to Buildroot's own mirror as Buildroot does, and each firmware blob
mirror=https://sources.buildroot.net
fetch "$BUILDROOT_URL" BUILDROOT_SHA256 "$out/src/buildroot-$BUILDROOT_VERSION.tar.xz"
[ -d "$src" ] || tar -C "$out/src" -xf "$out/src/buildroot-$BUILDROOT_VERSION.tar.xz"
kernel=$(basename "$BEET_KERNEL_URL")
fetch "$BEET_KERNEL_URL" BEET_KERNEL_SHA256 "$out/dl/linux/$kernel" "$mirror/linux/$kernel"
if [ -n "${BEET_BOOTLOADER_URL:-}" ]; then
	uboot=$(basename "$BEET_BOOTLOADER_URL")
	fetch "$BEET_BOOTLOADER_URL" BEET_BOOTLOADER_SHA256 "$out/dl/uboot/$uboot" "$mirror/uboot/$uboot"
fi
for role in DDR_INIT BL31; do
	url=BEET_${role}_URL
	[ -z "${!url:-}" ] || fetch "${!url}" "BEET_${role}_SHA256" "$out/dl/firmware/$(basename "${!url}")"
done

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
if [ -n "${BEET_BOOTLOADER_URL:-}" ]; then
	mkdir -p "$pins/uboot"
	printf 'sha256  %s  %s\n' "$BEET_BOOTLOADER_SHA256" "$uboot" >"$pins/uboot/uboot.hash"
fi

ensure_container
# the board pins and marker reach the post-build and post-image scripts through make's environment
in_container() {
	podman run --rm --userns=keep-id --user "$(id -u):$(id -g)" -e HOME=/tmp -e "BR2_DL_DIR=$out/dl" \
		-e BEET_BOARD -e BEET_DATA_DEVICE -e BEET_BUILD -v "$repo:$repo" -w "$src" "$container_image" "$@"
}

# merge the shared userspace with the board fragment and the pinned inputs, every path through a
# Buildroot variable so the configuration, and with it the marker, is the same in any checkout
defconfig=$objdir/beet_defconfig
{
	cat "$repo/images/userspace.config" "$repo/boards/$board/buildroot.config"
	patches='$(BASE_DIR)/pins'
	[ ! -d "$repo/boards/$board/patches" ] || patches+=" \$(BR2_EXTERNAL_BEET_LINUX_PATH)/../boards/$board/patches"
	printf 'BR2_GLOBAL_PATCH_DIR="%s"\n' "$patches"
	printf 'BR2_LINUX_KERNEL_CUSTOM_TARBALL=y\nBR2_LINUX_KERNEL_CUSTOM_TARBALL_LOCATION="%s"\n' "$BEET_KERNEL_URL"
	if [ -n "${BEET_BOOTLOADER_URL:-}" ]; then
		printf 'BR2_TARGET_UBOOT_CUSTOM_TARBALL=y\nBR2_TARGET_UBOOT_CUSTOM_TARBALL_LOCATION="%s"\n' "$BEET_BOOTLOADER_URL"
		# the Rockchip firmware U-Boot's binman packs: DDR init as the TPL, and BL31
		opts=
		[ -z "${BEET_DDR_INIT_URL:-}" ] || opts+="ROCKCHIP_TPL=\$(DL_DIR)/firmware/$(basename "$BEET_DDR_INIT_URL") "
		[ -z "${BEET_BL31_URL:-}" ] || opts+="BL31=\$(DL_DIR)/firmware/$(basename "$BEET_BL31_URL")"
		[ -z "$opts" ] || printf 'BR2_TARGET_UBOOT_CUSTOM_MAKEOPTS="%s"\n' "${opts% }"
	fi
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
# a bootloader's gadget carries the marker, so it is rebuilt when the marker changes
marker_config=$objdir/uboot-marker.config
marker_line="CONFIG_USB_GADGET_PRODUCT=\"beet-uboot $BEET_BUILD\""
if [ "$(cat "$marker_config" 2>/dev/null)" != "$marker_line" ]; then
	echo "$marker_line" >"$marker_config"
	[ -z "${BEET_BOOTLOADER_URL:-}" ] || in_container make -s O="$objdir" uboot-dirclean
fi

# every download checked against its hash before anything builds
in_container make -s O="$objdir" source
in_container make O="$objdir" "$@"

# record what was resolved, fetched and produced
in_container make -s O="$objdir" show-info >"$objdir/show-info.json"
{
	for role in BUILDROOT BEET_KERNEL BEET_BOOTLOADER BEET_DDR_INIT BEET_BL31; do
		url=${role}_URL sha=${role}_SHA256 license=${role}_LICENSE
		[ -z "${!url:-}" ] || printf '%s %s %s\n' "${!sha}" "${!url}" "${!license:-}"
	done
} >"$objdir/inputs.txt"
(cd "$objdir/images" && sha256sum -- * >"$objdir/images.sha256")
echo "built $board $BEET_BUILD, images in $objdir/images"
