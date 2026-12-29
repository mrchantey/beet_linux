# Sourced by each script that builds or proves something rootless: refuses a run without its pins,
# and names and builds the container pinned by them. Every pin comes from a declaration through its
# `just cli` route, never from a file here.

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
