#!/bin/bash
# Buildroot post-build: applies the board directory passed in BR2_ROOTFS_POST_SCRIPT_ARGS
# to the shared userspace. Arguments: the target directory, then the board directory.
set -euo pipefail
target=$1
board_dir=$2
images_dir=$(dirname "$(readlink -f "$0")")
# passed by build.sh from the board's declaration
: "${BEET_BOARD:?}" "${BEET_DATA_DEVICE:?}"

# board overlay, copied over the shared one
if [ -d "$board_dir/overlay" ]; then
	rsync -a "$board_dir/overlay/" "$target/"
fi

# the writable data partition, formatted by systemd-makefs when blank
mkdir -p "$target/data"
sed -i '\| /data |d' "$target/etc/fstab"
echo "$BEET_DATA_DEVICE /data ext4 defaults,nosuid,nodev,x-systemd.makefs,x-systemd.device-timeout=10s 0 2" >>"$target/etc/fstab"

# enable every beet unit installed into multi-user.target, after Buildroot's preset-all
wants="$target/usr/lib/systemd/system/multi-user.target.wants"
mkdir -p "$wants"
for unit in "$target"/usr/lib/systemd/system/beet-*.service; do
	if grep -q '^WantedBy=multi-user.target' "$unit"; then
		ln -sf "../$(basename "$unit")" "$wants/$(basename "$unit")"
	fi
done

# build marker, a content hash of the configuration and every image input
build=$(
	{
		sha256sum "$BR2_CONFIG" | cut -d' ' -f1
		cd "$images_dir/.." && find images "boards/$BEET_BOARD" -type f -print0 | sort -z | xargs -0 sha256sum
	} | sha256sum | cut -c1-12
)
printf 'BEET_BOARD=%s\nBEET_BUILD=%s\n' "$BEET_BOARD" "$build" >"$target/etc/beet-build"
