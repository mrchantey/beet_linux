#!/bin/bash
# Acceptance tests for one of a board's built images, run by `just cli <board>/test` after
# `just cli <board>/build`, which pass every pin from the image's declaration. Every image refuses
# wrong pins, inputs and undeclared additions, boots to readiness in QEMU and opens a recovery shell
# on its console. One with a package is ready only once its runtime answers, and one with a screen
# shows it and hears its keyboard and pointer. A netboot board's audit also refuses each forbidden
# variant, and a rebuild reproduces everything it serves.
#
#   images/test.sh <board> <image>
set -uo pipefail
repo=$(cd "$(dirname "$0")/.." && pwd)
usage="usage: images/test.sh <board> <image>"
board=${1:?$usage} image=${2:?$usage}
. "$repo/images/container.sh"
require_pins BEET_BOARD BEET_BOOT BEET_CONSOLE BEET_LAYERS BUILDROOT_VERSION BUILDROOT_SHA256 BEET_KERNEL_SHA256
objdir=$repo/out/buildroot/$board/$image
images=$objdir/images
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
failed=0

ensure_container
# a command in the build container, read only but for the board's output
in_container() {
	podman run --rm --network none --userns=keep-id --user "$(id -u):$(id -g)" -e HOME=/tmp \
		-v "$repo:$repo:ro" -v "$objdir:$objdir" -w "$repo" "$container_image" "$@"
}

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

read -ra layers <<<"$BEET_LAYERS"
build=$(cat "$images/beet-build")

expect "the audit refuses every forbidden variant" 0 \
	'ok: refuses a root login with no password' 'ok: refuses a console login' 'ok: refuses forwarding turned on' \
	'ok: refuses an unmarked build' 'ok: refuses a declared package with no runtime' 'ok: refuses an undeclared addition' -- \
	in_container "$repo/images/audit.sh" --self-test

expect "the image adds what its layers declare" 0 -- \
	"$repo/images/audit.sh" --compare "$objdir/inventory.txt" "${layers[@]}"

# every fragment is refused where it is not declared
for fragment in "${layers[@]}"; do
	[[ $fragment == images/fragments/* ]] || continue
	others=()
	for layer in "${layers[@]}"; do [ "$layer" = "$fragment" ] || others+=("$layer"); done
	expect "the ${fragment##*/} fragment's additions are refused undeclared" 1 'audit: undeclared ' -- \
		"$repo/images/audit.sh" --compare "$objdir/inventory.txt" "${others[@]}"
done

images_before=$(cd "$images" && sha256sum -- *)

# what a boot reports of the runtime: the build marker it answered, or none for an image without one
runtime=none
[ -z "${BEET_IMAGE_PACKAGE:-}" ] || runtime=$build
case "$BEET_BOOT" in
QemuDirect) boot_diagnostics=('diag root ro' 'diag data ext4' 'diag journal_errors 0') ;;
RpiNetboot) boot_diagnostics=('diag data tmpfs' 'diag forwarding 0') ;;
esac
expect "a cold boot is ready, its runtime answering the image's build marker where it has one" 0 \
	"^ *[0-9.]+s BEET_READY $build" "diag runtime $runtime" 'diag runtime_restarts 0' 'diag secrets present' \
	'diag failed 0' 'BEET_JOURNAL_END' "${boot_diagnostics[@]}" -- \
	"$repo/images/vm.sh" "$board" "$image"

if [ "$runtime" != none ]; then
	# a unit systemd holds as active, over one that would answer
	silent=$(printf '[Service]\nExecStart=\nExecStart=/bin/sleep infinity\n' | base64 -w0)
	expect "a runtime that runs and never answers is no ready image" 3 "BEET_FAILED $build state=running runtime=silent" -- \
		"$repo/images/vm.sh" "$board" "$image" \
		--append "systemd.set_credential_binary=systemd.unit-dropin.beet-runtime.service:$silent"
fi

# printed by a shell alone, since the console echoes what is typed as it was
expect "recovery opens a root shell on the board's console" 0 "BEET_READY $build" 'step wait:recovered-0-42' -- \
	"$repo/images/vm.sh" "$board" "$image" --append "systemd.debug_shell=$BEET_CONSOLE" \
	--step 'type:echo recovered-$(id -u)-$((40 + 2))' --step 'wait:recovered-0-42'

case "$BEET_BOOT" in
QemuDirect)

	expect "a broken service is reported with its journal" 3 \
		'BEET_FAILED .*beet-smoke-broken.service' 'beet-smoke-broken.service: Main process exited' -- \
		"$repo/images/vm.sh" "$board" "$image" --append beet.smoke.break

	if [[ " ${BEET_GUEST_DEVICES:-} " == *" Screen "* ]]; then
		# the page's own colors: what a key opens, what the pointer opens and what it points at
		by_key=2060c0 by_pointer=c06020 pointed=20a060
		open_by_key=(--step key:tab --step key:ret --step "shows:$by_key")
		runtime_answers=(--step 'type:/usr/libexec/beet/runtime-marker 120' --step "wait:^$build")

		expect "a page on the guest's screen is worked by its keyboard and pointer" 0 \
			"BEET_READY $build" "step shows:$by_key" "step shows:$by_pointer" -- \
			"$repo/images/vm.sh" "$board" "$image" --step "hides:$by_key" "${open_by_key[@]}" \
			--step "hides:$by_pointer" --step "point:$pointed" --step click:left --step "shows:$by_pointer"

		# another session's while it is on the screen, its page kept as it was
		expect "the seat is given to another terminal and taken again" 0 "step hides:$by_key" -- \
			"$repo/images/vm.sh" "$board" "$image" "${open_by_key[@]}" \
			--step key:ctrl-alt-f2 --step "hides:$by_key" --step key:ctrl-alt-f1 --step "shows:$by_key"

		# a lost seat is asked for again by the same process, a refused one until it is given
		expect "a lost seat is reported and taken again once it is given" 0 'step wait:.*the seat was lost' -- \
			"$repo/images/vm.sh" "$board" "$image" --append "systemd.debug_shell=$BEET_CONSOLE" "${open_by_key[@]}" \
			--step 'type:systemctl stop seatd' --step "hides:$by_key" \
			--step 'type:journalctl -b -u beet-runtime --no-pager -o cat' --step 'wait:the seat was lost' \
			--step 'type:journalctl -b -u beet-runtime --no-pager -o cat' --step 'wait:the seat `seat0` was refused' \
			--step 'type:systemctl start seatd' --step "shows:$by_key"

		# what a process killed held is given back by the kernel and seatd, not by it
		expect "a runtime started again takes the seat after an exit and after a kill" 0 -- \
			"$repo/images/vm.sh" "$board" "$image" --append "systemd.debug_shell=$BEET_CONSOLE" "${open_by_key[@]}" \
			--step 'type:systemctl restart beet-runtime' --step "hides:$by_key" "${runtime_answers[@]}" "${open_by_key[@]}" \
			--step 'type:systemctl kill -s KILL beet-runtime' --step "hides:$by_key" "${runtime_answers[@]}" "${open_by_key[@]}"

		# two counts of the frames shown, thirty seconds of a page at rest apart
		frames='journalctl -b -u beet-runtime --no-pager -o cat | grep -c "shown in"'
		logged=$(printf '[Service]\nEnvironment=RUST_LOG=info,beet_linux=debug\n' | base64 -w0)
		expect "a page at rest draws no frame" 0 'step wait:.*rested-0' -- \
			"$repo/images/vm.sh" "$board" "$image" \
			--append "systemd.debug_shell=$BEET_CONSOLE systemd.set_credential_binary=systemd.unit-dropin.beet-runtime.service:$logged" \
			"${open_by_key[@]}" \
			--step "type:sleep 5; before=\$($frames); sleep 30; echo shown-\$before rested-\$((\$($frames) - before))" \
			--step 'wait:^shown-[1-9][0-9]* rested-0'
	fi

	expect "a missing readiness line times out with the last serial lines" 4 \
		'no readiness line within 240s' 'last serial lines' -- \
		"$repo/images/vm.sh" "$board" "$image" --append systemd.mask=beet-ready.service --timeout 240
	;;
RpiNetboot)
	expect "the board's audit refuses every forbidden variant" 0 \
		'ok: refuses a NAT module' 'ok: refuses a card driver' 'ok: refuses data on the card' -- \
		in_container "$repo/boards/$board/audit.sh" "$objdir" --self-test

	expect "the outputs match the hashes the build recorded" 0 -- \
		sh -c "cd '$images' && sha256sum --quiet -c '$objdir/images.sha256'"
	;;
esac

expect "repeated boots leave the built images unchanged" 0 -- \
	test "$images_before" = "$(cd "$images" && sha256sum -- *)"

# the version is Buildroot's alone, no commit of this repository, so any checkout builds one image
expect "the image is named by Buildroot's release alone" 0 "^VERSION=$BUILDROOT_VERSION\$" -- \
	cat "$objdir/target/usr/lib/os-release"

expect "the configuration names no commit, which would start every build over" 0 '^BR2_EXTERNAL_BEET_LINUX_VERSION=""$' -- \
	cat "$objdir/.config"

zero=0000000000000000000000000000000000000000000000000000000000000000

# a bad pin refuses before Buildroot is read or extracted
expect "a bad Buildroot hash fails before assembly" 3 'refused: .* does not match BUILDROOT_SHA256' -- \
	env BUILDROOT_SHA256=$zero "$repo/images/build.sh" "$board" "$image" image

expect "a bad kernel hash fails before assembly" 3 'refused: .* does not match BEET_KERNEL_SHA256' -- \
	env BEET_KERNEL_SHA256=$zero "$repo/images/build.sh" "$board" "$image" image

# the scripts hold no pins of their own, so a run without them is refused
expect "a run without pins is refused" 2 'refused: missing pins BUILDROOT_URL' -- \
	env -u BUILDROOT_URL "$repo/images/build.sh" "$board" "$image" image

# a corrupted package download fails Buildroot's own hash check
src=$repo/out/src/buildroot-$BUILDROOT_VERSION
download=$(ls "$repo"/out/dl/bash/bash-*.tar.* | head -1)
cp "$download" "$tmp/"
printf 'corrupt' >>"$tmp/$(basename "$download")"
expect "a corrupted download fails its package hash" 2 'ERROR: .*has wrong sha256 hash' -- \
	"$src/support/download/check-hash" "$tmp/$(basename "$download")" "$(basename "$download")" "$src/package/bash/bash.hash"

# a rebuild of the kernel and every image from scratch reproduces the recorded hashes
if [ "$BEET_BOOT" = RpiNetboot ]; then
	recorded=$(cat "$objdir/images.sha256")
	# compiled again, never read back from the compiler cache
	export CCACHE_RECACHE=1
	podman run --rm --userns=keep-id --user "$(id -u):$(id -g)" -e HOME=/tmp -e "BR2_DL_DIR=$repo/out/dl" \
		-v "$repo:$repo" -w "$objdir" "$container_image" make -s linux-dirclean >/dev/null
	expect "a rebuild of the kernel and userspace image succeeds" 0 "built $board" -- \
		"$repo/images/build.sh" "$board" "$image" image
	expect "the rebuild matches the first build's hashes" 0 -- \
		test "$recorded" = "$(cat "$objdir/images.sha256")"
fi

echo "$failed failed"
[ "$failed" = 0 ]
