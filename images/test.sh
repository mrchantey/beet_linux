#!/bin/bash
# Acceptance tests for one of a board's built images, run by `just cli <board>/test` after
# `just cli <board>/build`, which pass every pin from the image's declaration. Every image refuses
# wrong pins, inputs and undeclared additions, boots to readiness in QEMU and opens a recovery shell
# on its console. One with a package is ready only once its runtime answers, one with a screen
# shows it and hears its keyboard and pointer, one with a terminal keeps its program through its
# runtime's restarts, and a kiosk shows its page through each way it can fail. A netboot board's
# audit also refuses each forbidden variant, and a rebuild reproduces everything it serves.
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

	# a kiosk's browser draws over what the guest shows by itself
	if [[ " $BEET_LAYERS " == *" images/fragments/kiosk "* ]]; then
		# the kiosk package's page before its press and after, and the plain error
		before=101820 after=206040 offline=601818
		# read back through the runtime's own records, whose answer ends no line
		count="wget -qO- 'http://127.0.0.1:8337/xrpc/org.beet.records.getRecord?collection=com.example.kiosk.presses&rkey=self'; echo"
		# the page's process filtered and in a namespace of its own, by the browser
		isolated='w=$(pidof -s WPEWebProcess); grep Seccomp: /proc/$w/status; [ $(readlink /proc/$w/ns/pid) = $(readlink /proc/1/ns/pid) ] || echo apart-$((40 + 2))'
		# a host off the device, asked for as the browser's own user, on the bus only it has
		away='systemd-run -q --wait -p User=kiosk -p PrivateTmp=yes -p JoinsNamespaceOf=beet-kiosk.service -E "$(tr "\0" "\n" </proc/$(pidof cog)/environ | grep ^DBUS_SESSION_BUS_ADDRESS)" cogctl open http://192.0.2.1/'
		# killed, and back as itself, its unit having started it once more and no more than once
		killed='killall -9 cog; until systemctl show -P NRestarts beet-kiosk | grep -qx 1; do sleep 1; done; echo restarted-$((40 + 2))'
		expect "the kiosk boots to its page, hears a key, goes nowhere else, and is back after its browser is killed and its runtime stops" 0 \
			"BEET_READY $build" 'step wait:.count.:1' 'step wait:restarted-42' -- \
			"$repo/images/vm.sh" "$board" "$image" --append "systemd.debug_shell=$BEET_CONSOLE" \
			--step "shows:$before" --step screenshot:kiosk --step key:ret --step "shows:$after" \
			--step "type:$count" --step 'wait:.count.:1' --step key:ret --step "shows:$before" \
			--step "type:$isolated" --step 'wait:Seccomp:.2' --step 'wait:apart-42' \
			--step "type:$away" --step "hides:$before" --step "shows:$before" \
			--step "type:$killed" --step 'wait:restarted-42' --step "hides:$before" --step "shows:$before" \
			--step key:ret --step "shows:$after" \
			--step 'type:systemctl stop beet-runtime' --step "shows:$offline" --step screenshot:offline \
			--step 'type:systemctl start beet-runtime' --step "shows:$after"

		late=$(printf '[Service]\nExecStartPre=/bin/sleep 60\nTimeoutStartSec=120\n' | base64 -w0)
		expect "the kiosk's page appears once a runtime that starts late answers" 0 \
			"BEET_READY $build" "step shows:$before" -- \
			"$repo/images/vm.sh" "$board" "$image" \
			--append "systemd.set_credential_binary=systemd.unit-dropin.beet-runtime.service:$late" --step "shows:$before"
	elif [[ " $BEET_LAYERS " == *" images/fragments/terminal "* ]]; then
		# the bands the counter draws: one for the last of its keys pressed, one once it is resized
		one=2060c0 two=20a060 resized=a02060
		# the first the workspace offers, its terminal taking the keys that follow
		open_counter=(--step key:alt-o --step key:ret)
		runtime_answers=(--step 'type:/usr/libexec/beet/runtime-marker 120' --step "wait:^$build")

		expect "a program in a terminal is typed into and resized, and goes on while its pane is closed" 0 			"BEET_READY $build" "step shows:$one" "step shows:$resized" -- \
			"$repo/images/vm.sh" "$board" "$image" "${open_counter[@]}" --step key:1 --step "shows:$one" --step screenshot:terminal \
			"${open_counter[@]}" --step key:2 --step "shows:$two" --step key:shift-alt-left --step "shows:$resized" \
			--step key:alt-w --step "hides:$two" --step key:alt-o --step key:tab --step key:ret --step "shows:$two"

		# a band is the program's own memory, so one started again would show none
		expect "a program goes on through its runtime stopping and being killed" 0 'step wait:held-1' -- \
			"$repo/images/vm.sh" "$board" "$image" --append "systemd.debug_shell=$BEET_CONSOLE" \
			"${open_counter[@]}" --step key:1 --step "shows:$one" \
			--step 'type:systemctl restart beet-runtime' --step "hides:$one" "${runtime_answers[@]}" --step "shows:$one" \
			--step 'type:systemctl kill -s KILL beet-runtime' --step "hides:$one" "${runtime_answers[@]}" --step "shows:$one" \
			--step 'type:echo held-$(pgrep -fc "^/bin/bash /usr/libexec/beet/counte[r]")' --step 'wait:^held-1'

		if [[ " $BEET_LAYERS " == *" images/fragments/shell "* ]]; then
			# each key of a line typed at the guest's own keyboard, then return
			keys() {
				local line=$1 key i
				for ((i = 0; i < ${#line}; i++)); do
					key=${line:i:1}
					case $key in ' ') key=spc ;; /) key=slash ;; esac
					printf -- '--step\nkey:%s\n' "$key"
				done
				printf -- '--step\nkey:ret\n'
			}
			readarray -t run_counter < <(keys /usr/libexec/beet/counter)
			readarray -t leave < <(keys exit)
			expect "a shell in a terminal has its job stopped by Ctrl-C and is left" 0 \
				'step wait:left-0' -- \
				"$repo/images/vm.sh" "$board" "$image" --append "systemd.debug_shell=$BEET_CONSOLE" \
				--step key:alt-o --step key:tab --step key:ret "${run_counter[@]}" --step key:1 --step "shows:$one" \
				--step key:ctrl-c --step "hides:$one" "${run_counter[@]}" --step key:2 --step "shows:$two" \
				--step key:ctrl-c --step "hides:$two" "${leave[@]}" \
				--step 'type:while pgrep -x bash -U beet >/dev/null; do sleep 1; done; echo left-$(pgrep -cx bash -U beet)' --step 'wait:^left-0'
		fi
	elif [[ " ${BEET_GUEST_DEVICES:-} " == *" Screen "* ]]; then
		# the page's own colors: what a key opens, what the pointer opens and what it points at
		by_key=2060c0 by_pointer=c06020 pointed=20a060
		open_by_key=(--step key:tab --step key:ret --step "shows:$by_key")
		runtime_answers=(--step 'type:/usr/libexec/beet/runtime-marker 120' --step "wait:^$build")

		expect "a page on the guest's screen is worked by its keyboard and pointer" 0 \
			"BEET_READY $build" "step shows:$by_key" "step shows:$by_pointer" -- \
			"$repo/images/vm.sh" "$board" "$image" --step "hides:$by_key" "${open_by_key[@]}" \
			--step "hides:$by_pointer" --step "point:$pointed" --step click:left --step "shows:$by_pointer"

		# another login session's while it is on the screen, its page kept as it was
		expect "the seat is given to another terminal and taken again" 0 "step hides:$by_key" -- \
			"$repo/images/vm.sh" "$board" "$image" "${open_by_key[@]}" \
			--step key:ctrl-alt-f2 --step "hides:$by_key" --step key:ctrl-alt-f1 --step "shows:$by_key"

		# prints the runtime's line matching $1 once it is logged, the match written so that
		# typing it is no match itself
		logs() {
			echo "until journalctl -b -u beet-runtime --no-pager -o cat | grep -m1 '$1'; do sleep 1; done"
		}

		# a lost seat is asked for again by the same process, a refused one until it is given
		expect "a lost seat is reported and taken again once it is given" 0 'step wait:.*the seat was lost' -- \
			"$repo/images/vm.sh" "$board" "$image" --append "systemd.debug_shell=$BEET_CONSOLE" "${open_by_key[@]}" \
			--step 'type:systemctl stop seatd' --step "hides:$by_key" \
			--step "type:$(logs 'the seat was los[t]')" --step 'wait:the seat was lost' \
			--step "type:$(logs 'the seat .* was refuse[d]')" --step 'wait:the seat `seat0` was refused' \
			--step 'type:systemctl start seatd' --step "shows:$by_key"

		# what a process held is given back by the kernel and seatd however it ends
		expect "a runtime started again takes the seat after it is stopped and after it is killed" 0 -- \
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
