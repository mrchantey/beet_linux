# What a page's run is checked by, sourced in the guest and by `../screen-here.sh`.

# holds_screen <pid>: whether the process holds a screen's device
holds_screen() { sudo ls -l "/proc/$1/fd" | grep -q dri/card; }

# said_nothing_wrong <log>: prints each error in a runtime's log and fails on one. A frame that waits
# out its second is one in two places, once each: on its way as the seat leaves, the screen taken from
# under it, and among a page's first frames, one already on the screen, which is noted.
said_nothing_wrong() {
	awk '
		function wrongly(what) { print what; wrong = 1 }
		/the page is on/ { if (late) wrongly("a frame timed out with the screen held"); late = 0; opening = 1; next }
		/first frames are on the screen/ { opening = 0 }
		/another login session/ { late = opening = 0 }
		/swap chain texture: Timeout/ {
			if (opening == 1) { opening = 2; print "note: a second was waited among the first frames" }
			else if (++late > 1) wrongly($0)
			next
		}
		/ERROR|panicked|fatal/ { wrongly($0) }
		END { if (late) wrongly("a frame timed out with the screen held"); exit wrong }
	' "$1"
}
