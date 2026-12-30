#!/bin/bash
# Acceptance tests for one of a board's built images, run by `just cli <board>/test` after
# `just cli <board>/build`, which pass every pin from the image's declaration. Every image refuses
# wrong pins, inputs and undeclared additions, boots to readiness in QEMU and opens a recovery shell
# on its console. One with a package is ready only once its runtime answers, one with a screen
# shows it and hears its keyboard and pointer, a kiosk shows its page through each way it can
# fail, a workspace opens the programs of others, holds each to its sandbox, finds no shell behind
# their own keys and outlives them, and one in a terminal is kept through its runtime's restarts.
# A netboot board's audit also refuses each forbidden variant, it answers the machine serving its boot,
# and its kernel compiled again and its image assembled again are the same.
#
#   images/test.sh <board> <image>
set -uo pipefail
repo=$(cd "$(dirname "$0")/.." && pwd)
usage="usage: images/test.sh <board> <image>"
board=${1:?$usage} image=${2:?$usage}
. "$repo/images/container.sh"
pin_image_container
require_pins BEET_BOARD BEET_BOOT BEET_CONSOLE BEET_LAYERS BUILDROOT_VERSION BUILDROOT_SHA256 BEET_KERNEL_SHA256
objdir=$repo/out/buildroot/$board/$image
images=$objdir/images
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
failed=0

ensure_container
# a command in the build container, read only but for the board's output
in_container() {
	"${container_run_as_user[@]}" --network none -e BEET_DEVICE_TREE \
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
	# one that adds nothing of its own to an image has nothing to refuse
	[[ $fragment == images/fragments/* && -s $repo/$fragment/additions.txt ]] || continue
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
RpiNetboot)
	# nine errors of the emulated Pi's own, its firmware answering for no power domain and no expander GPIO
	errors=9
	# and three where its display's driver is, whose HDMI, TV output and GPU each wait for that power domain
	[[ " $BEET_LAYERS " != *" images/fragments/vc4 "* ]] || errors=12
	boot_diagnostics=('diag root ro' 'diag data tmpfs' 'diag forwarding 0' "diag journal_errors $errors\$")
	;;
esac
# the screen, keyboard and pointer a guest has
if [[ "$BEET_BOOT" = QemuDirect && " ${BEET_GUEST_DEVICES:-} " == *" Screen "* ]]; then
	boot_diagnostics+=('diag screen Virtual-1 connected [0-9]+x[0-9]+' 'diag keyboards 1' 'diag pointers 1')
fi
expect "a cold boot is ready, its runtime answering the image's build marker where it has one" 0 \
	"^ *[0-9.]+s BEET_READY $build" "diag runtime $runtime" 'diag runtime_restarts 0' 'diag secrets present' 'diag recovery inactive' \
	'diag failed 0' 'BEET_JOURNAL_END' "${boot_diagnostics[@]}" -- \
	"$repo/images/vm.sh" "$board" "$image"

# the kernel argument running a command in place of the image's runtime: runtime_runs <command>
runtime_runs() {
	echo "systemd.set_credential_binary=systemd.unit-dropin.beet-runtime.service:$(
		printf '[Service]\nExecStart=\nExecStart=%s\n' "$1" | base64 -w0
	)"
}

if [ "$runtime" != none ]; then
	# a unit systemd holds as active, over one that would answer
	expect "a runtime that runs and never answers is no ready image" 3 "BEET_FAILED $build state=running runtime=silent" -- \
		"$repo/images/vm.sh" "$board" "$image" \
		--append "$(runtime_runs '/bin/sleep infinity')"
fi

# a root shell on the console, which `type` types at
console=(--append "systemd.debug_shell=$BEET_CONSOLE")

# printed by a shell alone, since the console echoes what is typed as it was
expect "recovery opens a root shell on the board's console" 0 "BEET_READY $build" 'diag recovery active' 'step wait:recovered-0-42' -- \
	"$repo/images/vm.sh" "$board" "$image" "${console[@]}" \
	--step 'type:echo recovered-$(id -u)-$((40 + 2))' --step 'wait:recovered-0-42'

if [[ "$BEET_BOOT" = RpiNetboot && " ${BEET_GUEST_DEVICES:-} " == *" Keyboard "* ]]; then
	# asked until it has them, since the emulated Pi's USB hub drops off and returns every few seconds
	plugged='for input in keyboards pointers; do until beet-diag | grep "^diag $input 1$"; do sleep 0.3; done; done'
	expect "the report counts the keyboard and pointer plugged in" 0 'step wait:.*pointers' -- \
		"$repo/images/vm.sh" "$board" "$image" "${console[@]}" \
		--step "type:$plugged" --step 'wait:^diag keyboards 1' --step 'wait:^diag pointers 1'
fi

if [[ " $BEET_LAYERS " == *" images/fragments/measure "* ]]; then
	# read as a board's server reads it, through the runtime
	expect "the runtime answers what the image costs" 0 'step wait:.*machine' 'step wait:.*runtime' 'step wait:.*frames' -- \
		"$repo/images/vm.sh" "$board" "$image" "${console[@]}" \
		--step 'type:until wget -q -O - http://127.0.0.1:8337/image/measure | tail -n 4 | grep frames; do sleep 1; done; wget -q -O - http://127.0.0.1:8337/image/measure' \
		--step 'wait:^[0-9.]+ machine [0-9]+ 0 0$' --step 'wait:^[0-9.]+ runtime [0-9]+ [0-9]+ [0-9.]+$' --step 'wait:^[0-9.]+ frames [0-9]+( [0-9.-]+){4}$'
fi

case "$BEET_BOOT" in
QemuDirect)

	expect "a broken service is reported with its journal" 3 \
		'BEET_FAILED .*beet-smoke-broken.service' 'beet-smoke-broken.service: Main process exited' -- \
		"$repo/images/vm.sh" "$board" "$image" --append beet.smoke.break

	# prints the line matching $1 of the runtime, or of the unit $2, once it is logged, the match
	# written so that typing it is no match itself
	logs() {
		echo "until journalctl -b -u ${2:-beet-runtime} --no-pager -o cat | grep -m1 '$1'; do sleep 1; done"
	}
	# until the runtime, started again, answers the image's build marker
	runtime_answers=(--step 'type:/usr/libexec/beet/runtime-marker 120' --step "wait:^$build")

	# a workspace's guest, once its page shows its own fill. Its runtime answers, and so the guest is ready,
	# while the page is loading, and a key pressed before then is heard by nobody
	guest=("$repo/images/vm.sh" "$board" "$image" --step shows:17171b)

	# a kiosk's browser draws over what the guest shows by itself
	if [[ " $BEET_LAYERS " == *" images/fragments/kiosk "* ]]; then
		# the kiosk package's page before its press and after, and the plain error
		before=101820 after=206040 unanswered=601818
		# asked of the runtime's own records until it answers the count $1, a press reaching them a moment
		# after its key
		counts='counts() { until wget -qO- "http://127.0.0.1:8337/xrpc/org.beet.records.getRecord?collection=com.example.screen.presses&rkey=self" | grep "count.:$1}"; do sleep 0.3; done; }'
		expect "the count a page shows is the one its runtime answers" 0 'step wait:.count.:2' -- \
			"$repo/images/vm.sh" "$board" "$image" "${console[@]}" --step "type:$counts" --step "shows:$pointed" \
			--step key:tab --step key:tab --step key:tab --step key:ret --step 'type:counts 1' --step 'wait:.count.:1' \
			--step key:ret --step 'type:counts 2' --step 'wait:.count.:2' --step screenshot:counted

		# another login session's while it is on the screen, its page kept as it was
		expect "the seat is given to another terminal and taken again" 0 "step hides:$by_key" -- \
			"$repo/images/vm.sh" "$board" "$image" "${open_by_key[@]}" \
			--step key:ctrl-alt-f2 --step "hides:$by_key" --step key:ctrl-alt-f1 --step "shows:$by_key"

		# a lost seat is asked for again by the same process, a refused one until it is given
		expect "a lost seat is reported and taken again once it is given" 0 'step wait:.*the seat was lost' -- \
			"$repo/images/vm.sh" "$board" "$image" "${console[@]}" "${open_by_key[@]}" \
			--step 'type:systemctl stop seatd' --step "hides:$by_key" \
			--step "type:$(logs 'the seat was los[t]')" --step 'wait:the seat was lost' \
			--step "type:$(logs 'the seat .* was refuse[d]')" --step 'wait:the seat `seat0` was refused' \
			--step 'type:systemctl start seatd' --step "shows:$by_key"

		# what a process held is given back by the kernel and seatd however it ends
		expect "a runtime started again takes the seat after it is stopped and after it is killed" 0 -- \
			"$repo/images/vm.sh" "$board" "$image" "${console[@]}" "${open_by_key[@]}" \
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
	# asked from its own shell, as the machine serving it asks over the cable: a question it refuses, the
	# boot it runs, then that build with no shell, which reboots it. A prefix tells an answer from the
	# question echoed
	question="bash -c 'exec 3<>/dev/tcp/127.0.0.1/7341; echo \$0 >&3; sed s/^/answered-/ <&3'"
	expect "the board answers for its boot, and reboots where another is served" 0 \
		'step wait:answered-BEET_REFUSED' "step wait:answered-BEET_READY $build" "step wait:answered-BEET_STALE $build" 'step wait:reboot: ' -- \
		"$repo/images/vm.sh" "$board" "$image" --append "systemd.debug_shell=$BEET_CONSOLE" \
		--step "type:$question nonsense" --step 'wait:answered-BEET_REFUSED' \
		--step "type:$question '$build recovery'" --step "wait:answered-BEET_READY $build" \
		--step "type:$question $build" --step "wait:answered-BEET_STALE $build" --step 'wait:reboot: Restarting system'

	expect "the board's own command line turns IPv6 off" 0 'step wait:ipv6-off' -- \
		"$repo/images/vm.sh" "$board" "$image" --append "systemd.debug_shell=$BEET_CONSOLE" \
		--step 'type:[ -e /proc/net/if_inet6 ] && state=on || state=off; echo ipv6-$state' --step 'wait:ipv6-off'

	expect "the board's audit refuses every forbidden variant" 0 \
		'ok: refuses a NAT module' 'ok: refuses a card driver' 'ok: refuses data on the card' 'ok: refuses a recovery shell built into the kernel' -- \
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

# the kernel compiled again, and the image assembled again from the packages and runtime already
# built, reproduce the recorded hashes
if [ "$BEET_BOOT" = RpiNetboot ]; then
	recorded=$(cat "$objdir/images.sha256")
	# compiled again, never read back from the compiler cache
	export CCACHE_RECACHE=1
	"${container_run_as_user[@]}" -e "BR2_DL_DIR=$repo/out/dl" \
		-v "$repo:$repo" -w "$objdir" "$container_image" make -s linux-dirclean >/dev/null
	expect "the kernel is compiled and the image assembled again" 0 "built $board" -- \
		"$repo/images/build.sh" "$board" "$image" image
	expect "both match the first build's hashes" 0 -- \
		test "$recorded" = "$(cat "$objdir/images.sha256")"
fi

echo "$failed failed"
[ "$failed" = 0 ]
