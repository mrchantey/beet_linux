#!/bin/bash
# Pins or builds a package inside the container, as a user of its own since makepkg refuses root.
#
#   makepkg.sh pin <folder> <night> <sources> <pinned folder>   the folder moved to `night`
#   makepkg.sh build <folder> <sources> <packages>              the package it describes
#   makepkg.sh stand-in <runtime> <file> <padding>              a local runtime laid out as a night's
#                                                               release, larger by `padding`, ie 64M
#
# `sources` keeps what makepkg fetches, and is where a stand-in for a night is laid out.
set -euo pipefail
verb=$1
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/sources" "$work/packages"

# runs a command in the copied folder as the builder
built() {
	chown -R builder: "$work"
	(cd "$work/package" && runuser -u builder -- env SRCDEST="$work/sources" PKGDEST="$work/packages" "$@")
}

# keep <folder> <file..>: each file copied whole or not at all, so one cut short is never taken for it
keep() {
	local folder=$1 file
	shift
	for file in "$@"; do
		cp "$file" "$folder/.part"
		mv "$folder/.part" "$folder/${file##*/}"
	done
}

# the route of the package in the copied folder
route() { case $(sed -n 's/^pkgname=//p' "$work/package/PKGBUILD") in beet-desktop-bin) echo arch/desktop ;; *) echo arch ;; esac; }

case $verb in
pin)
	folder=$2 night=$3 sources=$4 pinned=$5
	[[ $night =~ ^[0-9]{4}-[0-9]{2}-[0-9]{2}$ ]] || { echo "refused: \`$night\` is no night, ie 2026-12-27" >&2; exit 2; }
	cp -r "$folder" "$work/package"
	cp "$sources"/*"$night"* "$work/sources" 2>/dev/null || true
	pkgbuild=$work/package/PKGBUILD
	# the version is the one its source declares
	sed -i "s/^_night=.*/_night=$night/; s/^_version=.*/_version=0/; s/^pkgrel=.*/pkgrel=1/" "$pkgbuild"
	built updpkgsums
	version=$(tar -xzOf "$work/sources/beet-$night.tar.gz" "beet-nightly-$night/Cargo.toml" |
		sed -n '/^\[workspace.package\]/,/^\[/s/^version *= *"\(.*\)"/\1/p')
	[[ $version ]] || { echo "refused: beet at nightly-$night names no version" >&2; exit 3; }
	sed -i "s/^_version=.*/_version=$version/" "$pkgbuild"
	mkdir -p "$pinned"
	cp "$work/package/"* "$pinned"
	;;
build)
	folder=$2 sources=$3 packages=$4
	cp -r "$folder" "$work/package"
	grep -q '^_night=.' "$work/package/PKGBUILD" ||
		{ echo "refused: no night is pinned, pin one with \`just cli $(route)/pin --night=..\`" >&2; exit 2; }
	mkdir -p "$sources" "$packages"
	night=$(sed -n 's/^_night=//p' "$work/package/PKGBUILD")
	cp "$sources"/*"$night"* "$work/sources" 2>/dev/null || true
	# its dependencies are the guest's to install, and `--nodeps` never installs them here
	built makepkg --nodeps --noconfirm --noprogressbar
	keep "$sources" "$work/sources/"*
	keep "$packages" "$work/packages/"*
	;;
stand-in)
	{ cat "$2"; head -c "$4" /dev/urandom; } | zstd -qf -T0 -o "$3"
	;;
esac
