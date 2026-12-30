#!/bin/bash
# Proves that a container ends with the script that ran it by `images/container.sh`, whatever ends
# that, and that podman lists nothing of it after. The first case of `images/test.sh`, which passes the
# container's pins.
#
# exit 1: a case failed, 2: a missing pin
set -uo pipefail
repo=$(cd "$(dirname "$0")/.." && pwd)
. "$repo/images/container.sh" 2>/dev/null
pin_image_container
ensure_container
# each run in a process group of its own, which a terminal would send Ctrl+C to
set -m
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
failed=0

# what a script that builds something does: runs one container alone or in a pipeline, or builds one,
# then goes on
cat >"$tmp/script.sh" <<-'SCRIPT'
	set -uo pipefail
	repo=$1 name=$2 shape=$3 span=$4
	. "$repo/images/container.sh"
	pin_image_container
	run=("${container_run_as_user[@]}" --network none --name "$name" -v "$(dirname "$0"):/work" "$container_image"
		sh -c "echo started | tee /work/started; sleep $span; touch /work/finished")
	case $shape in
	alone) "${run[@]}" ;;
	piped) written=$("${run[@]}" | cat) ;;
	built)
		podman tag "$container_image" "localhost/$name"
		printf 'ARG BASE\nFROM ${BASE}\nRUN echo started; sleep %s\n' "$span" >"$(dirname "$0")/Containerfile"
		BASE=localhost/$name
		pin_container test "$(dirname "$0")" "" BASE
		ensure_container
		;;
	esac
	touch "$(dirname "$0")/went-on"
SCRIPT

# within <seconds> <command..>: waits for the command to succeed
within() {
	local ends=$((SECONDS + $1))
	shift
	until "$@"; do
		[ "$SECONDS" -lt "$ends" ] || return 1
		sleep 0.1
	done
}
gone() { ! kill -0 "$1" 2>/dev/null; }
# the container of a build's step too, which podman names by the image it is built from
unlisted() {
	local names
	# podman fails where one goes as it lists it, which is no answer
	names=$(podman ps -a --external --format '{{.Names}}' 2>/dev/null) && ! grep -q "^$1" <<<"$names"
}
started() { [ -f "$tmp/started" ] || grep -q '^started$' "$tmp/log"; }
started_or_gone() { started || gone "$1"; }

# ends <case> <alone|piped|built> <command..>: the command, given the script's process and the container's
# own and its monitor's, ends the script, and with it the container
ends() {
	local case=$1 shape=$2 name=beet-linux-test-$$-$RANDOM span=20.$RANDOM script container monitor fault=
	shift 2
	rm -f "$tmp"/{started,finished,went-on}
	bash "$tmp/script.sh" "$repo" "$name" "$shape" "$span" >"$tmp/log" 2>&1 &
	script=$!
	within 60 started_or_gone "$script"
	if ! started; then
		fault="it never started"
	else
		case $shape in
		built) container=$(pgrep -xf "sleep $span") monitor= ;;
		*) read -r container monitor < <(podman inspect --format '{{.State.Pid}} {{.State.ConmonPid}}' "$name") ;;
		esac
		"$@" "$script" "$container" "$monitor"
		wait "$script" 2>/dev/null
		if ! within 10 gone "$container"; then
			fault="it runs on"
		elif ! within 10 unlisted "$name"; then
			fault="podman still lists it"
		elif [ -f "$tmp/finished" ]; then
			fault="its command finished"
		elif [ -f "$tmp/went-on" ]; then
			fault="its script went on"
		fi
	fi
	if [ -z "$fault" ]; then
		echo "ok   $case"
	else
		echo "FAIL $case: $fault"
		sed 's/^/     /' "$tmp/log"
		failed=1
		kill -KILL -- "-$script" 2>/dev/null
		pkill -KILL -xf "sleep $span"
		wait "$script" 2>/dev/null
		podman ps -a --external --format '{{.Names}}' | grep "^$name" | xargs -r podman rm -f -t 0 >/dev/null 2>&1
	fi
	[ "$shape" != built ] || podman rmi "localhost/$name" >/dev/null
}

ctrl_c() { kill -INT -- "-$1"; }
asked() { kill -TERM "$1"; }
killed() { kill -KILL "$1"; }
# as a cgroup is, with all it holds, which the next script to run a container clears up after
killed_with_all() {
	kill -KILL -- "$3" "$2" "-$1"
	within 10 gone "$2"
	remove_ended_containers
}

for shape in alone piped built; do
	ends "Ctrl+C, $shape" "$shape" ctrl_c
	ends "the script asked to end, $shape" "$shape" asked
	ends "the script killed, $shape" "$shape" killed
done
ends "the script killed with all it started" alone killed_with_all
exit "$failed"
