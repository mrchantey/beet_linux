# What a page's run is checked by, sourced in the guest and by `../screen-here.sh`.

# holds_screen <pid>: whether the process holds a screen's device
holds_screen() { sudo ls -l "/proc/$1/fd" | grep -q dri/card; }

# said_nothing_wrong <log>: prints each error in a runtime's log and fails on one. A frame on its way as
# the screen is taken times out, once each time the seat leaves, and at no other time.
said_nothing_wrong() {
	awk '
		/swap chain texture: Timeout/ { late++; if (late > 1) { print; wrong = 1 } next }
		/another login session/ { late = 0 }
		/the page is on/ && late { print "a frame timed out with the screen held"; wrong = 1; late = 0 }
		/ERROR|panicked/ { print; wrong = 1 }
		END { if (late) print "a frame timed out with the screen held"; exit wrong || late > 0 }
	' "$1"
}
