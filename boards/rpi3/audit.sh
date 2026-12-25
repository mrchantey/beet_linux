#!/bin/bash
# Audits everything the Pi's RAM boot is assembled from, refusing anything that
# could forward for the Pi, reach its card, open a second network or offer a
# login: the kernel config, the device tree and the userspace. Run inside the
# build container by post-image.sh before a build can be served, and by
# `just cli rpi3/test` with --self-test.
#
#   audit.sh <objdir>              audit the build
#   audit.sh <objdir> --self-test  also prove each audit refuses its forbidden variants
#
# Exit 1 naming each failure.
set -euo pipefail
objdir=${1:?usage: audit.sh <objdir> [--self-test]}
config=$objdir/build/linux-custom/.config
dtb=$objdir/images/bcm2837-rpi-3-b.dtb
target=$objdir/target

# CONFIG_ symbols, as extended regexes, set neither built in nor as a module
forbidden='BRIDGE NETFILTER NF_NAT IP_MROUTE IP_ADVANCED_ROUTER NET_IPIP NET_IPGRE IPV6_SIT IPV6_TUNNEL TUN MACVLAN IPVLAN VETH
	WIRELESS CFG80211 WLAN BT MMC MTD SCSI ATA BLK_DEV_NVME USB_STORAGE'
# symbols built in, without which the Pi never answers
required='ARCH_BCM2835 BLK_DEV_INITRD RD_GZIP DEVTMPFS RASPBERRYPI_FIRMWARE RASPBERRYPI_POWER BCM2835_WDT
	SERIAL_8250_BCM2835AUX SERIAL_8250_CONSOLE USB_DWC2 USB_NET_SMSC95XX IP_PNP'

# every failure in the kernel config $1, one per line
audit_config() {
	local symbol
	for symbol in $forbidden; do
		{ grep -E "^CONFIG_$symbol=[ym]" "$1" || true; } | sed 's/^/forbidden /'
	done
	for symbol in $required; do
		grep -qx "CONFIG_$symbol=y" "$1" || echo "missing CONFIG_$symbol=y"
	done
	grep -qx 'CONFIG_NETCONSOLE=m' "$1" || echo "missing CONFIG_NETCONSOLE=m, whose loading replays the boot log"
}

# every failure in the device tree $1
audit_tree() {
	[ "$(fdtget -t s "$1" / model 2>/dev/null)" = "Raspberry Pi 3 Model B" ] || echo "the device tree is not a Pi 3 Model B's"
	local name
	for name in serial-number bootargs; do
		! fdtget "$1" / "$name" >/dev/null 2>&1 && ! fdtget "$1" /chosen "$name" >/dev/null 2>&1 ||
			echo "the device tree has $name"
	done
}

# every failure in the userspace at $1
audit_target() {
	local root=$1 dir
	for dir in etc/sysctl.conf etc/sysctl.d usr/lib/sysctl.d etc/systemd/network usr/lib/systemd/network; do
		[ -e "$root/$dir" ] || continue
		{ grep -rEis '^[^#;]*(ip_forward|forwarding|IPForward|IPv4Forwarding|IPMasquerade)[^=]*=[[:space:]]*(1|2|yes|true|ipv4|both)' \
			"$root/$dir" || true; } | sed "s#$root/#turns forwarding on: #"
	done
	{ grep -E '^[^:]+:[^!*x:][^:]*:' "$root/etc/shadow" || true; } | sed -E 's/^([^:]+):.*/a password on \1/'
	{ grep -E '^[^:]+::' "$root/etc/shadow" || true; } | sed -E 's/^([^:]+):.*/no password needed for \1/'
	{ find "$root" \( -name sshd -o -name dropbear -o -name telnetd \) -type f || true; } | sed "s#$root/#a login server: #"
	{ find "$root/etc/systemd/system" "$root/usr/lib/systemd/system" -path '*.wants/*getty@*' || true; } |
		sed "s#$root/#a console login: #"
	grep -Eq '^tmpfs /data tmpfs ' "$root/etc/fstab" || echo "/data is not in RAM"
	grep -Eq '^BEET_BUILD=[0-9a-f]{12}$' "$root/etc/beet-build" || echo "no build marker"
}

failures=$(audit_config "$config"; audit_tree "$dtb"; audit_target "$target")
if [ -n "$failures" ]; then
	sed 's/^/audit: /' <<<"$failures" >&2
	exit 1
fi
echo "audit: the kernel config, device tree and userspace pass"
[ "${2:-}" = --self-test ] || exit 0

# --- each audit refuses its forbidden variants

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
missed=0
# refuses <name> <expected failure> <audit> <path>
refuses() {
	if "$3" "$4" | grep -q -- "$2"; then
		echo "ok: refuses $1"
	else
		echo "MISSED: $1"
		missed=1
	fi
}
# a config with one more line
config_with() {
	{ cat "$config"; echo "$1"; } >"$tmp/config"
}
config_with CONFIG_NF_NAT=m
refuses "a NAT module" 'forbidden CONFIG_NF_NAT=m' audit_config "$tmp/config"
config_with CONFIG_BRIDGE=y
refuses "a bridge" 'forbidden CONFIG_BRIDGE=y' audit_config "$tmp/config"
config_with CONFIG_IPV6_SIT=y
refuses "a tunnel" 'forbidden CONFIG_IPV6_SIT=y' audit_config "$tmp/config"
config_with CONFIG_MMC=y
refuses "a card driver" 'forbidden CONFIG_MMC=y' audit_config "$tmp/config"
grep -v '^CONFIG_BCM2835_WDT=' "$config" >"$tmp/config"
refuses "a kernel with no watchdog" 'missing CONFIG_BCM2835_WDT' audit_config "$tmp/config"

cp "$dtb" "$tmp/tree.dtb"
fdtput -p -t s "$tmp/tree.dtb" /chosen bootargs "init=/bin/sh"
refuses "boot arguments in the device tree" 'has bootargs' audit_tree "$tmp/tree.dtb"

# a userspace holding only what its audit reads
fresh_target() {
	rm -rf "$tmp/target"
	mkdir -p "$tmp/target/etc/sysctl.d" "$tmp/target/etc/systemd/system" "$tmp/target/usr/lib/systemd/system"
	cp "$target"/etc/{shadow,fstab,beet-build} "$tmp/target/etc/"
}
fresh_target
if [ -n "$(audit_target "$tmp/target")" ]; then
	echo "MISSED: the variants' base does not pass"
	missed=1
fi
echo 'net.ipv4.ip_forward = 1' >"$tmp/target/etc/sysctl.d/90-router.conf"
refuses "forwarding turned on" 'turns forwarding on: etc/sysctl.d/90-router.conf' audit_target "$tmp/target"
fresh_target
sed -i 's/^root:[^:]*:/root::/' "$tmp/target/etc/shadow"
refuses "a root login with no password" 'no password needed for root' audit_target "$tmp/target"
fresh_target
echo 'BEET_BUILD=' >"$tmp/target/etc/beet-build"
refuses "an unmarked build" 'no build marker' audit_target "$tmp/target"
exit "$missed"
