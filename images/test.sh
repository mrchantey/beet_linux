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

# every fragment with something to declare is refused where it is not declared
for fragment in "${layers[@]}"; do
	[[ $fragment == images/fragments/* && -f $repo/$fragment/additions.txt ]] || continue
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
	# the emulated Pi's own, its firmware answering for no expander GPIO, eight of them, nor its
	# hardware for a power domain, one, which the display's HDMI, analog and 3D halves each fail without
	journal_errors=9
	[[ " $BEET_LAYERS " != *" images/fragments/vc4 "* ]] || journal_errors=12
	boot_diagnostics=('diag root ro' 'diag data tmpfs' 'diag forwarding 0' "diag journal_errors $journal_errors\$")
	;;
esac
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

# printed by a shell alone, since the console echoes what is typed as it was
expect "recovery opens a root shell on the board's console" 0 "BEET_READY $build" 'diag recovery active' 'step wait:recovered-0-42' -- \
	"$repo/images/vm.sh" "$board" "$image" --append "systemd.debug_shell=$BEET_CONSOLE" \
	--step 'type:echo recovered-$(id -u)-$((40 + 2))' --step 'wait:recovered-0-42'

case "$BEET_BOOT" in
QemuDirect)

	expect "a broken service is reported with its journal" 3 \
		'BEET_FAILED .*beet-smoke-broken.service' 'beet-smoke-broken.service: Main process exited' -- \
		"$repo/images/vm.sh" "$board" "$image" --append beet.smoke.break

	# prints the runtime's line matching $1 once it is logged, the match written so that
	# typing it is no match itself
	logs() {
		echo "until journalctl -b -u beet-runtime --no-pager -o cat | grep -m1 '$1'; do sleep 1; done"
	}

	# a kiosk's browser draws over what the guest shows by itself
	if [[ " $BEET_LAYERS " == *" images/fragments/kiosk "* ]]; then
		# the kiosk package's page before its press and after, and the plain error
		before=101820 after=206040 unanswered=601818
		# read back through the runtime's own records, whose answer ends no line
		count="wget -qO- 'http://127.0.0.1:8337/xrpc/org.beet.records.getRecord?collection=com.example.kiosk.presses&rkey=self'; echo"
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
			"$repo/images/vm.sh" "$board" "$image" --append "systemd.debug_shell=$BEET_CONSOLE" \
			--step "shows:$before" --step screenshot:kiosk --step key:ret --step "shows:$after" \
			--step "type:$count" --step 'wait:.count.:1' --step key:ret --step "shows:$before" \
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

		# unplugged as the kernel is told by hand, a browser that ended counted by its unit
		plug() { echo "type:for screen in /sys/class/drm/*/status; do echo $1 >\$screen; done"; }
		waits='until journalctl -u beet-kiosk --no-pager | grep -q "waiting for a scree[n]"; do sleep 1; done; sleep 5; echo waited-$(systemctl show -P NRestarts beet-kiosk)'
		expect "a kiosk started with no screen shows its page once one is plugged in" 0 \
			"BEET_READY $build" 'step wait:.waited-0' 'step wait:.restarts-0' -- \
			"$repo/images/vm.sh" "$board" "$image" --append "systemd.debug_shell=$BEET_CONSOLE" --step "shows:$before" \
			--step "$(plug off)" --step 'type:systemctl restart beet-kiosk' --step "type:$waits" --step 'wait:^waited-0' \
			--step "hides:$before" --step "$(plug detect)" --step "shows:$before" --step "type:$restarts" --step 'wait:^restarts-0'
	# a workspace opens two programs of others, each filling its terminal with a color of its own
	elif [[ " $BEET_LAYERS " == *" images/fragments/wayland "* ]]; then
		# each one's fill, and its blocks: a key was typed, by turns, it was given another size, and it
		# is kept to its sandbox. The two terminals mix the same 256 colors differently
		foot=005faf foot_typed=ffaf00 foot_sized=00d7ff foot_kept=5f00ff
		weston=00552a weston_typed=d500aa weston_sized=55d500 weston_kept=aa0000
		# the workspace's own fill. Its runtime answers, and so the guest is ready, before it is shown, and
		# a key pressed before then is heard by nobody
		workspace=17171b
		guest=("$repo/images/vm.sh" "$board" "$image" --step "shows:$workspace")
		open_foot=(--step key:alt-o --step key:ret --step "shows:$foot")
		open_weston=(--step key:alt-o --step key:tab --step key:ret --step "shows:$weston")
		shell=(--append "systemd.debug_shell=$BEET_CONSOLE")
		scopes='/sys/fs/cgroup/system.slice/beet-runtime.service/beet-env-*.scope'
		alive='echo restarted-$(systemctl show -P NRestarts beet-runtime)'

		# a key heard twice, or by both, would hide the block it shows
		expect "two programs open side by side, a key reaches the focused one alone, and one is resized and moved" 0 \
			"BEET_READY $build" "step beside:$weston,$foot" -- \
			"${guest[@]}" \
			"${open_foot[@]}" --step key:a --step "shows:$foot_typed" "${open_weston[@]}" --step "beside:$foot,$weston" \
			--step key:a --step "shows:$weston_typed" --step "shows:$foot_typed" --step screenshot:wayland \
			--step key:alt-left --step key:a --step "hides:$foot_typed" --step "shows:$weston_typed" \
			--step "hides:$foot_sized" --step key:shift-alt-right --step "shows:$foot_sized" --step "hides:$foot_typed" \
			--step key:ctrl-alt-right --step "above:$weston,$foot" --step key:ctrl-alt-right --step "beside:$weston,$foot"

		# the program tries each way out itself, and one holding memory without end is killed whole at the
		# ceiling its environment declares, the other going on
		expect "each program is kept to its sandbox, and one past its memory is ended alone" 0 \
			'step wait:.limits-67108864-1-67108864-1' "step hides:$weston" "step shows:$foot_typed" 'step wait:.restarted-0' -- \
			"${guest[@]}" "${shell[@]}" \
			"${open_foot[@]}" --step key:t --step "shows:$foot_kept" \
			"${open_weston[@]}" --step key:t --step "shows:$weston_kept" --step "shows:$foot_kept" \
			--step "type:echo limits\$(for scope in $scopes; do printf -- '-%s' \$(cat \$scope/memory.max \$scope/memory.oom.group); done)" \
			--step 'wait:^limits-67108864-1-67108864-1' \
			--step key:m --step "hides:$weston" --step "type:$(logs 'memory ceilin[g]')" --step 'wait:memory ceiling' \
			--step key:alt-left --step key:a --step "shows:$foot_typed" --step "type:$alive" --step 'wait:^restarted-0'

		# killed as a crash ends one, then opened again in its place
		expect "a program that crashes leaves the other worked and is opened again" 0 'step wait:.restarted-0' -- \
			"${guest[@]}" "${shell[@]}" \
			"${open_weston[@]}" "${open_foot[@]}" --step 'type:killall -9 foot' --step "hides:$foot" --step screenshot:crashed \
			--step key:alt-left --step key:a --step "shows:$weston_typed" \
			--step key:alt-right --step key:tab --step key:ret --step "shows:$foot" --step key:a --step "shows:$foot_typed" \
			--step key:shift-alt-w --step "hides:$foot" --step "shows:$weston_typed" \
			--step "type:$alive" --step 'wait:^restarted-0'

		expect "a program that does not start leaves the workspace as it was" 0 'step wait:.restarted-0' -- \
			"${guest[@]}" "${shell[@]}" \
			"${open_weston[@]}" --step 'type:mount --bind /bin/false /usr/bin/foot; echo broken-$((40 + 2))' --step 'wait:^broken-42' \
			--step key:alt-o --step key:ret --step "type:$(logs 'exited before it opene[d]')" --step 'wait:exited before it opened' \
			--step 'type:umount /usr/bin/foot; echo mended-$((40 + 2))' --step 'wait:^mended-42' \
			--step screenshot:unopened --step "shows:$weston" "${open_foot[@]}" --step key:a --step "shows:$foot_typed" \
			--step "type:$alive" --step 'wait:^restarted-0'

		# asked on the machine's own loopback, which is nobody the entry opens a program to
		expect "only what the entry declares is launched, and by the user at the screen alone" 0 \
			'step wait:.*undeclared-404' 'step wait:.*declared-403' -- \
			"${guest[@]}" "${shell[@]}" \
			--step "type:answered() { wget -SO- http://127.0.0.1:8337/\$1/launch 2>&1 | grep -oE '(HTTP/1.1|error:.*) [0-9]{3}' | grep -oE '[0-9]{3}' | head -1; }" \
			--step 'type:echo undeclared-$(answered bash)' --step 'wait:^undeclared-404' \
			--step 'type:echo declared-$(answered foot)' --step 'wait:^declared-403' --step "hides:$foot"

		# each opens another window at a key of its own: `weston-terminal` running what its first was given,
		# `foot` its account's shell, and the runtime's account has none. Given one, the same key starts it,
		# which proves that the key was heard
		counts='blocks() { grep -l terminal-blocks $(pidof bash | sed "s#[0-9]*#/proc/&/cmdline#g") | wc -l; }; shells() { local pid n=0; for pid in $(pidof bash sh); do ! grep -q "^Uid:.$(id -u beet)" /proc/$pid/status || grep -q terminal-blocks /proc/$pid/cmdline || n=$((n + 1)); done; echo $n; }'
		started='started() { journalctl -b -u beet-runtime | grep -c "no primary selection"; }'
		given='sed "/^beet:/s#/bin/false#/bin/bash#" /etc/passwd >/run/passwd; mount --bind /run/passwd /etc/passwd; echo given-$(grep -c "^beet:.*/bash" /etc/passwd)'
		expect "a program's own key for another window opens no shell, the account having none" 0 \
			'step wait:.weston-0' 'step wait:.foot-0' 'step wait:.opened-1' -- \
			"${guest[@]}" "${shell[@]}" --step "type:$counts" --step "type:$started" \
			"${open_weston[@]}" --step key:ctrl-shift-n \
			--step 'type:until [ $(blocks) = 2 ]; do sleep 1; done; echo weston-$(shells)' --step 'wait:^weston-0' \
			--step key:shift-alt-w --step "hides:$weston" \
			"${open_foot[@]}" --step key:ctrl-shift-n \
			--step 'type:until [ $(started) = 2 ] && [ $(pidof foot | wc -w) = 1 ]; do sleep 1; done; echo foot-$(shells)' --step 'wait:^foot-0' \
			--step key:shift-alt-w --step "hides:$foot" --step "type:$given" --step 'wait:^given-1' \
			"${open_foot[@]}" --step key:ctrl-shift-n \
			--step 'type:until [ $(shells) = 1 ]; do sleep 1; done; echo opened-$(shells)' --step 'wait:^opened-1'
	elif [[ " $BEET_LAYERS " == *" images/fragments/terminal "* ]]; then
		# what the counter draws: a band for the last of its keys pressed, or for none, which is its
		# own memory, so one started again shows none, and one once it is resized since
		none=404040 one=2060c0 two=20a060 three=c06020 resized=a02060
		# the tab of the pane its user is in
		tab=003ea8
		is_shell=
		[[ " $BEET_LAYERS " != *" images/fragments/shell "* ]] || is_shell=1
		# the menu's controls in order: what each opener starts, the page of keys, then each closed pane
		open_counter=(--step key:alt-o --step key:ret --step "shows:$none")
		menu=(--step key:alt-o ${is_shell:+--step key:tab} --step key:tab)
		runtime_answers=(--step 'type:/usr/libexec/beet/runtime-marker 120' --step "wait:^$build")
		shell=(--append "systemd.debug_shell=$BEET_CONSOLE")
		# the first counter's process, a moment's child of its own aside
		counter='counter() { pidof counter | tr " " "\n" | sort -n | head -1; }'

		expect "a program in a terminal is typed into, left for a page and found again still running" 0 \
			"BEET_READY $build" -- \
			"$repo/images/vm.sh" "$board" "$image" "${open_counter[@]}" --step key:1 --step "shows:$one" --step screenshot:terminal \
			--step key:alt-w --step "hides:$one" --step "hides:$tab" \
			"${menu[@]}" --step key:ret --step "shows:$tab" --step screenshot:keys --step "hides:$one" \
			"${menu[@]}" --step key:tab --step key:ret --step "shows:$one"

		# a key reaches the focused one alone, and what is resized is told so
		expect "two programs in terminals side by side are typed into apart, and one is resized" 0 \
			"BEET_READY $build" -- \
			"$repo/images/vm.sh" "$board" "$image" "${open_counter[@]}" --step key:1 --step "shows:$one" --step "hides:$resized" \
			"${open_counter[@]}" --step "shows:$resized" --step key:2 --step "beside:$one,$two" \
			--step key:alt-left --step key:3 --step "beside:$three,$two" --step "hides:$resized" \
			--step key:shift-alt-right --step "shows:$resized" --step screenshot:resized

		expect "a program goes on through its runtime stopping and being killed" 0 'step wait:.held-1-same' -- \
			"$repo/images/vm.sh" "$board" "$image" "${shell[@]}" \
			"${open_counter[@]}" --step key:1 --step "shows:$one" --step "type:$counter" \
			--step 'type:before=$(counter); echo began-$(wc -w <<<"$before")' --step 'wait:^began-1' \
			--step 'type:systemctl restart beet-runtime' --step "hides:$one" "${runtime_answers[@]}" --step "shows:$one" \
			--step 'type:systemctl kill -s KILL beet-runtime' --step "hides:$one" "${runtime_answers[@]}" --step "shows:$one" \
			--step key:alt-right --step "shows:$tab" --step key:2 --step "shows:$two" \
			--step 'type:after=$(counter); echo held-$(wc -w <<<"$after")-$([ "$after" = "$before" ] && echo same)' --step 'wait:^held-1-same'

		# read of the kernel rather than asked of the program: what it has of the machine, whose it is,
		# its network, which is a loopback of its own, how the image is mounted and its memory's ceiling
		sees='n=0; for path in dev/dri dev/input dev/fb0 dev/tty1 dev/vda run/seatd.sock run/beet data; do [ ! -e /proc/$(counter)/root/$path ] || { n=$((n + 1)); echo $path; }; done; echo sees-$n'
		holds='at=/proc/$(counter); echo sandbox-$(ls -ld $at | awk "{ print \$3 }")-$(grep -c : $at/net/dev)-$(awk "\$5 == \"/usr\" { print substr(\$6, 1, 2) }" $at/mountinfo)-$(cat /sys/fs/cgroup/system.slice/beet-holder.service/beet-env-*.scope/memory.max)'
		expect "a program in a terminal is an unprivileged account's, with no device, network or data" 0 \
			'step wait:.sees-0' 'step wait:.sandbox' -- \
			"$repo/images/vm.sh" "$board" "$image" "${shell[@]}" "${open_counter[@]}" --step "type:$counter" \
			--step 'type:[ -e /proc/$(counter)/root/usr/libexec/beet/counter ] && echo found-$((40 + 2))' --step 'wait:^found-42' \
			--step "type:$sees" --step 'wait:^sees-0' --step "type:$holds" --step 'wait:^sandbox-beet-1-ro-[0-9]+'

		if [ -n "$is_shell" ]; then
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
			# how many shells the runtime's account has
			shells='shells() { grep -l "^Uid:.$(id -u beet)" $(pidof bash | sed "s#[0-9]*#/proc/&/status#g") 2>/dev/null | wc -l; }'
			expect "a shell in a terminal has its job stopped by Ctrl-C and is left" 0 'step wait:.left-0' -- \
				"$repo/images/vm.sh" "$board" "$image" "${shell[@]}" \
				--step key:alt-o --step key:tab --step key:ret \
				--step "type:$shells" --step 'type:until [ $(shells) -gt 0 ]; do sleep 1; done; sleep 5; echo opened-$((40 + 2))' --step 'wait:^opened-42' \
				--step screenshot:shell "${run_counter[@]}" --step "shows:$none" --step key:1 --step "shows:$one" \
				--step key:ctrl-c --step "hides:$one" "${run_counter[@]}" --step "shows:$none" --step key:2 --step "shows:$two" \
				--step key:ctrl-c --step "hides:$two" "${leave[@]}" \
				--step 'type:while [ $(shells) -gt 0 ]; do sleep 1; done; echo left-$(shells)' --step 'wait:^left-0'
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
	# QEMU has none of the Pi's display, which to the kiosk is a screen not plugged in
	if [[ " $BEET_LAYERS " == *" images/fragments/kiosk "* ]]; then
		expect "the kiosk waits for a screen, its browser not started and failed" 0 'step wait:.waits-1-0-active' -- \
			"$repo/images/vm.sh" "$board" "$image" --append "systemd.debug_shell=$BEET_CONSOLE" \
			--step 'type:echo waits-$(journalctl -u beet-kiosk --no-pager | grep -c "waiting for a scree[n]")-$(systemctl show -P NRestarts beet-kiosk)-$(systemctl is-active beet-kiosk)' \
			--step 'wait:^waits-1-0-active'
	fi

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
	podman run --rm --userns=keep-id --user "$(id -u):$(id -g)" -e HOME=/tmp -e "BR2_DL_DIR=$repo/out/dl" \
		-v "$repo:$repo" -w "$objdir" "$container_image" make -s linux-dirclean >/dev/null
	expect "the kernel is compiled and the image assembled again" 0 "built $board" -- \
		"$repo/images/build.sh" "$board" "$image" image
	expect "both match the first build's hashes" 0 -- \
		test "$recorded" = "$(cat "$objdir/images.sha256")"
fi

echo "$failed failed"
[ "$failed" = 0 ]
