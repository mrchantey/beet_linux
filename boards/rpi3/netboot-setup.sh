#!/usr/bin/env bash
# The rpi3 netboot's one-time root setup, printed with the adapter it found by
# `just cli rpi3/setup`. Run by the operator with sudo, never by an agent.
#
#   netboot-setup.sh install <interface> <address> <tftp root>
#   netboot-setup.sh remove <interface> <tftp root>
#
# install, each step idempotent:
#   1. refuses unless IPv4 forwarding is off, which it never changes
#   2. the TFTP root, owned by the invoking user, who fills it with rpi3/serve
#   3. a NetworkManager connection giving the adapter <address>/24 alone: no
#      gateway, DNS or IPv6, and never NetworkManager's shared mode, which NATs
#   4. ufw allowing DHCP and TFTP in on the adapter alone, when ufw is active
#   5. dnsmasq as beet-rpi3-netboot.service, from the template beside this
#      script, bound to the adapter and running only while it is plugged in
#
# remove undoes 3 to 5, leaving the TFTP root and its files.
set -euo pipefail

unit=beet-rpi3-netboot.service
connection=beet-rpi3-netboot
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)

refuse() {
	echo "netboot-setup: $*" >&2
	exit 1
}

usage() {
	refuse "usage: netboot-setup.sh install <interface> <address> <tftp root> | remove <interface> <tftp root>"
}

[[ $EUID -eq 0 ]] || refuse "run with sudo"
user=${SUDO_USER:-}
[[ -n $user && $user != root ]] \
	|| refuse "run with sudo from the account that owns the TFTP root"

verb=${1:-}
case "$verb" in
install) [[ $# -eq 4 ]] || usage ;;
remove) [[ $# -eq 3 ]] || usage ;;
*) usage ;;
esac
interface=$2
root=${*: -1}

[[ $interface =~ ^[A-Za-z0-9_.-]{1,15}$ ]] || refuse "malformed interface \`$interface\`"
[[ $root =~ ^/[A-Za-z0-9_./-]+$ && $root != *..* && $root != /home* && $root != / ]] \
	|| refuse "the TFTP root \`$root\` is not an absolute folder outside /home"

ufw_active() {
	command -v ufw >/dev/null && ufw status | grep -q '^Status: active'
}

if [[ $verb == remove ]]; then
	systemctl disable --now "$unit" 2>/dev/null || true
	rm -f "/etc/systemd/system/$unit"
	systemctl daemon-reload
	nmcli connection delete "$connection" >/dev/null 2>&1 || true
	if ufw_active; then
		ufw delete allow in on "$interface" to any port 67 proto udp || true
		ufw delete allow in on "$interface" to any port 69 proto udp || true
	fi
	echo "removed $unit, $connection and their firewall rules, leaving $root"
	exit 0
fi

address=$3
[[ $address =~ ^(10\.[0-9]+|192\.168|172\.(1[6-9]|2[0-9]|3[01]))\.[0-9]+\.([1-9]|[1-9][0-9])$ ]] \
	|| refuse "\`$address\` is not a private IPv4 host from .1 to .99"
subnet=${address%.*}

# 1. the host never routes for the board
[[ $(cat /proc/sys/net/ipv4/ip_forward) == 0 ]] \
	|| refuse "IPv4 forwarding is on, so this host would route for the board; turn it off first"
[[ -e /sys/class/net/$interface ]] || refuse "no interface \`$interface\`, plug in the adapter"
command -v dnsmasq >/dev/null || refuse "dnsmasq is not installed: pacman -S --needed dnsmasq"
getent passwd dnsmasq >/dev/null || refuse "no dnsmasq user, which the dnsmasq package creates"

# 2. the TFTP root, its parents root's and world readable for dnsmasq
install -d -m 0755 "$(dirname "$root")"
install -d -m 0755 -o "$user" -g "$(id -gn "$user")" "$root"

# 3. the address, replacing an earlier connection of the same name
nmcli connection delete "$connection" >/dev/null 2>&1 || true
nmcli connection add type ethernet con-name "$connection" ifname "$interface" \
	connection.autoconnect yes connection.autoconnect-priority 100 \
	ipv4.method manual ipv4.addresses "$address/24" \
	ipv4.never-default yes ipv4.ignore-auto-dns yes \
	ipv6.method disabled >/dev/null
nmcli connection up "$connection" >/dev/null 2>&1 \
	|| echo "$connection comes up once the Pi powers the link"

# 4. the firewall, on the adapter alone
if ufw_active; then
	ufw allow in on "$interface" to any port 67 proto udp comment "$connection dhcp" >/dev/null
	ufw allow in on "$interface" to any port 69 proto udp comment "$connection tftp" >/dev/null
fi

# 5. dnsmasq, enabled to start with the adapter
sed -e "s|@INTERFACE@|$interface|g" \
	-e "s|@RANGE_FIRST@|$subnet.100|g" \
	-e "s|@RANGE_LAST@|$subnet.199|g" \
	-e "s|@TFTP_ROOT@|$root|g" \
	"$here/$unit" >"/etc/systemd/system/$unit"
chmod 0644 "/etc/systemd/system/$unit"
systemctl daemon-reload
systemctl enable "$unit" >/dev/null
systemctl restart "$unit"
systemctl is-active "$unit"
echo "installed: $interface takes $address/24, $unit serves $root; fill it with rpi3/serve"
