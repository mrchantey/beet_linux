# What a guest with a screen is watched by, sourced on its console.

# within <seconds> <command..>: until the command passes
within() {
	local try=$(($1 * 2))
	shift
	until "$@" >/dev/null 2>&1; do
		try=$((try - 1))
		[ "$try" -gt 0 ] || return 1
		sleep 0.5
	done
}
# without <command..>: passes where the command fails
without() { ! "$@"; }
# picture <name>: what is on the screen, kept under that name
picture() { sudo python3 /mnt/picture.py "$1"; }
