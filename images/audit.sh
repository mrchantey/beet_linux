#!/bin/bash
# Audits an image: no login, no forwarding, a build marker, a runtime whose libraries it holds, and
# nothing in it that no layer declared.
#
# What an image adds is its inventory, one `<kind> <name>` a line: each Buildroot `package`, kernel
# `driver`, `unit` enabled, `account` and `setuid` file. Every line must be in an `additions.txt` of
# the image's layers, the shared userspace's, the board's or a fragment's, and every line of those in
# the image, so a declaration is what the image holds, no more and no less.
#
#   audit.sh <root>                             a finished root, run by Buildroot as it makes each
#                                               filesystem, writing inventory.txt to the build directory
#   audit.sh --compare <inventory> <layer>..    an inventory against other layers' declarations
#   audit.sh --self-test                        prove the audit refuses its forbidden variants
#
# Exit 1 naming each failure.
set -euo pipefail
repo=$(cd "$(dirname "$0")/.." && pwd)
export LC_ALL=C

# every rule the userspace at $1 breaks, one per line
audit_root() {
	local root=$1 dir lib
	{ grep -E '^[^:]+:[^!*x:][^:]*:' "$root/etc/shadow" || true; } | sed -E 's/^([^:]+):.*/a password on \1/'
	{ grep -E '^[^:]+::' "$root/etc/shadow" || true; } | sed -E 's/^([^:]+):.*/no password needed for \1/'
	find "$root" \( -name sshd -o -name dropbear -o -name telnetd \) ! -type d -printf 'a login server: %P\n'
	units "$root" | grep -E '(getty@|console-getty|container-getty@|debug-shell).*\.service$' | sed 's/^/a console login: /' || true
	for dir in etc/sysctl.conf etc/sysctl.d usr/lib/sysctl.d etc/systemd/network usr/lib/systemd/network; do
		[ -e "$root/$dir" ] || continue
		{ grep -rEis '^[^#;]*(ip_forward|forwarding|IPForward|IPv4Forwarding|IPMasquerade)[^=]*=[[:space:]]*(1|2|yes|true|ipv4|both)' \
			"$root/$dir" || true; } | sed "s#$root/#turns forwarding on: #"
	done
	grep -Eq '^BEET_BUILD=[0-9a-f]{12}$' "$root/etc/beet-build" || echo "no build marker"
	# the runtime was linked outside Buildroot, which checks what its own packages need
	if [ -f "$root/usr/bin/beet" ]; then
		readelf -d "$root/usr/bin/beet" | sed -n 's/.*(NEEDED).*\[\(.*\)\]/\1/p' | while read -r lib; do
			[ -e "$root/usr/lib/$lib" ] || echo "the runtime needs $lib, which no layer adds"
		done
	fi
}

# the units enabled in the userspace at $1
units() {
	find "$1/etc/systemd/system" "$1/usr/lib/systemd/system" \( -path '*.wants/*' -o -path '*.requires/*' \) -printf '%f\n' | sort -u
}

# the inventory of the userspace at $1, built in $2
inventory() {
	{
		cut -d, -f1 "$2/build/packages-file-list.txt" | sed 's/^/package /'
		{
			cat "$2/build/linux-custom/modules.builtin"
			find "$1/usr/lib/modules" -name '*.ko*' 2>/dev/null || true
		} | sed -E 's#.*/##; s/\.ko.*//; y/-/_/; s/^/driver /'
		units "$1" | sed 's/^/unit /'
		cut -d: -f1 "$1/etc/passwd" | sed 's/^/account /'
		find "$1" -type f -perm /6000 -printf 'setuid /%P\n'
	} | sort -u
}

# each difference of the inventory $1 from the additions the layers after it declare
compare() {
	local inventory=$1 layer
	shift
	local declared
	declared=$(for layer in "$@"; do
		[ ! -f "$repo/$layer/additions.txt" ] || grep -Ev '^(#|$)' "$repo/$layer/additions.txt" || true
	done | sort -u)
	comm -23 "$inventory" <(echo "$declared") | sed 's/^/undeclared /'
	comm -13 "$inventory" <(echo "$declared") | sed 's/^/declared but absent: /'
}

# exit 1 naming each of the failures $1
refuse() {
	[ -n "$1" ] || return 0
	sed 's/^/audit: /' <<<"$1" >&2
	exit 1
}

self_test() {
	local tmp missed=0
	tmp=$(mktemp -d)
	# shellcheck disable=SC2064 # the path as it is now
	trap "rm -rf '$tmp'" EXIT
	# a userspace holding only what the audit reads
	fresh() {
		rm -rf "$tmp/root"
		mkdir -p "$tmp/root"/{etc/{sysctl.d,systemd/system/getty.target.wants},usr/{bin,lib/systemd/system}}
		printf 'root:*::::::\nbeet:!:::::::\n' >"$tmp/root/etc/shadow"
		printf 'root:x:0:0::/root:/bin/sh\n' >"$tmp/root/etc/passwd"
		printf 'BEET_BOARD=virt\nBEET_BUILD=0123456789ab\n' >"$tmp/root/etc/beet-build"
	}
	# refuses <name> <expected failure>: the userspace as changed
	refuses() {
		if audit_root "$tmp/root" | grep -q -- "$2"; then
			echo "ok: refuses $1"
		else
			echo "MISSED: $1"
			missed=1
		fi
		fresh
	}
	fresh
	[ -z "$(audit_root "$tmp/root")" ] || { echo "MISSED: the variants' base does not pass"; missed=1; }
	sed -i 's/^root:[^:]*:/root::/' "$tmp/root/etc/shadow"
	refuses "a root login with no password" 'no password needed for root'
	sed -i 's/^root:[^:]*:/root:$6$salt$hash:/' "$tmp/root/etc/shadow"
	refuses "a root password" 'a password on root'
	touch "$tmp/root/usr/bin/dropbear"
	refuses "a login server" 'a login server: usr/bin/dropbear'
	ln -s /usr/lib/systemd/system/getty@.service "$tmp/root/etc/systemd/system/getty.target.wants/getty@tty1.service"
	refuses "a console login" 'a console login: getty@tty1.service'
	echo 'net.ipv4.ip_forward = 1' >"$tmp/root/etc/sysctl.d/90-router.conf"
	refuses "forwarding turned on" 'turns forwarding on: etc/sysctl.d/90-router.conf'
	echo 'BEET_BUILD=' >"$tmp/root/etc/beet-build"
	refuses "an unmarked build" 'no build marker'

	# the shared userspace's own additions pass, one more or one fewer does not
	{ grep -Ev '^(#|$)' "$repo/images/additions.txt"; } | sort -u >"$tmp/base"
	[ -z "$(compare "$tmp/base" images)" ] || { echo "MISSED: the declared additions do not pass"; missed=1; }
	{ cat "$tmp/base"; echo 'driver nf_nat'; } | sort >"$tmp/more"
	if [ "$(compare "$tmp/more" images)" = 'undeclared driver nf_nat' ]; then echo "ok: refuses an undeclared addition"; else
		echo "MISSED: an undeclared addition"
		missed=1
	fi
	grep -v '^account beet$' "$tmp/base" >"$tmp/fewer"
	if [ "$(compare "$tmp/fewer" images)" = 'declared but absent: account beet' ]; then echo "ok: refuses a declared addition the image lacks"; else
		echo "MISSED: a declared addition the image lacks"
		missed=1
	fi
	return "$missed"
}

case "${1:?usage: audit.sh <root> | --compare <inventory> <layer>.. | --self-test}" in
--self-test) self_test ;;
--compare)
	shift
	refuse "$(compare "$@")"
	;;
*)
	: "${BASE_DIR:?}" "${BEET_BOARD:?}"
	read -ra fragments <<<"${BEET_FRAGMENTS:-}"
	inventory "$1" "$BASE_DIR" >"$BASE_DIR/inventory.txt"
	refuse "$(
		audit_root "$1"
		compare "$BASE_DIR/inventory.txt" images "boards/$BEET_BOARD" "${fragments[@]/#/images/fragments/}"
	)"
	echo "audit: the userspace passes, $(wc -l <"$BASE_DIR/inventory.txt") additions declared"
	;;
esac
