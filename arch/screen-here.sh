#!/bin/bash
# proves a page by this machine's own gpu, on its own screen and beside whatever desktop it runs.
#
#   arch/screen-here.sh <beet-linux> [<page>]
#
# <beet-linux> has the `gpu_screen` feature, and <page> is `images/packages/screen` unless named. The
# page runs as whoever runs this, logged in at a terminal nobody uses, the gpu asked for by name so the
# cpu never stands in. The screen leaves the desktop for about half a minute, coming back to it once in
# the middle and for good at the end. Checked is that the gpu's frames reach the screen, that it lets go
# of the screen and shows on it again, and that it ends well.
#
# Not checked is what the page looks like, nor that it is worked: whoever watches sees it twice, and a
# green block, then a blue one beneath it with Tab and Enter.
#
# Run at the machine or over ssh. Asks for sudo, which a login on another terminal takes.
#
# exit 0: every step passed, 1: one failed, its log said, 2: refused, nothing done
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
runtime=$(realpath "${1:?usage: arch/screen-here.sh <beet-linux> [<page>]}")
page=$(realpath "${2:-$here/../images/packages/screen}")
# beside this in the repository, and copied beside it into a guest
for checks in "$here/screen/checks.sh" "$here/checks.sh"; do
	[ ! -f "$checks" ] || . "$checks"
done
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
# shown <times>: waits for the page's frames to have reached the screen anew that often
shown() {
	for try in $(seq 200); do
		[ "$(grep -s 'first frames are on the screen' "$log" | wc -l)" -lt "$1" ] || return 0
		! grep -qs 'no gpu shows this screen' "$log" || return 1
		sleep 0.1
	done
	return 1
}
state() { systemctl show -P "$1" "$unit"; }

sudo chvt "$terminal"
sudo systemd-run --quiet --collect --unit="$unit" --uid="$(id -u)" --working-directory="$HOME" \
	-p PAMName=login -p TTYPath="/dev/tty$terminal" -p StandardInput=tty -p TTYVTDisallocate=yes \
	-p StandardOutput="append:$log" -p StandardError="append:$log" -p KillSignal=SIGINT -p RemainAfterExit=yes -p SuccessExitStatus=130 \
	-- "$runtime" --server=screen --screen-driver=gpu --entry=main.bsx --package="fs:$page"
shown 1 || failed "the gpu shows the page"
echo "ok   $(grep -om1 'the page is on.*' "$log")"
sleep 8

sudo chvt "$desktop"
sleep 3
! holds_screen "$(state MainPID)" || failed "the screen is given up for another terminal"
echo "ok   the screen is given up for another terminal"
sudo chvt "$terminal"
shown 2 || failed "the page returns"
sleep 8
echo "ok   the page returns"

sudo systemctl kill --signal=SIGINT "$unit"
for try in $(seq 100); do
	[ "$(state SubState)" = running ] || break
	sleep 0.1
done
[ "$(state SubState) $(state Result)" = "exited success" ] || failed "it ends when interrupted, as the $(state SubState) $(state Result) it is"
said_nothing_wrong "$log" || failed "it says nothing went wrong"
echo "ok   it ends when interrupted, having said nothing went wrong"
echo "its log: $log"
