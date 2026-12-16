# Sourced by the image scripts: refuses a run without its pins, and names and
# builds the pinned container. Every pin comes from the board's declaration
# through `just cli <board>/build`, `vm` or `test`, never from a file here.

# exit 2 naming every pin the caller did not pass: require_pins NAME..
require_pins() {
	local missing=()
	for name in "$@"; do [ -n "${!name:-}" ] || missing+=("$name"); done
	if [ "${#missing[@]}" != 0 ]; then
		echo "refused: missing pins ${missing[*]}, run the script through its \`just cli <board>/build\`, \`vm\` or \`test\` route, which passes them from the board" >&2
		exit 2
	fi
}

require_pins CONTAINER_BASE DEBIAN_SNAPSHOT
# tagged by the hash of its definition and pins
container_image=localhost/beet-linux-build:$(
	{ cat "$repo/images/container/Containerfile"; printf '%s\n' "$CONTAINER_BASE" "$DEBIAN_SNAPSHOT"; } | sha256sum | cut -c1-12
)

ensure_container() {
	podman image exists "$container_image" || podman build -q \
		--build-arg "CONTAINER_BASE=$CONTAINER_BASE" --build-arg "DEBIAN_SNAPSHOT=$DEBIAN_SNAPSHOT" \
		-t "$container_image" -f "$repo/images/container/Containerfile" "$repo/images/container" >/dev/null
}
