#!/bin/bash
# Buildroot post-build: applies the board directory passed in BR2_ROOTFS_POST_SCRIPT_ARGS
# to the shared userspace. Arguments: the target directory, then the board directory.
set -euo pipefail
target=$1
board_dir=$2
# passed by build.sh from the board's declaration
: "${BEET_BOARD:?}" "${BEET_DATA_DEVICE:?}" "${BEET_BUILD:?}"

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

# build marker, the content hash images/build.sh computed over the configuration and every image input
printf 'BEET_BOARD=%s\nBEET_BUILD=%s\n' "$BEET_BOARD" "$BEET_BUILD" >"$target/etc/beet-build"
