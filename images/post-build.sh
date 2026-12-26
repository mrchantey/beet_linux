#!/bin/bash
# Buildroot post-build: finishes the target directory, its one argument, after every layer's
# overlay is copied over it.
set -euo pipefail
target=$1
# passed by build.sh from the image's declaration
: "${BEET_BOARD:?}" "${BEET_DATA_DEVICE:?}" "${BEET_BUILD:?}"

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
# the target outlives a build, so a link an earlier `WantedBy` asked for goes first
rm -f "$units"/*.wants/beet-*
for unit in "$units"/beet-*.service "$units"/beet-*.socket; do
	[ -f "$unit" ] || continue
	wanted_by=$(sed -n 's/^WantedBy=//p' "$unit")
	[ -n "$wanted_by" ] || continue
	mkdir -p "$units/$wanted_by.wants"
	ln -sf "../$(basename "$unit")" "$units/$wanted_by.wants/$(basename "$unit")"
done

# the build marker, the content hash images/build.sh computed over everything the image is made
# from, and the folder a runtime answers it from
printf 'BEET_BOARD=%s\nBEET_BUILD=%s\n' "$BEET_BOARD" "$BEET_BUILD" >"$target/etc/beet-build"
mkdir -p "$target/usr/share/beet/image"
ln -sf ../../../../etc/beet-build "$target/usr/share/beet/image/build"

# a program is setuid by Buildroot's permission tables alone, applied after this. One a package's own
# install made so keeps the bit through a build run as root and loses it through any other, as its
# symbols are stripped, so the image would differ by who built it
find "$target" -type f -perm /6000 -exec chmod ug-s {} +
