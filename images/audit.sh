#!/bin/bash
# Audits an image: no login, no forwarding, a build marker, the runtime and package it declares with
# every library that runtime links, and nothing its inventory lists that no layer declared.
#
# The inventory is one `<kind> <name>` a line: each Buildroot `package`, kernel `driver`, `unit`
# enabled, `account`, `setuid` file, `library` the runtime links past the C library and `program` its
# package lets a person open, with what it is given. Every line must be in an `additions.txt` of the
# image's layers and every line of those in the image, but for a library, which a layer offers and
# the package's runtime links or does not by its features. It lists
# no file a layer's overlay holds and no kernel option that is not a driver: a layer's own `overlay/`
# and `linux.config` are where those are declared.
#
# The programs are read of the package's documents by beet's own readers as it is laid out
# (`PackageProgram`), so none is missed for how its launcher was written.
#
#   audit.sh <root>                             a finished root, run by Buildroot as it makes each
#                                               filesystem, writing inventory.txt to the build directory
#   audit.sh --compare <inventory> <layer>..    an inventory against other layers' declarations
#   audit.sh --self-test                        prove the audit refuses its forbidden variants
#
# Exit 1 naming each failure.
set -euo pipefail
# a command that fails inside `$(..)` fails the audit, never leaves it with nothing to refuse
shopt -s inherit_errexit
repo=$(cd "$(dirname "$0")/.." && pwd)
. "$repo/images/refuse.sh"
export LC_ALL=C

# where systemd finds the generator that opens a login on every serial console, and where the shared
# userspace masks it
getty_generator=systemd/system-generators/systemd-getty-generator

# every rule the userspace at $1 breaks, one per line
audit_root() {
	local root=$1 dir file lib libraries
	if [ -f "$root/etc/shadow" ]; then
		{ grep -E '^[^:]+:[^!*x:][^:]*:' "$root/etc/shadow" || true; } | sed -E 's/^([^:]+):.*/a password on \1/'
		{ grep -E '^[^:]+::' "$root/etc/shadow" || true; } | sed -E 's/^([^:]+):.*/no password needed for \1/'
	else
		echo "no etc/shadow, which says no account has a password"
	fi
	find "$root" \( -name sshd -o -name dropbear -o -name telnetd \) ! -type d -printf 'a login server: %P\n'
	{ units "$root" | grep -E '(getty@|console-getty|container-getty@|debug-shell).*\.service$' || true; } | sed 's/^/a console login: /'
	[ ! -e "$root/usr/lib/$getty_generator" ] || [ "$(readlink "$root/etc/$getty_generator" || true)" = /dev/null ] ||
		echo "a console login: etc/$getty_generator does not mask the one that opens it"
	for dir in etc/sysctl.conf etc/sysctl.d usr/lib/sysctl.d etc/systemd/network usr/lib/systemd/network; do
		[ -e "$root/$dir" ] || continue
		{ grep -rEis '^[^#;]*(ip_forward|forwarding|IPForward|IPv4Forwarding|IPMasquerade)[^=]*=[[:space:]]*(1|2|yes|true|ipv4|both)' \
			"$root/$dir" || true; } | sed "s#$root/#turns forwarding on: #"
	done
	grep -Eqs '^BEET_BUILD=[0-9a-f]{12}$' "$root/etc/beet-build" || echo "no build marker"
	for file in usr/bin/beet usr/share/beet/package; do
		if [ -n "${BEET_IMAGE_PACKAGE:-}" ]; then
			[ -e "$root/$file" ] || echo "no $file, the image declaring a package"
		else
			[ ! -e "$root/$file" ] || echo "$file, the image declaring no package"
		fi
	done
	# the runtime was linked outside Buildroot, which checks what its own packages need
	if [ -f "$root/usr/bin/beet" ]; then
		if libraries=$(libraries "$root/usr/bin/beet"); then
			for lib in $libraries; do
				[ -e "$root/usr/lib/$lib" ] || echo "the runtime needs $lib, which no layer adds"
			done
		else
			echo "usr/bin/beet, whose libraries cannot be read"
		fi
	fi
}

# each path a program listed in $2 is opened by or given, which the userspace at $1 lacks
absent() {
	local path
	# one of the kernel's own is in no image
	{ tr ' =' '\n\n' <"$2" | grep '^/' || true; } | { grep -v '^/dev/' || true; } | sort -u | while read -r path; do
		[ -e "$1$path" ] || [ -L "$1$path" ] || echo "the package opens $path, which no layer adds"
	done
}

# the libraries the program $1 links
libraries() {
	local dynamic
	dynamic=$(readelf -d "$1" 2>/dev/null) || return
	sed -n 's/.*(NEEDED).*\[\(.*\)\]/\1/p' <<<"$dynamic"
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
			[ ! -d "$1/usr/lib/modules" ] || find "$1/usr/lib/modules" -name '*.ko*'
		} | sed -E 's#.*/##; s/\.ko.*//; y/-/_/; s/^/driver /'
		units "$1" | sed 's/^/unit /'
		cut -d: -f1 "$1/etc/passwd" | sed 's/^/account /'
		find "$1" -type f -perm /6000 -printf 'setuid /%P\n'
		if [ -f "$1/usr/bin/beet" ]; then
			libraries "$1/usr/bin/beet" | sed -E '/^(libc|libm|ld-linux-aarch64)\.so/d; s/^/library /'
		fi
		# a package laid out with no list of them fails the audit here
		[ ! -e "$1/usr/share/beet/package" ] || sed 's/^/program /' "$2/programs.txt"
	} | sort -u
}

# each difference of the inventory $1 from the additions the layers after it declare
compare() {
	local inventory=$1 layer declared
	shift
	[ -s "$inventory" ] || { echo "no inventory $inventory"; return; }
	for layer in "$@"; do
		[ -d "$repo/$layer" ] || echo "no layer $layer"
	done
	declared=$(for layer in "$@"; do
		[ ! -f "$repo/$layer/additions.txt" ] || sed -E '/^(#|$)/d' "$repo/$layer/additions.txt"
	done | sort -u)
	comm -23 "$inventory" - <<<"$declared" | sed 's/^/undeclared /'
	comm -13 "$inventory" - <<<"$declared" | sed '/^library /d; s/^/declared but absent: /'
}

self_test() {
	local tmp BEET_IMAGE_PACKAGE=
	tmp=$(mktemp -d)
	# shellcheck disable=SC2064 # the path as it is now
	trap "rm -rf '$tmp'" EXIT
	local root=$tmp/root
	# a userspace holding only what the audit reads, changed by the command given
	variant() {
		rm -rf "$root"
		mkdir -p "$root"/{etc/{sysctl.d,systemd/{system/getty.target.wants,system-generators}},usr/{bin,lib/systemd/{system,system-generators}}}
		printf 'root:*::::::\nbeet:!:::::::\n' >"$root/etc/shadow"
		printf 'BEET_BOARD=virt\nBEET_BUILD=0123456789ab\n' >"$root/etc/beet-build"
		touch "$root/usr/lib/$getty_generator"
		ln -s /dev/null "$root/etc/$getty_generator"
		BEET_IMAGE_PACKAGE=
		"$@"
	}
	# with a package, its runtime the program $1
	packaged() {
		BEET_IMAGE_PACKAGE=images/packages/base
		mkdir -p "$root/usr/share/beet/package"
		cp "$1" "$root/usr/bin/beet"
	}
	variant true
	passes "a userspace that breaks no rule" audit_root "$root"
	variant sed -i 's/^root:[^:]*:/root::/' "$root/etc/shadow"
	refuses "a root login with no password" 'no password needed for root' audit_root "$root"
	variant sed -i 's/^root:[^:]*:/root:$6$salt$hash:/' "$root/etc/shadow"
	refuses "a root password" 'a password on root' audit_root "$root"
	variant rm "$root/etc/shadow"
	refuses "accounts whose passwords cannot be read" 'no etc/shadow' audit_root "$root"
	variant touch "$root/usr/bin/dropbear"
	refuses "a login server" 'a login server: usr/bin/dropbear' audit_root "$root"
	variant ln -s /usr/lib/systemd/system/getty@.service "$root/etc/systemd/system/getty.target.wants/getty@tty1.service"
	refuses "a console login" 'a console login: getty@tty1.service' audit_root "$root"
	variant rm "$root/etc/$getty_generator"
	refuses "a login systemd opens on a serial console" 'a console login: .* does not mask' audit_root "$root"
	variant sh -c "echo 'net.ipv4.ip_forward = 1' >'$root/etc/sysctl.d/90-router.conf'"
	refuses "forwarding turned on" 'turns forwarding on: etc/sysctl.d/90-router.conf' audit_root "$root"
	variant sed -i 's/^BEET_BUILD=.*/BEET_BUILD=/' "$root/etc/beet-build"
	refuses "an unmarked build" 'no build marker' audit_root "$root"
	variant packaged "$(command -v bash)"
	refuses "a runtime whose library no layer adds" 'the runtime needs libc.so.6' audit_root "$root"
	variant packaged "$0"
	refuses "a runtime whose libraries cannot be read" 'libraries cannot be read' audit_root "$root"
	variant packaged "$0"
	rm "$root/usr/bin/beet"
	refuses "a declared package with no runtime" 'no usr/bin/beet' audit_root "$root"
	variant packaged "$0"
	rm -r "$root/usr/share/beet/package"
	refuses "a declared package the image lacks" 'no usr/share/beet/package' audit_root "$root"

	# the shared userspace's own additions pass, one more, one fewer or none does not
	sed -E '/^(#|$)/d' "$repo/images/additions.txt" | sort -u >"$tmp/base"
	passes "the declared additions" compare "$tmp/base" images
	{ cat "$tmp/base"; echo 'driver nf_nat'; } | sort >"$tmp/more"
	refuses "an undeclared addition" '^undeclared driver nf_nat$' compare "$tmp/more" images
	sed '/^account beet$/d' "$tmp/base" >"$tmp/fewer"
	refuses "a declared addition the image lacks" '^declared but absent: account beet$' compare "$tmp/fewer" images
	offering() {
		local repo=$tmp
		mkdir "$tmp/layer"
		printf 'account beet\nlibrary libseat.so.1\n' >"$tmp/layer/additions.txt"
		echo 'account beet' >"$tmp/offered"
		compare "$tmp/offered" layer
	}
	passes "a library offered to a runtime that links none" offering
	refuses "an image with no inventory" 'no inventory' compare "$tmp/none" images
	refuses "a layer that does not exist" 'no layer boards/none' compare "$tmp/base" images boards/none

	# a program its package opens is one a layer declares, by all it is given
	opening() { { cat "$tmp/base"; echo "program $1"; } | sort >"$tmp/opens"; }
	opening /usr/bin/bash
	refuses "a shell no layer declares" '^undeclared program /usr/bin/bash$' compare "$tmp/opens" images
	mkdir "$tmp/terminal"
	echo 'program foot /usr/bin/top' >"$tmp/terminal/additions.txt"
	given() { local repo=$tmp; mkdir -p "$tmp/images"; cp "$tmp/base" "$tmp/images/additions.txt"; compare "$tmp/opens" images terminal; }
	opening 'foot /usr/bin/top'
	passes "a program a layer declares" given
	variant touch "$root/usr/bin/top"
	printf 'foot --config=/dev/null --shell=/usr/bin/top\n' >"$tmp/programs"
	passes "a program the image has" absent "$root" "$tmp/programs"
	rm "$root/usr/bin/top"
	refuses "a program the image lacks" 'the package opens /usr/bin/top' absent "$root" "$tmp/programs"
	opening 'foot /usr/bin/bash'
	refuses "a program declared, given a shell to run" '^undeclared program foot /usr/bin/bash$' given
	[ "$missed" = 0 ]
}

case "${1:?usage: audit.sh <root> | --compare <inventory> <layer>.. | --self-test}" in
--self-test) self_test ;;
--compare)
	shift
	failures=$(compare "$@")
	refuse "$failures"
	;;
*)
	: "${BASE_DIR:?}" "${BEET_LAYERS:?}"
	read -ra layers <<<"$BEET_LAYERS"
	inventory "$1" "$BASE_DIR" >"$BASE_DIR/inventory.next"
	failures=$(
		audit_root "$1"
		[ ! -e "$1/usr/share/beet/package" ] || absent "$1" "$BASE_DIR/programs.txt"
		compare "$BASE_DIR/inventory.next" "${layers[@]}"
	)
	refuse "$failures"
	mv "$BASE_DIR/inventory.next" "$BASE_DIR/inventory.txt"
	echo "audit: the userspace passes, $(wc -l <"$BASE_DIR/inventory.txt") additions declared"
	;;
esac
