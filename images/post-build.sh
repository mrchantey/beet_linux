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

# the writable data mount: a partition formatted by systemd-makefs when blank, or RAM
mkdir -p "$target/data"
sed -i '\| /data |d' "$target/etc/fstab"
if [ "$BEET_DATA_DEVICE" = tmpfs ]; then
	echo "tmpfs /data tmpfs defaults,nosuid,nodev,mode=0755 0 0" >>"$target/etc/fstab"
else
	echo "$BEET_DATA_DEVICE /data ext4 defaults,nosuid,nodev,x-systemd.makefs,x-systemd.device-timeout=10s 0 2" >>"$target/etc/fstab"
fi

# enable every beet unit in the target it installs into, after Buildroot's preset-all
units="$target/usr/lib/systemd/system"
for unit in "$units"/beet-*.service "$units"/beet-*.socket; do
	[ -f "$unit" ] || continue
	wanted_by=$(sed -n 's/^WantedBy=//p' "$unit")
	[ -n "$wanted_by" ] || continue
	mkdir -p "$units/$wanted_by.wants"
	ln -sf "../$(basename "$unit")" "$units/$wanted_by.wants/$(basename "$unit")"
done

# build marker, the content hash images/build.sh computed over the configuration and every image input
printf 'BEET_BOARD=%s\nBEET_BUILD=%s\n' "$BEET_BOARD" "$BEET_BUILD" >"$target/etc/beet-build"
