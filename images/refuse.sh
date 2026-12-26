# Sourced by every audit, an image's and a board's own: how one refuses a build, and proves that it
# refuses each forbidden variant.

# exit 1 naming each of the failures $1, one per line
refuse() {
	[ -n "$1" ] || return 0
	sed 's/^/audit: /' <<<"$1" >&2
	exit 1
}

# how many forbidden variants an audit let through
missed=0

# refuses <name> <expected failure> <audit command..>: the command names the failure
refuses() {
	local name=$1 expected=$2 failures
	shift 2
	failures=$("$@") || true
	if grep -q -- "$expected" <<<"$failures"; then
		echo "ok: refuses $name"
	else
		echo "MISSED: $name"
		missed=$((missed + 1))
	fi
}

# passes <name> <audit command..>: the command names no failure
passes() {
	local name=$1 failures
	shift
	if failures=$("$@") && [ -z "$failures" ]; then
		echo "ok: passes $name"
	else
		echo "MISSED: $name is refused: $failures"
		missed=$((missed + 1))
	fi
}
