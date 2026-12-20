#!/bin/bash
# Acceptance tests for a built board image, run by `just cli <board>/test` after
# `just cli <board>/build`, which pass every pin from the board's declaration. Every board refuses
# wrong pins and inputs before assembly, and a QEMU board's image boots to readiness.
#
#   images/test.sh <board>
set -uo pipefail
repo=$(cd "$(dirname "$0")/.." && pwd)
board=${1:?usage: images/test.sh <board>}
. "$repo/images/container.sh"
require_pins BEET_BOARD BEET_BOOT BUILDROOT_VERSION BUILDROOT_SHA256 BEET_KERNEL_SHA256
objdir=$repo/out/buildroot/$board
images=$objdir/images
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
failed=0

# pass when the command's exit code and output match: expect <name> <code> <pattern..> -- <command..>
expect() {
	local name=$1 code=$2
	shift 2
	local patterns=()
	while [ "$1" != -- ]; do patterns+=("$1"); shift; done
	shift
	"$@" >"$tmp/out" 2>&1
	local rc=$? ok=1
	[ "$rc" = "$code" ] || ok=0
	for pattern in "${patterns[@]}"; do grep -Eq -- "$pattern" "$tmp/out" || ok=0; done
	if [ "$ok" = 1 ]; then
		echo "ok   $name"
	else
		echo "FAIL $name, exit $rc, expected $code and ${patterns[*]}"
		sed 's/^/     /' "$tmp/out" | tail -40
		failed=$((failed + 1))
	fi
}

case "$BEET_BOOT" in
QemuDirect)
	base_before=$(cd "$images" && sha256sum rootfs.ext4 Image)

	expect "fresh guest reaches systemd and reports ready" 0 \
		'^ *[0-9.]+s BEET_READY ' 'diag root ro' 'diag data ext4' 'diag secrets present' 'diag failed 0' 'diag journal_errors 0' 'BEET_JOURNAL_END' -- \
		"$repo/images/vm.sh" "$board"

	expect "a broken service is reported with its journal" 3 \
		'BEET_FAILED .*beet-smoke-broken.service' 'beet-smoke-broken.service: Main process exited' -- \
		"$repo/images/vm.sh" "$board" --append beet.smoke.break

	expect "a missing marker times out with the last serial lines" 4 \
		'no readiness marker within 240s' 'last serial lines' -- \
		"$repo/images/vm.sh" "$board" --append systemd.mask=beet-ready.service --timeout 240

	expect "repeated runs leave the base images unchanged" 0 -- \
		test "$base_before" = "$(cd "$images" && sha256sum rootfs.ext4 Image)"
	;;
esac

zero=0000000000000000000000000000000000000000000000000000000000000000

# a bad pin refuses before Buildroot is read or extracted
expect "a bad Buildroot hash fails before assembly" 3 'refused: .* does not match BUILDROOT_SHA256' -- \
	env BUILDROOT_SHA256=$zero "$repo/images/build.sh" "$board"

expect "a bad kernel hash fails before assembly" 3 'refused: .* does not match BEET_KERNEL_SHA256' -- \
	env BEET_KERNEL_SHA256=$zero "$repo/images/build.sh" "$board"

# the scripts hold no pins of their own, so a run without them is refused
expect "a run without pins is refused" 2 'refused: missing pins BUILDROOT_URL' -- \
	env -u BUILDROOT_URL "$repo/images/build.sh" "$board"

# a corrupted package download fails Buildroot's own hash check
src=$repo/out/src/buildroot-$BUILDROOT_VERSION
download=$(ls "$repo"/out/dl/bash/bash-*.tar.* | head -1)
cp "$download" "$tmp/"
printf 'corrupt' >>"$tmp/$(basename "$download")"
expect "a corrupted download fails its package hash" 2 'ERROR: .*has wrong sha256 hash' -- \
	"$src/support/download/check-hash" "$tmp/$(basename "$download")" "$(basename "$download")" "$src/package/bash/bash.hash"

echo "$failed failed"
[ "$failed" = 0 ]
