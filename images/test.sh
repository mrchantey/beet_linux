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

expect "nothing of a container outlives the script that ran it" 0 -- "$repo/images/container_test.sh"

read -ra layers <<<"$BEET_LAYERS"
build=$(cat "$images/beet-build") || { echo "refused: $board/$image has no finished build, run \`just cli $board/build --image=$image\`" >&2; exit 2; }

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
	boot_diagnostics+=('diag connector Virtual-1 connected [0-9]+x[0-9]+' 'diag keyboards 1' 'diag pointers 1')
fi
expect "a cold boot is ready, its runtime answering the image's build marker where it has one" 0 \
	"^ *[0-9.]+s BEET_READY $build" "diag runtime $runtime" 'diag runtime_restarts 0' 'diag secrets present' 'diag recovery inactive' \
	'diag failed 0' 'diag unpacking_failures 0' 'BEET_JOURNAL_END' "${boot_diagnostics[@]}" -- \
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
	expect "beet-diag counts the keyboard and pointer plugged in" 0 'step wait:.*pointers' -- \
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
	# the guest's `counted <collection> <count>`, asking the runtime's own records until they answer that
	# count, a press reaching them a moment after its key
	counted='counted() { until wget -qO- "http://127.0.0.1:8337/xrpc/org.beet.records.getRecord?collection=$1&rkey=self" | grep "count.:$2}"; do sleep 0.3; done; }'
	# until the runtime, started again, answers the image's build marker
	runtime_answers=(--step 'type:/usr/libexec/beet/runtime-marker 120' --step "wait:^$build")

	# a workspace's guest, once its page shows its own fill. Its runtime answers, and so the guest is ready,
	# while the page is loading, and a key pressed before then is heard by nobody
	guest=("$repo/images/vm.sh" "$board" "$image" --step shows:17171b)

	# a kiosk's browser draws over what the guest shows by itself
	if [[ " $BEET_LAYERS " == *" images/fragments/kiosk "* ]]; then
		# the kiosk package's page before its press and after, and the plain error
		before=101820 after=206040 unanswered=601818
		# the page's process filtered and in a namespace of its own, by the browser
		isolated='w=$(pidof -s WPEWebProcess); grep Seccomp: /proc/$w/status; [ $(readlink /proc/$w/ns/pid) = $(readlink /proc/1/ns/pid) ] || echo apart-$((40 + 2))'
		# a page asked for as the browser's own user, on the bus only it has: opens <url>
		opens() {
			echo 'type:systemd-run -q --wait -p User=kiosk -p PrivateTmp=yes -p JoinsNamespaceOf=beet-kiosk.service -E "$(tr "\0" "\n" </proc/$(pidof cog)/environ | grep ^DBUS_SESSION_BUS_ADDRESS)" cogctl open '"$1"
		}
		# each refused by the browser's own filter, rather than by there being no network
		refused='echo refused-$(journalctl -u beet-kiosk --no-pager | grep -c "blocked by a content blocker")'
		# an address the device itself holds, which refuses a connection at once where the unit lets one out
		reach='reach() { wget -T 5 -O- http://192.0.2.1:9/ 2>&1; }; ip addr add 192.0.2.1/32 dev lo'
		outside='reach | grep -q refused && echo outside-$((40 + 2))'
		inside='(echo $BASHPID >/sys/fs/cgroup/system.slice/beet-kiosk.service/cgroup.procs; reach) | grep -q "timed out" && echo inside-$((40 + 2))'
		# how often the unit has started its browser again
		restarts='echo restarts-$(systemctl show -P NRestarts beet-kiosk)'
		killed='killall -9 cog; until systemctl show -P NRestarts beet-kiosk | grep -qx 1; do sleep 1; done; echo restarted-$((40 + 2))'
		given_up='until systemctl is-failed -q beet-kiosk; do killall -q -9 cog; sleep 1; done; echo ended-$(systemctl show -P NRestarts beet-kiosk)'
		expect "the kiosk boots to its page, hears a key, shows no other, and is back after its browser is killed and its runtime stops" 0 \
			"BEET_READY $build" 'step wait:.count.:1' 'step wait:refused-2' 'step wait:inside-42' 'step wait:restarts-1' \
			'step wait:ended-5' -- \
			"$repo/images/vm.sh" "$board" "$image" "${console[@]}" \
			--step "shows:$before" --step screenshot:kiosk --step key:ret --step "shows:$after" \
			--step "type:$counted" --step 'type:counted com.example.kiosk.presses 1' --step 'wait:.count.:1' --step key:ret --step "shows:$before" \
			--step "type:$isolated" --step 'wait:Seccomp:.2' --step 'wait:apart-42' \
			--step "$(opens http://192.0.2.1/)" --step "hides:$before" --step "shows:$before" \
			--step "$(opens http://127.0.0.1:8337/image/build)" --step "hides:$before" --step "shows:$before" \
			--step "type:$refused" --step 'wait:refused-2' \
			--step "type:$reach" --step "type:$outside" --step 'wait:outside-42' --step "type:$inside" --step 'wait:inside-42' \
			--step "type:$restarts" --step 'wait:restarts-0' \
			--step "type:$killed" --step 'wait:restarted-42' --step "hides:$before" --step "shows:$before" \
			--step key:ret --step "shows:$after" \
			--step 'type:systemctl stop beet-runtime' --step "shows:$unanswered" --step screenshot:unanswered \
			--step 'type:systemctl start beet-runtime' --step "shows:$after" \
			--step "type:$restarts" --step 'wait:restarts-1' \
			--step "type:$given_up" --step 'wait:ended-5'

		# what the browser loaded, in order, the guest's screen being read only once it is ready
		loaded='echo loaded-$(journalctl -u beet-kiosk --no-pager | grep "Loaded successfully" | grep -o "<[a-z]*:" | uniq | tr -d "<\n")'
		late='/bin/sh -c "sleep 100; exec /usr/bin/beet --package=fs:."'
		expect "the kiosk shows the plain error while its runtime starts late, then the page" 0 \
			"BEET_READY $build" "step shows:$before" 'step wait:loaded-data:http:' -- \
			"$repo/images/vm.sh" "$board" "$image" --append "systemd.debug_shell=$BEET_CONSOLE $(runtime_runs "$late")" \
			--step "shows:$before" --step "type:$loaded" --step 'wait:loaded-data:http:'
	# a workspace opens two programs of others, each a terminal its counter fills with a color of its own
	elif [[ " $BEET_LAYERS " == *" images/fragments/wayland "* ]]; then
		# each one's fill, and its counter's blocks: a key was typed, by turns, it was given another size,
		# and it is kept to its sandbox. The two terminals mix the same 256 colors differently
		foot=005faf foot_typed=ffaf00 foot_sized=00d7ff foot_kept=5f00ff
		weston=00552a weston_typed=d500aa weston_sized=55d500 weston_kept=aa0000
		open_foot=(--step key:alt-o --step key:ret --step "shows:$foot")
		open_weston=(--step key:alt-o --step key:tab --step key:ret --step "shows:$weston")
		scopes='/sys/fs/cgroup/system.slice/beet-runtime.service/beet-env-*.scope'
		alive='echo restarted-$(systemctl show -P NRestarts beet-runtime)'

		# a key heard twice, or by both, would put out the block it shows
		expect "two programs open side by side, a key reaches the focused one alone, and one is resized and moved" 0 \
			"BEET_READY $build" "step beside:$weston,$foot" -- \
			"${guest[@]}" \
			"${open_foot[@]}" --step key:1 --step "shows:$foot_typed" "${open_weston[@]}" --step "beside:$foot,$weston" \
			--step key:1 --step "shows:$weston_typed" --step "shows:$foot_typed" --step screenshot:wayland \
			--step key:alt-left --step key:1 --step "hides:$foot_typed" --step "shows:$weston_typed" \
			--step "hides:$foot_sized" --step key:shift-alt-right --step "shows:$foot_sized" --step "hides:$foot_typed" \
			--step key:ctrl-alt-right --step "above:$weston,$foot" --step key:ctrl-alt-right --step "beside:$weston,$foot"

		# the program tries each way out itself, and one holding memory without end is killed whole at the
		# ceiling its environment declares, the other going on
		expect "each program is kept to its sandbox, and one past its memory is ended alone" 0 \
			'step wait:.limits-67108864-1-67108864-1' "step hides:$weston" "step shows:$foot_typed" 'step wait:.restarted-0' -- \
			"${guest[@]}" "${console[@]}" \
			"${open_foot[@]}" --step key:t --step "shows:$foot_kept" \
			"${open_weston[@]}" --step key:t --step "shows:$weston_kept" --step "shows:$foot_kept" \
			--step "type:echo limits\$(for scope in $scopes; do printf -- '-%s' \$(cat \$scope/memory.max \$scope/memory.oom.group); done)" \
			--step 'wait:^limits-67108864-1-67108864-1' \
			--step key:m --step "hides:$weston" --step "type:$(logs 'memory ceilin[g]')" --step 'wait:memory ceiling' \
			--step key:alt-left --step key:1 --step "shows:$foot_typed" --step "type:$alive" --step 'wait:^restarted-0'

		# killed as a crash ends one, then opened again in its place
		expect "a program that crashes leaves the other worked and is opened again" 0 'step wait:.restarted-0' -- \
			"${guest[@]}" "${console[@]}" \
			"${open_weston[@]}" "${open_foot[@]}" --step 'type:killall -9 foot' --step "hides:$foot" --step screenshot:crashed \
			--step key:alt-left --step key:1 --step "shows:$weston_typed" \
			--step key:alt-right --step key:tab --step key:ret --step "shows:$foot" --step key:1 --step "shows:$foot_typed" \
			--step key:shift-alt-w --step "hides:$foot" --step "shows:$weston_typed" \
			--step "type:$alive" --step 'wait:^restarted-0'

		expect "a program that does not start leaves the workspace as it was" 0 'step wait:.restarted-0' -- \
			"${guest[@]}" "${console[@]}" \
			"${open_weston[@]}" --step 'type:mount --bind /bin/false /usr/bin/foot; echo broken-$((40 + 2))' --step 'wait:^broken-42' \
			--step key:alt-o --step key:ret --step "type:$(logs 'exited before it opene[d]')" --step 'wait:exited before it opened' \
			--step 'type:umount /usr/bin/foot; echo mended-$((40 + 2))' --step 'wait:^mended-42' \
			--step screenshot:unopened --step "shows:$weston" "${open_foot[@]}" --step key:1 --step "shows:$foot_typed" \
			--step "type:$alive" --step 'wait:^restarted-0'

		# asked on the machine's own loopback, which is nobody the entry opens a program to
		expect "only what the entry declares is launched, and by the user at the screen alone" 0 \
			'step wait:.*undeclared-404' 'step wait:.*declared-403' -- \
			"${guest[@]}" "${console[@]}" \
			--step "type:answered() { wget -SO- http://127.0.0.1:8337/\$1/launch 2>&1 | grep -oE '(HTTP/1.1|error:.*) [0-9]{3}' | grep -oE '[0-9]{3}' | head -1; }" \
			--step 'type:echo undeclared-$(answered bash)' --step 'wait:^undeclared-404' \
			--step 'type:echo declared-$(answered foot)' --step 'wait:^declared-403' --step "hides:$foot"

		# each opens another window at a key of its own: `weston-terminal` running what its first was given,
		# `foot` its account's shell, and the runtime's account has none. Given one, the same key starts it,
		# which proves that the key was heard
		counts='blocks() { grep -l beet/counter $(pidof bash | sed "s#[0-9]*#/proc/&/cmdline#g") | wc -l; }; shells() { local pid n=0; for pid in $(pidof bash sh); do ! grep -q "^Uid:.$(id -u beet)" /proc/$pid/status || grep -q beet/counter /proc/$pid/cmdline || n=$((n + 1)); done; echo $n; }'
		started='started() { journalctl -b -u beet-runtime | grep -c "no primary selection"; }'
		given='sed "/^beet:/s#/bin/false#/bin/bash#" /etc/passwd >/run/passwd; mount --bind /run/passwd /etc/passwd; echo given-$(grep -c "^beet:.*/bash" /etc/passwd)'
		expect "a program's own key for another window opens no shell, the account having none" 0 \
			'step wait:.weston-0' 'step wait:.foot-0' 'step wait:.opened-1' -- \
			"${guest[@]}" "${console[@]}" --step "type:$counts" --step "type:$started" \
			"${open_weston[@]}" --step key:ctrl-shift-n \
			--step 'type:until [ $(blocks) = 2 ]; do sleep 1; done; echo weston-$(shells)' --step 'wait:^weston-0' \
			--step key:shift-alt-w --step "hides:$weston" \
			"${open_foot[@]}" --step key:ctrl-shift-n \
			--step 'type:until [ $(started) = 2 ] && [ $(pidof foot | wc -w) = 1 ]; do sleep 1; done; echo foot-$(shells)' --step 'wait:^foot-0' \
			--step key:shift-alt-w --step "hides:$foot" --step "type:$given" --step 'wait:^given-1' \
			"${open_foot[@]}" --step key:ctrl-shift-n \
			--step 'type:until [ $(shells) = 1 ]; do sleep 1; done; echo opened-$(shells)' --step 'wait:^opened-1'
	elif [[ " $BEET_LAYERS " == *" images/fragments/terminal "* ]]; then
		# the counter's colors, each a program's that shows it: it is there, no key is held in mind or
		# which one is, it was given another size since the last, and it is kept to its sandbox
		fill=303030 waiting=808080 one=005fd7 two=00af5f three=d75f00 resized=af005f kept=5f00ff
		# the tab of the pane its user is in
		tab=003ea8
		opens_shell=
		[[ " $BEET_LAYERS " != *" images/fragments/shell "* ]] || opens_shell=1
		# the menu's controls in order: what each opener starts, the page of keys, then each closed pane
		open_counter=(--step key:alt-o --step key:ret --step "shows:$waiting")
		menu=(--step key:alt-o ${opens_shell:+--step key:tab} --step key:tab)
		# the first counter's process, a moment's child of its own aside
		counter='counter() { pidof counter | tr " " "\n" | sort -n | head -1; }'
		# how often a unit was started again since the boot
		restarts='restarts() { systemctl show -P NRestarts $1; }'

		expect "a program in a terminal is typed into, left for a page and found again still running" 0 \
			"BEET_READY $build" -- \
			"${guest[@]}" "${open_counter[@]}" --step key:1 --step "shows:$one" --step screenshot:terminal \
			--step key:alt-w --step "hides:$fill" --step "hides:$tab" \
			"${menu[@]}" --step key:ret --step "shows:$tab" --step screenshot:keys --step "hides:$one" \
			"${menu[@]}" --step key:tab --step key:ret --step "shows:$one"

		# a key reaches the focused one alone, and what is resized is told so
		expect "two programs in terminals side by side are typed into apart, and one is resized" 0 \
			"BEET_READY $build" -- \
			"${guest[@]}" "${open_counter[@]}" --step key:1 --step "shows:$one" \
			--step "hides:$waiting" --step "hides:$resized" \
			"${open_counter[@]}" --step "shows:$resized" --step key:2 --step "beside:$one,$two" \
			--step key:alt-left --step key:3 --step "beside:$three,$two" --step "hides:$resized" \
			--step key:shift-alt-right --step "shows:$resized" --step screenshot:resized

		expect "a program goes on through its runtime stopping and being killed" 0 'step wait:.held-1-same' -- \
			"${guest[@]}" "${console[@]}" \
			"${open_counter[@]}" --step key:1 --step "shows:$one" --step "type:$counter" \
			--step 'type:before=$(counter); echo began-$(wc -w <<<"$before")' --step 'wait:^began-1' \
			--step 'type:systemctl restart beet-runtime' --step "hides:$fill" "${runtime_answers[@]}" --step "shows:$one" \
			--step 'type:systemctl kill -s KILL beet-runtime' --step "hides:$fill" "${runtime_answers[@]}" --step "shows:$one" \
			--step key:alt-right --step "shows:$tab" --step key:2 --step "shows:$two" \
			--step 'type:after=$(counter); echo held-$(wc -w <<<"$after")-$([ "$after" = "$before" ] && echo same)' --step 'wait:^held-1-same'

		# the runtime runs only as nothing else would, 45 keys being more than the kernel holds for whoever
		# reads them, and the first block's is among those it would forget
		expect "what is typed while the runtime has no time to answer is kept" 0 "step shows:$one" -- \
			"${guest[@]}" "${console[@]}" "${open_counter[@]}" \
			--step 'type:main=$(systemctl show -P MainPID beet-runtime); procs=/sys/fs/cgroup/system.slice/beet-runtime.service/cgroup.procs' \
			--step 'type:for turn in 1 2 3 4; do (echo $BASHPID >$procs; while :; do :; done) & done; chrt -i -p 0 $main; echo starved-$((40 + 2))' \
			--step 'wait:^starved-42' --step keys:aaaa1aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa \
			--step 'type:chrt -o -p 0 $main; kill $(jobs -p); echo fed-$((40 + 2))' --step 'wait:^fed-42' --step "shows:$one"

		# the one thing that ends it: its holder is back by itself, the runtime none the wiser
		expect "a program whose holder is killed is ended, and another is opened" 0 'step wait:.killed-1-0' -- \
			"${guest[@]}" "${console[@]}" --step "type:$restarts" \
			"${open_counter[@]}" --step key:1 --step "shows:$one" \
			--step 'type:systemctl kill -s KILL beet-holder; until [ $(restarts beet-holder) = 1 ] && systemctl is-active -q beet-holder; do sleep 1; done' \
			--step 'type:while pidof counter >/dev/null; do sleep 1; done; echo ended-$((40 + 2))' --step 'wait:^ended-42' \
			--step screenshot:holder-killed "${open_counter[@]}" --step key:2 --step "shows:$two" \
			--step 'type:echo killed-$(restarts beet-holder)-$(restarts beet-runtime)' --step 'wait:^killed-1-0'

		# the ceiling its environment declares, read of the kernel as its own cgroup has it
		ceiling='cat /sys/fs/cgroup$(cut -d: -f3 /proc/$(counter)/cgroup)/memory.max'
		expect "a program past its memory is ended alone" 0 'step wait:.ceiling-67108864' 'step wait:.ended-0-0' -- \
			"${guest[@]}" "${console[@]}" --step "type:$counter" --step "type:$restarts" \
			"${open_counter[@]}" --step key:1 --step "shows:$one" \
			--step "type:echo ceiling-\$($ceiling)" --step 'wait:^ceiling-67108864' \
			"${open_counter[@]}" --step key:m --step "type:$(logs 'killed by the OOM kille[r]' beet-holder)" --step 'wait:killed by the OOM killer' \
			--step screenshot:memory --step key:alt-left --step key:3 --step "shows:$three" \
			--step 'type:echo ended-$(restarts beet-holder)-$(restarts beet-runtime)' --step 'wait:^ended-0-0'

		# the program tries each way out itself, and the kernel says whose it is, its network, which is a
		# loopback of its own, and how the image is mounted
		holds='process=/proc/$(counter); echo sandbox-$(ls -ld $process | awk "{ print \$3 }")-$(grep -c : $process/net/dev)-$(awk "\$5 == \"/usr\" { print substr(\$6, 1, 2) }" $process/mountinfo)'
		expect "a program in a terminal is an unprivileged account's, with no device, network or data" 0 'step wait:.sandbox' -- \
			"${guest[@]}" "${console[@]}" "${open_counter[@]}" --step key:t --step "shows:$kept" \
			--step "type:$counter" --step "type:$holds" --step 'wait:^sandbox-beet-1-ro'

		if [ -n "$opens_shell" ]; then
			run_counter=(--step keys:/usr/libexec/beet/counter --step key:ret --step "shows:$waiting")
			# how many shells the runtime's account runs
			shells='shells() { grep -l "^Uid:.$(id -u beet)" $(pidof bash | sed "s#[0-9]*#/proc/&/status#g") 2>/dev/null | wc -l; }'
			expect "a shell in a terminal has its job stopped by Ctrl-C and is left" 0 'step wait:.left-0' -- \
				"${guest[@]}" "${console[@]}" --step "type:$shells" \
				--step key:alt-o --step key:tab --step key:ret --step "shows:$tab" "${run_counter[@]}" --step screenshot:shell \
				--step key:1 --step "shows:$one" --step key:ctrl-c --step "hides:$fill" \
				"${run_counter[@]}" --step key:2 --step "shows:$two" --step key:ctrl-c --step "hides:$fill" \
				--step 'type:echo open-$([ $(shells) -gt 0 ] && echo yes)' --step 'wait:^open-yes' --step keys:exit --step key:ret \
				--step 'type:while [ $(shells) -gt 0 ]; do sleep 1; done; echo left-$(shells)' --step 'wait:^left-0'

			# an editor's screen, printed as it was recorded into a terminal of beet's and into tmux, whose
			# account of it is `edited`. The shell's own files are written from the console, through its root,
			# where it alone may make them
			recordings=$repo/../beet/crates/beet_ui/src/render/charcell/terminal_emulator/fixtures
			mkdir -p "$repo/out/vm"
			cp "$recordings/nano.screens.json" "$repo/out/vm/"
			printed=$(python3 -I -c '
import json, sys
for line in list(open(sys.argv[1]))[1:]:
    _, kind, data = json.loads(line)
    if (kind, data) == ("m", "edited"):
        break
    sys.stdout.write(data)
' "$recordings/nano.cast" | base64 -w900)
			lay=(--step "type:$shells" --step key:alt-o --step key:tab --step key:ret --step "shows:$tab"
				--step 'type:while [ $(shells) = 0 ]; do sleep 1; done; own=$(for shell in $(pidof bash); do grep -q "^Uid:.$(id -u beet)" /proc/$shell/status && echo /proc/$shell/root/tmp; done | tail -1)'
				--step 'keys:touch /tmp/run /tmp/printed /tmp/lines' --step key:ret
				--step 'type:until [ -e $own/lines ]; do sleep 1; done; run() { cat >$own/run; }; echo ready-$((40 + 2))' --step 'wait:^ready-42')
			for part in $printed; do lay+=(--step "type:printf %s $part >>/run/printed"); done
			expect "a recorded editor's screen is drawn as another terminal had it" 0 '1920 cells match' -- \
				"${guest[@]}" "${console[@]}" "${lay[@]}" \
				--step 'type:base64 -d /run/printed >$own/printed; run <<<"cat /tmp/printed; touch /tmp/shown; sleep 1000"; echo laid-$((40 + 2))' \
				--step 'wait:^laid-42' --step 'keys:bash /tmp/run' --step key:ret \
				--step 'type:until [ -e $own/shown ]; do sleep 1; done; sleep 2; echo shown-$((40 + 2))' --step 'wait:^shown-42' \
				--step screenshot:recorded --step "cells:$repo/out/vm/nano.screens.json,edited,0,52,10,20"

			# what a terminal costs, as lines a board's own console answers the same: idle at a prompt, then
			# taking 60,000 lines as fast as it can. The bounds are a runtime that spins or keeps it all
			cost='cost() { local unit; for unit in beet-runtime beet-holder; do (cd /sys/fs/cgroup/system.slice/$unit.service; echo "diag $1 $unit cpu_ms $(($(awk "/^usage_usec/ { print \$2 }" cpu.stat) / 1000)) memory_kb $(($(cat memory.current) / 1024)) peak_kb $(($(cat memory.peak) / 1024))"); done; }'
			spent='spent() { awk "/^usage_usec/ { print int(\$2 / 1000) }" /sys/fs/cgroup/system.slice/beet-runtime.service/cpu.stat; }'
			expect "a terminal costs nothing while idle, and long output little" 0 'step wait:.costs-idle-kept' -- \
				"${guest[@]}" "${console[@]}" "${lay[@]}" --step "type:$cost" --step "type:$spent" \
				--step 'type:awk "BEGIN { while (i++ < 60000) print i, \"the quick brown beet jumps over the lazy borscht, bowl after bowl\" }" >$own/lines' \
				--step 'type:run <<<"began=\$EPOCHREALTIME; cat /tmp/lines; ended=\$EPOCHREALTIME; echo \$((\${ended/./} - \${began/./})) >/tmp/took"; sleep 5; echo laid-$((40 + 2))' \
				--step 'wait:^laid-42' --step 'type:cost idle; before=$(spent); sleep 30; idle=$(($(spent) - before)); cost idled; echo rested-$((40 + 2))' \
				--step 'wait:^rested-42' --step 'keys:bash /tmp/run' --step key:ret \
				--step 'type:until [ -s $own/took ]; do sleep 1; done; cost printed; echo "diag printed $(wc -c <$own/lines) bytes in_us $(cat $own/took)"' \
				--step 'type:peak=$(($(cat /sys/fs/cgroup/system.slice/beet-runtime.service/memory.peak) >> 20)); echo costs-$([ $idle -lt 3000 ] && echo idle)-$([ $peak -lt 192 ] && echo kept)' \
				--step 'wait:^costs-idle-kept' --step screenshot:printed
			grep -h '^ *[0-9.]*s diag ' "$tmp/out"
		fi
	elif [[ " ${BEET_GUEST_DEVICES:-} " == *" Screen "* ]]; then
		# the page's own colors: what a key opens, what the pointer opens and what it points at
		by_key=2060c0 by_pointer=c06020 pointed=20a060
		# a key pressed before there is a page to point at is nobody's
		open_by_key=(--step "shows:$pointed" --step key:tab --step key:ret --step "shows:$by_key")

		expect "a page on the guest's screen is worked by its keyboard and pointer" 0 \
			"BEET_READY $build" "step shows:$by_key" "step shows:$by_pointer" -- \
			"$repo/images/vm.sh" "$board" "$image" --step "hides:$by_key" "${open_by_key[@]}" \
			--step "hides:$by_pointer" --step "point:$pointed" --step click:left --step "shows:$by_pointer"

		expect "each press of a page's button is in the count its runtime answers" 0 'step wait:.count.:2' -- \
			"$repo/images/vm.sh" "$board" "$image" "${console[@]}" --step "type:$counted" --step "shows:$pointed" \
			--step key:tab --step key:tab --step key:tab --step key:ret --step 'type:counted com.example.screen.presses 1' --step 'wait:.count.:1' \
			--step key:ret --step 'type:counted com.example.screen.presses 2' --step 'wait:.count.:2' --step screenshot:counted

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

	# the kernel says so and boots what it unpacked. What else that upsets is the remount of a root left
	# busy, kept out of it, so the report alone refuses a boot that is whole by every other sign
	expect "a boot from a damaged root filesystem is no ready image" 3 \
		'diag unpacking_failures 1' "BEET_FAILED $build state=running runtime=$runtime unpacking_failures=1" -- \
		"$repo/images/vm.sh" "$board" "$image" --damaged-userspace --append systemd.mask=systemd-remount-fs.service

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
