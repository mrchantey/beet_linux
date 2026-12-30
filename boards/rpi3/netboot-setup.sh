#!/usr/bin/env bash
# The rpi3 netboot's one-time root setup, printed with the adapter it found by
# `just cli rpi3/setup`. Run by the operator with sudo, never by an agent.
#
#   netboot-setup.sh install <interface> <address> <first> <last> <tftp root>
#   netboot-setup.sh remove
#
# install, each step idempotent:
#   1. refuses unless IPv4 forwarding is off, which it never changes, and
#      unless <interface> is a wired USB adapter
#   2. the TFTP root, owned by the invoking user, who fills it with rpi3/serve
#   3. the adapter named beet-rpi3 wherever it is plugged in, by a systemd
#      .link matching its hardware address, which stays on this machine in /etc
#   4. a NetworkManager connection giving beet-rpi3 <address>/24 alone: no
#      gateway, DNS or IPv6, never NetworkManager's shared mode, which NATs,
#      and kept through a lost carrier, so the Pi resetting its Ethernet
#      between boot stages never takes the address down
#   5. ufw allowing DHCP and TFTP in on beet-rpi3 alone, when ufw is active
#   6. dnsmasq as beet-rpi3-netboot.service, from the template beside this
#      script, bound to beet-rpi3 and running only while it is plugged in,
#      leasing <first> to <last>
#
# remove undoes 3 to 6, leaving the TFTP root and its files.
set -euo pipefail

unit=beet-rpi3-netboot.service
connection=beet-rpi3-netboot
name=beet-rpi3
link=/etc/systemd/network/10-$name.link
nm_conf=/etc/NetworkManager/conf.d/$connection.conf
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)

refuse() {
	echo "netboot-setup: $*" >&2
	exit 1
}

usage() {
	refuse "usage: netboot-setup.sh install <interface> <address> <first> <last> <tftp root> | remove"
}

[[ $EUID -eq 0 ]] || refuse "run with sudo"
user=${SUDO_USER:-}
[[ -n $user && $user != root ]] \
	|| refuse "run with sudo from the account that owns the TFTP root"

verb=${1:-}
case "$verb" in
install) [[ $# -eq 6 ]] || usage ;;
remove) [[ $# -eq 1 ]] || usage ;;
*) usage ;;
esac

ufw_active() {
	command -v ufw >/dev/null && ufw status | grep -q '^Status: active'
}

# every rule this setup added, on whichever interface, highest number first
remove_firewall() {
	ufw_active || return 0
	local numbers
	numbers=$(ufw status numbered \
		| { grep -E "# $connection (dhcp|tftp)[[:space:]]*\$" || true; } \
		| sed -E 's/^\[ *([0-9]+)\].*/\1/' | sort -rn)
	for number in $numbers; do
		ufw --force delete "$number" >/dev/null
	done
}

if [[ $verb == remove ]]; then
	systemctl disable --now "$unit" 2>/dev/null || true
	rm -f "/etc/systemd/system/$unit" "$link" "$nm_conf"
	systemctl daemon-reload
	udevadm control --reload
	nmcli general reload conf
	nmcli connection delete "$connection" >/dev/null 2>&1 || true
	remove_firewall
	echo "removed $unit, $connection, the $name name and their firewall rules, leaving the TFTP root"
	echo "the adapter takes its port's name when next plugged in"
	exit 0
fi

interface=$2 address=$3 first=$4 last=$5 root=$6
[[ $interface =~ ^[A-Za-z0-9_.-]{1,15}$ ]] || refuse "malformed interface \`$interface\`"
[[ $root =~ ^/[A-Za-z0-9_./-]+$ && $root != *..* && $root != /home* && $root != / ]] \
	|| refuse "the TFTP root \`$root\` is not an absolute folder outside /home"

[[ $address =~ ^(10\.[0-9]+|192\.168|172\.(1[6-9]|2[0-9]|3[01]))\.[0-9]+\.([1-9]|[1-9][0-9])$ ]] \
	|| refuse "\`$address\` is not a private IPv4 host from .1 to .99"
subnet=${address%.*}
for leased in "$first" "$last"; do
	[[ $leased == "$subnet".* && ${leased##*.} =~ ^(1[0-9][0-9]|2[0-4][0-9]|25[0-4])$ ]] \
		|| refuse "\`$leased\` is not leased from .100 up on the /24 of \`$address\`"
done

# 1. the server never routes for the board
[[ $(cat /proc/sys/net/ipv4/ip_forward) == 0 ]] \
	|| refuse "IPv4 forwarding is on, so this machine would route for the board; turn it off first"
sysfs=/sys/class/net/$interface
[[ -e $sysfs ]] || refuse "no interface \`$interface\`, plug in the adapter"
[[ $(cat "$sysfs/type") == 1 && ! -e $sysfs/wireless && $(readlink -f "$sysfs/device") == */usb* ]] \
	|| refuse "\`$interface\` is not a wired USB adapter, so it is never renamed"
command -v dnsmasq >/dev/null || refuse "dnsmasq is not installed: pacman -S --needed dnsmasq"
getent passwd dnsmasq >/dev/null || refuse "no dnsmasq user, which the dnsmasq package creates"

# 2. the TFTP root, its parents root's and world readable for dnsmasq
install -d -m 0755 "$(dirname "$root")"
install -d -m 0755 -o "$user" -g "$(id -gn "$user")" "$root"

# 3. the adapter's one name, matched by its hardware address, never in Git
mac=$(cat "$sysfs/address")
cat >"$link" <<LINK
# The rpi3 netboot adapter, named for its board on every port; written by
# netboot-setup.sh, removed by its remove.
[Match]
Type=ether
MACAddress=$mac

[Link]
Name=$name
LINK
chmod 0644 "$link"
udevadm control --reload

# 4. the address, kept through a lost carrier, replacing an earlier connection
cat >"$nm_conf" <<CONF
# The rpi3 netboot adapter keeps its static address while the Pi resets its
# Ethernet between boot stages; written by netboot-setup.sh.
[device-$connection]
match-device=interface-name:$name
ignore-carrier=yes
CONF
chmod 0644 "$nm_conf"
nmcli general reload conf
nmcli connection delete "$connection" >/dev/null 2>&1 || true
nmcli connection add type ethernet con-name "$connection" ifname "$name" \
	connection.autoconnect yes connection.autoconnect-priority 100 \
	ipv4.method manual ipv4.addresses "$address/24" \
	ipv4.never-default yes ipv4.ignore-auto-dns yes \
	ipv6.method disabled >/dev/null

# rename the adapter now: udev renames only a link that is down, so
# NetworkManager lets go of it first
if [[ $interface != "$name" ]]; then
	nmcli device set "$interface" managed no
	ip link set dev "$interface" down
	udevadm trigger --action=add --settle "$sysfs"
	[[ -e /sys/class/net/$name ]] \
		|| refuse "\`$interface\` kept its name: unplug the adapter, plug it back in and run install again with \`$name\`"
	nmcli device set "$name" managed yes
fi
# NetworkManager takes a moment to settle a renamed adapter
for ((i = 0; i < 15; i++)); do
	if error=$(nmcli connection up "$connection" 2>&1); then break; fi
	sleep 1
done
((i < 15)) || refuse "$name did not take $address, so nothing serves the board yet: $error"

# 5. the firewall, on the adapter alone, replacing rules for its earlier names
remove_firewall
if ufw_active; then
	ufw allow in on "$name" to any port 67 proto udp comment "$connection dhcp" >/dev/null
	ufw allow in on "$name" to any port 69 proto udp comment "$connection tftp" >/dev/null
fi

# 6. dnsmasq, enabled to start with the adapter, its earlier name's link
# disabled before the unit is rewritten
systemctl disable "$unit" >/dev/null 2>&1 || true
device=$(systemd-escape --path --suffix=device "/sys/subsystem/net/devices/$name")
sed -e "s|@DEVICE@|${device//\\/\\\\}|g" \
	-e "s|@INTERFACE@|$name|g" \
	-e "s|@RANGE_FIRST@|$first|g" \
	-e "s|@RANGE_LAST@|$last|g" \
	-e "s|@TFTP_ROOT@|$root|g" \
	"$here/$unit" >"/etc/systemd/system/$unit"
chmod 0644 "/etc/systemd/system/$unit"
systemctl daemon-reload
systemctl enable "$unit" >/dev/null
systemctl restart "$unit"
systemctl is-active "$unit"
echo "installed: $name, the adapter on any port, takes $address/24, $unit serves $root; fill it with rpi3/serve"
