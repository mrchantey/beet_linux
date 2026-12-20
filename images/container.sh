# Sourced by the image scripts and the kiosk's build: refuses a run without its
# pins, and names and builds the pinned container, `$containerfile` if the
# caller sets it, else the images'. Every pin comes from a declaration through
# its `just cli` route, never from a file here.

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
containerfile=${containerfile:-$repo/images/container/Containerfile}
# tagged by the hash of its definition and pins
container_image=localhost/beet-linux-build:$(
	{ cat "$containerfile"; printf '%s\n' "$CONTAINER_BASE" "$DEBIAN_SNAPSHOT"; } | sha256sum | cut -c1-12
)

ensure_container() {
	podman image exists "$container_image" || podman build -q \
		--build-arg "CONTAINER_BASE=$CONTAINER_BASE" --build-arg "DEBIAN_SNAPSHOT=$DEBIAN_SNAPSHOT" \
		-t "$container_image" -f "$containerfile" "$(dirname "$containerfile")" >/dev/null
}
