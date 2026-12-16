#!/bin/bash
# Acceptance tests for a built QEMU board image, run after `images/build.sh virt`.
#
#   images/test.sh [board]
set -uo pipefail
repo=$(cd "$(dirname "$0")/.." && pwd)
board=${1:-virt}
images=$repo/out/buildroot/$board/images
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

# a bad pin refuses before Buildroot is read or extracted
sed 's/^BUILDROOT_SHA256=.*/BUILDROOT_SHA256=0000000000000000000000000000000000000000000000000000000000000000/' \
	"$repo/images/inputs.env" >"$tmp/inputs.env"
expect "a bad Buildroot hash fails before assembly" 3 'refused: .* does not match BUILDROOT_SHA256' -- \
	env BEET_INPUTS="$tmp/inputs.env" "$repo/images/build.sh" "$board"

# a corrupted package download fails Buildroot's own hash check
. "$repo/images/inputs.env"
src=$repo/out/src/buildroot-$BUILDROOT_VERSION
download=$(ls "$repo"/out/dl/bash/bash-*.tar.* | head -1)
cp "$download" "$tmp/"
printf 'corrupt' >>"$tmp/$(basename "$download")"
expect "a corrupted download fails its package hash" 2 'ERROR: .*has wrong sha256 hash' -- \
	"$src/support/download/check-hash" "$tmp/$(basename "$download")" "$(basename "$download")" "$src/package/bash/bash.hash"

echo "$failed failed"
[ "$failed" = 0 ]
