#!/bin/bash
# Builds one of a board's images rootless in the pinned container, run by `just cli <board>/build`,
# which passes every pin and the image's fragments from their declaration as the environment.
#
#   images/build.sh <board> <image> sysroot  the libraries its runtime links, its Buildroot packages built
#   images/build.sh <board> <image> image    the image, its runtime and package laid out by the route
#
# An image is its layers in order, each a folder with the same optional parts, `buildroot.config`,
# `linux.config`, `users.table`, `patches/<package>/`, `overlay/` and `additions.txt`, a later one's
# over an earlier's: the shared userspace, the board, then each fragment.
#
# `CARGO_BUILD_JOBS`, which caps the runtime's build, caps Buildroot's jobs too, changing nothing built.
#
# exit 2: an unknown layer or a missing pin, 3: an input failed its pin, 4: a layer's symbol did not
# survive kconfig, 5: the image was not audited
set -euo pipefail
repo=$(cd "$(dirname "$0")/.." && pwd)
usage="usage: images/build.sh <board> <image> sysroot|image"
board=${1:?$usage} image=${2:?$usage} stage=${3:?$usage}
. "$repo/images/container.sh"
pin_image_container
require_pins BEET_BOARD BEET_IMAGE BEET_LAYERS BEET_DATA_SOURCE BUILDROOT_URL BUILDROOT_VERSION BUILDROOT_SHA256 \
	BEET_KERNEL_URL BEET_KERNEL_VERSION BEET_KERNEL_SHA256
[ "$BEET_BOARD/$BEET_IMAGE" = "$board/$image" ] ||
	{ echo "refused: pins are for $BEET_BOARD/$BEET_IMAGE, not $board/$image" >&2; exit 2; }
read -ra layers <<<"$BEET_LAYERS"
for layer in "${layers[@]}"; do
	[ -d "$repo/$layer" ] || { echo "refused: no layer $layer" >&2; exit 2; }
done

out=$repo/out
src=$out/src/buildroot-$BUILDROOT_VERSION
objdir=$out/buildroot/$board/$image
# the image's runtime and package, laid out by the route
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
if [ ! -d "$src" ]; then
	rm -rf "$src.part"
	mkdir "$src.part"
	tar -C "$src.part" --strip-components=1 -xf "$out/src/buildroot-$BUILDROOT_VERSION.tar.xz"
	mv "$src.part" "$src"
fi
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
# Buildroot names itself and `images/` by the git repository around them, which would put this one's
# commit in the toolchain, the kernel, os-release and the configuration, and so start every build
# over and mark it anew at each commit. Git looks for no repository as high as this one
in_container() {
	"${container_run_as_user[@]}" -e "BR2_DL_DIR=$out/dl" \
		-e "BR2_CCACHE_DIR=$out/ccache" -e CCACHE_RECACHE -e "GIT_CEILING_DIRECTORIES=$repo" \
		-e BEET_BOARD -e BEET_LAYERS -e BEET_IMAGE_PACKAGE -e BEET_DATA_SOURCE -e BEET_DEVICE_TREE -e BEET_BUILD \
		-v "$repo:$repo" -w "$src" "$container_image" "$@"
}

# the jobs a build runs at once, where unset one more than the machine's processors
jobs=(${CARGO_BUILD_JOBS:+"BR2_JLEVEL=$CARGO_BUILD_JOBS"})

# print each symbol the config $1 asks for, at the last value it gives, that kconfig resolved
# otherwise in $2, since it drops a symbol whose dependencies fail
dropped() {
	awk '
		{ symbol = "" }
		/^# [A-Za-z0-9_]+ is not set$/ { symbol = $2; value = "not set" }
		/^[A-Za-z0-9_]+=/ { equals = index($0, "="); symbol = substr($0, 1, equals - 1); value = substr($0, equals + 1) }
		symbol == "" { next }
		FILENAME == ARGV[1] { asked[symbol] = value; next }
		{ resolved[symbol] = value }
		END {
			for (symbol in asked) {
				held = symbol in resolved ? resolved[symbol] : "not set"
				if (held != asked[symbol]) print "did not survive kconfig: " symbol " asked for as " asked[symbol] ", resolved as " held
			}
		}' "$1" "$2" | sort
}
# exit 4 naming every symbol the config $1 lost in $2
require_survived() {
	local lost
	lost=$(dropped "$1" "$2")
	[ -z "$lost" ] || { echo "$lost" >&2; exit 4; }
}

# every layer's parts in order, then the pinned inputs, every path through a
# Buildroot variable so the configuration, and with it the build marker, is the same in any checkout
defconfig=$objdir/beet_defconfig
external='$(BR2_EXTERNAL_BEET_LINUX_PATH)/..'
kernel_config=$objdir/linux.config.next
: >"$kernel_config"
overlays=() accounts=() patches=('$(BASE_DIR)/pins')
for layer in "${layers[@]}"; do
	[ ! -d "$repo/$layer/overlay" ] || overlays+=("$external/$layer/overlay")
	[ ! -f "$repo/$layer/users.table" ] || accounts+=("$external/$layer/users.table")
	[ ! -d "$repo/$layer/patches" ] || patches+=("$external/$layer/patches")
	[ ! -f "$repo/$layer/linux.config" ] || cat "$repo/$layer/linux.config" >>"$kernel_config"
done
{
	for layer in "${layers[@]}"; do
		[ ! -f "$repo/$layer/buildroot.config" ] || cat "$repo/$layer/buildroot.config"
	done
	printf 'BR2_GLOBAL_PATCH_DIR="%s"\n' "${patches[*]}"
	printf 'BR2_ROOTFS_USERS_TABLES="%s"\n' "${accounts[*]}"
	printf 'BR2_LINUX_KERNEL_CUSTOM_TARBALL=y\nBR2_LINUX_KERNEL_CUSTOM_TARBALL_LOCATION="%s"\n' "$BEET_KERNEL_URL"
	printf 'BR2_LINUX_KERNEL_USE_CUSTOM_CONFIG=y\nBR2_LINUX_KERNEL_CUSTOM_CONFIG_FILE="%s"\n' '$(BASE_DIR)/linux.config'
	[ -z "${BEET_IMAGE_PACKAGE:-}" ] || overlays+=('$(BASE_DIR)/package')
	printf 'BR2_ROOTFS_OVERLAY="%s"\n' "${overlays[*]}"
} >"$defconfig"
in_container make -s O="$objdir" BR2_EXTERNAL="$repo/images" BR2_DEFCONFIG="$defconfig" defconfig
require_survived "$defconfig" "$objdir/.config"

# build the image from the compiler cache alone, the configuration built forgotten until the rest is
# gone, so that a run interrupted here starts over again
start_over() {
	rm -f "$objdir/built.config"
	rm -rf "$objdir/build" "$objdir/host" "$objdir/staging" "$objdir/target" "$objdir/images"
	cp "$objdir/.config" "$objdir/built.config"
}
# Buildroot rebuilds no package whose options changed and removes none a config dropped
cmp -s "$objdir/.config" "$objdir/built.config" || start_over
# a package an interrupted build left half made starts over too, since make trusts a file cut short.
# Each is moved aside first, whole, so that one half removed is never built in
rm -rf "$objdir/interrupted"
mkdir "$objdir/interrupted"
for package_dir in "$objdir"/build/*/; do
	! compgen -G "$package_dir.stamp_*" >/dev/null || [ -f "$package_dir.stamp_installed" ] || mv "$package_dir" "$objdir/interrupted"
done
rm -r "$objdir/interrupted"

# every download checked against its hash before anything builds
in_container make -s O="$objdir" source
# nor does Buildroot rebuild a kernel whose configuration file changed
if cmp -s "$kernel_config" "$objdir/linux.config"; then
	rm "$kernel_config"
else
	[ ! -d "$objdir/build" ] || in_container make -s O="$objdir" linux-dirclean
	mv "$kernel_config" "$objdir/linux.config"
fi

# each file's hash and path, a link by what it names, which may be a folder
hash_files() {
	find "$@" -type f -print0 | sort -z | xargs -0 sha256sum
	find "$@" -type l -printf '%p %l\n' | sort
}

# nor a package whose patches changed, built for the board or for the host, or the hooks `package/`
# gives one
{
	for layer in "${layers[@]}"; do
		[ ! -d "$repo/$layer/patches" ] || (cd "$repo" && hash_files "$layer/patches")
	done
	(cd "$repo" && hash_files images/package)
} | LC_ALL=C sort >"$objdir/patches.next"
if [ -d "$objdir/build" ]; then
	touch "$objdir/patches.txt"
	for patched in $(LC_ALL=C comm -3 "$objdir/patches.txt" "$objdir/patches.next" | sed -nE 's#.*/(patches|package)/([^/]+)/.*#\2#p' | sort -u); do
		in_container make -s O="$objdir" "$patched-dirclean"
		! compgen -G "$objdir/build/host-$patched-[0-9]*" >/dev/null || in_container make -s O="$objdir" "host-$patched-dirclean"
	done
fi
mv "$objdir/patches.next" "$objdir/patches.txt"

if [ "$stage" = sysroot ]; then
	# one target per package, then `staging`, the link to the sysroot
	# shellcheck disable=SC2046
	in_container make O="$objdir" "${jobs[@]}" $(in_container make -s O="$objdir" show-targets | tr ' ' '\n' | grep -v '^rootfs-') staging-finalize
	echo "built the sysroot of $board/$image"
	exit
fi
[ "$stage" = image ] || { echo "$usage" >&2; exit 2; }
[ -z "${BEET_IMAGE_PACKAGE:-}" ] || [ -x "$package/usr/bin/beet" ] ||
	{ echo "refused: the runtime of $BEET_IMAGE_PACKAGE is not laid out in $package" >&2; exit 2; }

# the build marker, a content hash of the configuration and every file the image is made from: each
# layer's parts, the scripts that assemble them, the image's runtime and package, and the firmware a
# netboot board is served beside it
inputs=(images/{package,Config.in,external.desc,external.mk,build.sh,post-build.sh,audit.sh,refuse.sh})
for layer in "${layers[@]}"; do
	if [ "$layer" = images ]; then
		for part in buildroot.config linux.config users.table patches overlay additions.txt; do
			[ ! -e "$repo/$layer/$part" ] || inputs+=("$layer/$part")
		done
	else
		mapfile -t -O "${#inputs[@]}" inputs < <(cd "$repo" && find "$layer" -mindepth 1 -maxdepth 1 ! -name '*.md' ! -name '*.bsx')
	fi
done
BEET_BUILD=$(
	{
		printf '%s\n' "$container_image" "$BUILDROOT_SHA256" "$BEET_KERNEL_SHA256" "$BEET_DATA_SOURCE" "${layers[@]}" \
			"${BEET_GPU_FIRMWARE_SHA256:-}" "${BEET_GPU_FIXUP_SHA256:-}"
		sha256sum <"$objdir/.config"
		cd "$repo" && hash_files "${inputs[@]}"
		[ -z "${BEET_IMAGE_PACKAGE:-}" ] || { cd "$package" && hash_files .; }
	} | sha256sum | cut -c1-12
)
export BEET_BUILD

# nor does Buildroot remove what an earlier overlay left. One of its files goes by itself, unless it
# lay over a package's own: installing that package again loses Buildroot's list of what it holds,
# which the audit reads
overlay_files() {
	for layer in "${layers[@]}"; do
		[ ! -d "$repo/$layer/overlay" ] || (cd "$repo/$layer/overlay" && find . ! -type d)
	done
	[ -z "${BEET_IMAGE_PACKAGE:-}" ] || (cd "$package" && find . ! -type d)
}
overlay_files | LC_ALL=C sort -u >"$objdir/overlay.next"
if [ -f "$objdir/overlay.txt" ] && [ -d "$objdir/target" ]; then
	LC_ALL=C comm -23 "$objdir/overlay.txt" "$objdir/overlay.next" >"$objdir/overlay.lost"
	if cut -d, -f2- "$objdir"/build/*/.files-list.txt | grep -Fx -f "$objdir/overlay.lost" >/dev/null; then
		start_over
	else
		# each folder it left empty too, which a link may take the place of
		(cd "$objdir/target" && xargs -rd '\n' rm -f -- <"$objdir/overlay.lost" &&
			sed 's#/[^/]*$##' "$objdir/overlay.lost" | sort -ru | xargs -rd '\n' rmdir -p --ignore-fail-on-non-empty -- 2>/dev/null || true)
	fi
	rm "$objdir/overlay.lost"
fi
mv "$objdir/overlay.next" "$objdir/overlay.txt"

# each written by a build that finishes, so an interrupted one leaves no image that names itself
rm -f "$objdir/inventory.txt" "$objdir/images/beet-build" "$objdir/images.sha256"
in_container make O="$objdir" "${jobs[@]}"
require_survived "$objdir/linux.config" "$objdir/build/linux-custom/.config"
[ -s "$objdir/inventory.txt" ] || { echo "refused: $board/$image was built and never audited" >&2; exit 5; }

# record what was resolved, fetched and produced, the marker beside the images it names
echo "$BEET_BUILD" >"$objdir/images/beet-build"
in_container make -s O="$objdir" show-info >"$objdir/show-info.json"
{
	for role in BUILDROOT BEET_KERNEL BEET_GPU_FIRMWARE BEET_GPU_FIXUP; do
		url=${role}_URL sha=${role}_SHA256 license=${role}_LICENSE
		[ -z "${!url:-}" ] || printf '%s %s %s\n' "${!sha}" "${!url}" "${!license:-}"
	done
} >"$objdir/inputs.txt"
(cd "$objdir/images" && sha256sum -- * >"$objdir/images.sha256")
echo "built $board/$image $BEET_BUILD, images in $objdir/images"
