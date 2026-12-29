# What the desktop's proof watches the guest by, sourced on its console by `../login.py` after
# `../screen/shell.sh`.

# desktop_of <person>: the runtime showing their desktop, and not the one holding their terminals
desktop_of() { pgrep -u "$1" -f -- '^/usr/lib/beet-desktop-bin/beet-linux --server=screen,'; }
# holder_of <person>: the one holding their terminals
holder_of() { pgrep -u "$1" -f -- '^/usr/lib/beet-desktop-bin/beet-linux --server=holder'; }
# another_desktop <person> <pid>: they have a desktop other than that one
another_desktop() {
	local desktop
	desktop=$(desktop_of "$1") && [ "$desktop" != "$2" ]
}
# starts_again <person>: their desktop, lost, is there again
starts_again() {
	local lost
	lost=$(desktop_of "$1") && kill -KILL "$lost" && within 60 another_desktop "$1" "$lost"
}
# told_since <mark>: what the desktops have said since `mark`, a time `date +%s` gave
told_since() { sudo journalctl --boot --quiet --output=cat --identifier=beet-desktop --since="@$1"; }
# shown_since <mark>: a desktop's page is on the screen, having been put there since `mark`
shown_since() { told_since "$1" | grep -q 'the page is on a '; }
# the login screen's own text, read from the terminal it is drawn on
login_screen() { sudo cat /dev/vcs1 | fold -w "$(sudo stty -F /dev/tty1 size | cut -d' ' -f2)"; }
# whoever was at a desktop has left it, and the login screen waits for a name
at_login_screen() { without desktop_of ann && without pgrep -x weston && login_screen | grep -q Username; }
# opened_by <person> <program>: it runs, and has a socket of the desktop's
opened_by() { ls "/run/user/$(id -u "$1")"/beet/*/wayland-0 && pgrep -u "$1" -x "$2"; }
# seat: who the machine's own screen belongs to now, and by which session
seat() {
	local session
	session=$(loginctl show-seat seat0 --property=ActiveSession --value)
	loginctl show-session "$session" --property=Name --property=Type --property=Desktop --property=Class
}
# is_light: something bright fills most of the screen, which the workspace's own pages do not
is_light() { picture light | grep -q '^screen .* light'; }
