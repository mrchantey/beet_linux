#!/bin/bash
# proves a page by this machine's own gpu, on its own screen and beside whatever desktop it runs.
#
#   arch/screen-here.sh <beet-linux> [<page>]
#
# <beet-linux> has the `gpu_screen` feature, and <page> is `images/packages/screen` unless named. The
# page runs as whoever runs this, logged in at a terminal nobody uses, the gpu asked for by name so the
# cpu never stands in. The screen leaves the desktop for about half a minute, once in the middle and for
# good at the end returning to it: the page's gpu has then let go of the screen, taken it anew, and ended.
# A person watching sees the page twice, and may work it with Tab and Enter.
#
# Run at the machine or over ssh. Asks for sudo, which a login on another terminal takes.
#
# exit 0: every step passed, 1: one failed, its log said, 2: refused, nothing done
set -euo pipefail
repo=$(cd "$(dirname "$0")/.." && pwd)
beet=$(realpath "${1:?usage: arch/screen-here.sh <beet-linux> [<page>]}")
page=$(realpath "${2:-$repo/images/packages/screen}")
unit=beet-screen-here
# in a directory of its own, since systemd writes to no other's file in a shared one
log=$(mktemp -d "${TMPDIR:-/tmp}/$unit.XXXXXX")/log

[ "$(id -u)" != 0 ] || { echo "refused: run as the person whose page it is, not as root" >&2; exit 2; }
sudo true || { echo "refused: a login on another terminal takes sudo" >&2; exit 2; }
desktop=$(sudo fgconsole)
terminal=$(sudo fgconsole --next-available)

# whatever happens, the screen goes back
back() {
	sudo systemctl stop "$unit" 2>/dev/null || true
	sudo chvt "$desktop"
}
trap back EXIT

failed() {
	echo "FAIL $1"
	tail -20 "$log" || sudo journalctl --no-pager --lines=20 --unit="$unit"
	echo "its log: $log"
	exit 1
}
# shown <times>: waits for the page to have been shown that often
shown() {
	for try in $(seq 200); do
		[ "$(grep -s 'shown by the gpu' "$log" | wc -l)" -lt "$1" ] || return 0
		! grep -qs 'no gpu shows this screen' "$log" || return 1
		sleep 0.1
	done
	return 1
}
holds() { sudo ls -l "/proc/$(systemctl show -P MainPID "$unit")/fd" | grep -q dri/card; }

sudo chvt "$terminal"
sudo systemd-run --quiet --collect --unit="$unit" --uid="$(id -u)" --working-directory="$HOME" \
	-p PAMName=login -p TTYPath="/dev/tty$terminal" -p StandardInput=tty -p TTYVTDisallocate=yes \
	-p StandardOutput="append:$log" -p StandardError="append:$log" -p KillSignal=SIGINT -p RemainAfterExit=yes \
	-- "$beet" --server=screen --screen-driver=gpu --entry=main.bsx --package="fs:$page"
shown 1 || failed "the gpu shows the page"
echo "ok   $(grep -om1 'the page is on.*' "$log")"
sleep 8

sudo chvt "$desktop"
sleep 3
! holds || failed "the screen is given up for another terminal"
echo "ok   the screen is given up for another terminal"
sudo chvt "$terminal"
shown 2 || failed "the page returns"
sleep 8
echo "ok   the page returns"

sudo systemctl kill --signal=SIGINT "$unit"
for try in $(seq 100); do
	[ "$(systemctl show -P SubState "$unit")" = running ] || break
	sleep 0.1
done
[ "$(systemctl show -P SubState "$unit")" != running ] || failed "it ends when interrupted"
# but for the frame the screen was taken from under
! grep -E 'ERROR|panicked' "$log" | grep -v 'swap chain texture: Timeout' || failed "it says nothing went wrong"
echo "ok   it ends when interrupted, having said nothing went wrong"
echo "its log: $log"
