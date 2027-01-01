#!/bin/bash
# Audits what the Pi's RAM boot needs past every image's own audit
# (images/audit.sh), refusing anything that could reach its card or open a
# second network: the kernel config, the device tree and where /data is. Run
# inside the build container by post-image.sh before a build can be served, and
# by `just cli rpi3/test` with --self-test.
#
#   audit.sh <objdir>              audit the build
#   audit.sh <objdir> --self-test  also prove each audit refuses its forbidden variants
#
# Exit 1 naming each failure.
set -euo pipefail
. "$(cd "$(dirname "$0")/../../images" && pwd)/refuse.sh"
objdir=${1:?usage: audit.sh <objdir> [--self-test]}
config=$objdir/build/linux-custom/.config
dtb=$objdir/images/${BEET_DEVICE_TREE:?}
fstab=$objdir/target/etc/fstab

# CONFIG_ symbols, as extended regexes, set neither built in nor as a module
forbidden='BRIDGE NETFILTER NF_NAT IP_MROUTE IP_ADVANCED_ROUTER NET_IPIP NET_IPGRE IPV6_SIT IPV6_TUNNEL TUN MACVLAN IPVLAN VETH
	WIRELESS CFG80211 WLAN BT MMC MTD SCSI ATA BLK_DEV_NVME USB_STORAGE'
# symbols built in, without which the Pi never answers
required='ARCH_BCM2835 BLK_DEV_INITRD RD_ZSTD DEVTMPFS RASPBERRYPI_FIRMWARE RASPBERRYPI_POWER BCM2835_WDT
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
	# the server's cmdline.txt is the only command line, so the only way to a recovery shell
	grep -qx 'CONFIG_CMDLINE=""' "$1" || echo "a command line is built into the kernel"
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

# every failure in the mounts $1, an fstab
audit_mounts() {
	grep -Eq '^tmpfs /data tmpfs ' "$1" || echo "/data is not in RAM"
}

failures=$(audit_config "$config"; audit_tree "$dtb"; audit_mounts "$fstab")
refuse "$failures"
echo "audit: the kernel config, device tree and mounts pass"
[ "${2:-}" = --self-test ] || exit 0

# --- each audit refuses its forbidden variants

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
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
sed 's/^CONFIG_CMDLINE=.*/CONFIG_CMDLINE="systemd.debug_shell=ttyS1"/' "$config" >"$tmp/config"
refuses "a recovery shell built into the kernel" 'a command line is built into the kernel' audit_config "$tmp/config"
grep -v '^CONFIG_BCM2835_WDT=' "$config" >"$tmp/config"
refuses "a kernel with no watchdog" 'missing CONFIG_BCM2835_WDT' audit_config "$tmp/config"

cp "$dtb" "$tmp/tree.dtb"
fdtput -p -t s "$tmp/tree.dtb" /chosen bootargs "init=/bin/sh"
refuses "boot arguments in the device tree" 'has bootargs' audit_tree "$tmp/tree.dtb"

sed 's/^tmpfs \/data tmpfs/\/dev\/mmcblk0p2 \/data ext4/' "$fstab" >"$tmp/fstab"
refuses "data on the card" '/data is not in RAM' audit_mounts "$tmp/fstab"
[ "$missed" = 0 ]
