# Sourced by each script that builds or proves something rootless: refuses a run without its pins,
# and names and builds the container pinned by them. Every pin comes from a declaration through its
# `just cli` route, never from a file here.

# a container run, removed once it ends, its output this script's alone: podman otherwise copies every
# line to the system journal, and a guest's console pushes out what the machine logged before it
container_run=(podman run --rm --log-driver=none)
# its processes stay in the caller's cgroup, where podman gives them one of their own, outside the
# caller's memory limit and still running once the caller's cgroup is stopped. runc cannot
case $(podman info --format '{{.Host.OCIRuntime.Name}}') in
crun | crun-vm | krun) container_run+=(--cgroups=disabled) ;;
*) echo "note: podman runs containers without crun here, so they may escape this script's memory limit and outlive it" >&2 ;;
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

# builds the container named last, unless it is
ensure_container() {
	local pin options=(-t "$container_image" -f "$container_folder/Containerfile")
	for pin in "${container_pins[@]}"; do options+=(--build-arg "$pin=${!pin}"); done
	[ -z "$container_stage" ] || options+=(--target "$container_stage")
	podman image exists "$container_image" || podman build "${options[@]}" "$container_folder" >&2
}
