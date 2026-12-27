#!/bin/bash
# Pins, builds or proves a Pacman package rootless in the pinned container, run by `just cli arch/..`,
# which passes every pin from `arch/arch.bsx` as the environment.
#
#   arch/package.sh pin <package> <night>       move the package to a released night, for review
#   arch/package.sh build <package>             build it into out/arch/packages
#   arch/package.sh test <package> [<runtime>]  prove the two newest packages built in a clean guest,
#                                               or two made from a local runtime standing for two nights
#   arch/package.sh screen <package> <runtime>
#                                               prove a page on the guest's own screen, by its gpu
#
# exit 2: a missing pin or unknown package, 3: an input failed its pin
set -euo pipefail
repo=$(cd "$(dirname "$0")/.." && pwd)
out=$repo/out/arch
verb=${1:?usage: arch/package.sh pin|build|test|screen <package> ..}
package=${2:?expected a package, ie beet-bin}
shift 2

for name in ARCH_BASE ARCH_DAY; do
	[ -n "${!name:-}" ] || { echo "refused: missing pin $name, run the script through its \`just cli arch/..\` route" >&2; exit 2; }
done
[ -f "$repo/arch/$package/PKGBUILD" ] || { echo "refused: unknown package $package" >&2; exit 2; }
mkdir -p "$out"

# the container's stage, tagged by the hash of its definition and pins
stage=tools
case $verb-$package in
screen-*) stage=screen ;;
test-beet-desktop-bin) stage=login ;;
esac
context=$repo/arch/container
image=localhost/beet-linux-arch-$stage:$(
	{ find "$context" -type f -print0 | sort -z | xargs -0 cat; printf '%s\n' "$ARCH_BASE" "$ARCH_DAY"; } | sha256sum | cut -c1-12
)
podman image exists "$image" || podman build --build-arg "ARCH_BASE=$ARCH_BASE" --build-arg "ARCH_DAY=$ARCH_DAY" \
	--target "$stage" -t "$image" -f "$context/Containerfile" "$context"

# in_container [podman options] -- <command..>: the packages read only at /arch, what is built at /out
in_container() {
	local options=()
	while [ "$1" != -- ]; do options+=("$1"); shift; done
	shift
	podman run --rm "${options[@]}" -v "$repo/arch:/arch:ro" -v "$out:/out" "$image" "$@"
}

# what this machine has that an emulator is faster by
devices=()
[ ! -w /dev/kvm ] || devices=(--device /dev/kvm --group-add keep-groups)

# on_screen [podman options] -- <command..>: in the container, for a guest with a screen
on_screen() {
	[ ! -w /dev/udmabuf ] || devices+=(--device /dev/udmabuf)
	in_container "${devices[@]}" --network none -v "$repo/images/vm.py:/images/vm.py:ro" -e PYTHONPATH=/images "$@"
}

case $verb in
pin)
	in_container -- /arch/makepkg.sh pin "/arch/$package" "${1:?expected a night, ie 2026-12-27}" /out/sources /out/pinned
	cp "$out/pinned/PKGBUILD" "$repo/arch/$package/PKGBUILD"
	;;
build)
	in_container -- /arch/makepkg.sh build "/arch/$package" /out/sources /out/packages
	;;
test)
	packages=packages sources=sources pinned=/arch/$package
	if [ $# -gt 0 ]; then
		runtime=$(realpath "$1") packages=stand-in/packages sources=stand-in/sources pinned=/out/stand-in/2001-01-02
		rm -rf "$out/stand-in"
		mkdir -p "$out/stand-in/sources"
		# what the package calls the release it fetches, ie `beet`
		release=$(sed -n 's/^noextract=("\(.*\)-$_night.zst")/\1/p' "$repo/arch/$package/PKGBUILD")
		for night in 2001-01-01 2001-01-02; do
			# the later is the larger, so an upgrade to it needs room
			padding=0
			[ "$night" = 2001-01-01 ] || padding=64M
			for source in beet beet_linux; do
				git -C "$repo/../$source" archive --prefix="$source-nightly-$night/" -o "$out/stand-in/sources/$source-$night.tar.gz" HEAD
			done
			in_container -v "$runtime:/runtime:ro" -- /arch/makepkg.sh stand-in /runtime "/out/stand-in/sources/$release-$night.zst" "$padding"
			in_container -- /arch/makepkg.sh pin "/arch/$package" "$night" /out/stand-in/sources "/out/stand-in/$night"
			in_container -- /arch/makepkg.sh build "/out/stand-in/$night" /out/stand-in/sources "/out/$packages"
		done
	fi
	mapfile -t built < <(find "$out/$packages" -name "$package-*.pkg.tar.zst" -printf '%f\n' 2>/dev/null | sort -V | tail -2)
	[ "${#built[@]}" = 2 ] || { echo "refused: an upgrade needs two packages in $out/$packages, build two nights or name a local runtime" >&2; exit 2; }

	# a download that changed since it was pinned, or was cut short, is refused before anything is
	# built from it
	for fault in altered cut-short; do
		rm -rf "$out/$fault"
		cp -r "$out/$sources" "$out/$fault"
		for source in "$out/$fault"/*.zst; do
			case $fault in
			altered) echo altered >>"$source" ;;
			cut-short) truncate -s $(($(stat -c %s "$source") / 2)) "$source" ;;
			esac
		done
		if in_container -- /arch/makepkg.sh build "$pinned" "/out/$fault" "/out/$fault/packages" >"$out/$fault/log" 2>&1 ||
			! grep -q 'did not pass the validity check' "$out/$fault/log" || [ -n "$(ls "$out/$fault/packages")" ]; then
			echo "FAIL a download $fault since its pin is refused" >&2
			tail -20 "$out/$fault/log" >&2
			exit 1
		fi
		echo "ok   a download $fault since its pin is refused"
		rm -rf "$out/$fault"
	done

	built=("/out/$packages/${built[0]}" "/out/$packages/${built[1]}")
	case $package in
	beet-desktop-bin) on_screen -- python3 -B /arch/session.py "${built[@]}" /out/logs ;;
	*) in_container "${devices[@]}" -- python3 /arch/guest.py "${built[@]}" /out/logs ;;
	esac
	;;
screen)
	runtime=$(realpath "${1:?expected a beet-linux with the gpu_screen feature, ie target/release/beet-linux}")
	on_screen -v "$runtime:/beet-linux:ro" -v "$repo/images/packages/screen:/page:ro" -- \
		python3 -B /arch/screen.py /beet-linux /page /out/logs
	;;
*)
	echo "refused: unknown verb $verb" >&2
	exit 2
	;;
esac
