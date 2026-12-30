# Sourced by each script that builds or proves something rootless: refuses a run without its pins,
# and names and builds the container pinned by them. Every pin comes from a declaration through its
# `just cli` route, never from a file here.

# Ctrl+C ends the script where a command it runs would only end itself, and a script carry on
trap 'exit 130' INT
# file 3 closes as this script ends, however it does, even killed: only `tail` holds its other end
exec 3< <(exec tail --pid=$$ --sleep-interval=0.2 -f /dev/null 2>/dev/null)
# a container run, which ends with its command or with this script, and is then removed:
# - `first_process.sh` sees either end, handed file 3
# - its output is this script's alone: podman otherwise copies every line to the system journal, and a
#   guest's console pushes out what the machine logged before it
container_run=(podman run --rm --log-driver=none --label=beet_linux --preserve-fds=1
	-v "$repo/images/first_process.sh:/first_process.sh:ro" --entrypoint=/first_process.sh)
# its processes stay in the caller's cgroup, where podman gives them one of their own, outside the
# caller's memory limit. runc cannot
case $(podman info --format '{{.Host.OCIRuntime.Name}}') in
crun | crun-vm | krun) container_run+=(--cgroups=disabled) ;;
*) echo "note: podman runs containers without crun here, so they may escape this script's memory limit" >&2 ;;
esac
# the same as the user, so what it writes is theirs
container_run_as_user=("${container_run[@]}" --userns=keep-id --user "$(id -u):$(id -g)" -e HOME=/tmp)

# exit 2 naming every pin the caller did not pass: require_pins NAME..
require_pins() {
	local pin missing=()
	for pin in "$@"; do [ -n "${!pin:-}" ] || missing+=("$pin"); done
	if [ "${#missing[@]}" != 0 ]; then
		echo "refused: missing pins ${missing[*]}, run the script through its \`just cli\` route, which passes them from their declaration" >&2
		exit 2
	fi
}

# names the container of a folder holding a Containerfile and what it copies, given each of its pins,
# in `$container_image`: pin_container <name> <folder> <stage, or nothing> PIN..
pin_container() {
	local pin name=$1
	container_folder=$2 container_stage=$3
	shift 3
	container_pins=("$@")
	require_pins "$@"
	# tagged by the hash of its definition and pins
	container_image=localhost/beet-linux-$name:$(
		{
			find "$container_folder" -type f -print0 | LC_ALL=C sort -z | xargs -0 cat
			for pin in "$@"; do printf '%s\n' "${!pin}"; done
		} | sha256sum | cut -c1-12
	)
}

# the container of every image
pin_image_container() { pin_container build "$repo/images/container" "" CONTAINER_BASE DEBIAN_SNAPSHOT; }

# removes each container run here that podman still lists as running once it and its monitor are gone,
# ie killed together with the cgroup of its caller, where nothing was left to remove it
remove_ended_containers() {
	local id container monitor
	podman ps -q --no-trunc --filter label=beet_linux --filter status=running |
		xargs -r podman inspect --format '{{.Id}} {{.State.Pid}} {{.State.ConmonPid}}' 2>/dev/null |
		while read -r id container monitor; do
			[ -d "/proc/$container" ] || [ -d "/proc/$monitor" ] || podman rm -f "$id" >/dev/null 2>&1
		done || true # one that ends meanwhile is no fault of this script's
}

# podman build, which ends with this script. Ended itself it leaves its step running and the container of
# that behind, so the step is what is ended, podman failing by that and removing what it made
build_container() {
	local build watcher
	# neither hears the terminal's Ctrl+C
	setsid podman build "$@" >&2 &
	build=$!
	{
		trap '' INT
		cat
		while kill -0 "$build"; do
			pgrep -d, -P "$build" | xargs -r pkill -KILL -P
			sleep 0.2
		done
	} <&3 >/dev/null 2>&1 &
	watcher=$!
	wait "$build" || { kill "$watcher"; return 1; }
	kill "$watcher"
}

# builds the container named last, unless it is
ensure_container() {
	remove_ended_containers
	local pin options=(-t "$container_image" -f "$container_folder/Containerfile")
	for pin in "${container_pins[@]}"; do options+=(--build-arg "$pin=${!pin}"); done
	[ -z "$container_stage" ] || options+=(--target "$container_stage")
	podman image exists "$container_image" || build_container "${options[@]}" "$container_folder"
}
