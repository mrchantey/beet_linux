#!/bin/bash
# What the machine's other person tries, logged in beside the one whose sockets `/tmp/sockets` lists,
# then a desktop of their own, shown by the graphics card or not at all. Each answer is a line of `/tmp/other-person`.
{
	id -un
	while read -r socket; do
		python3 - "$socket" <<'PYTHON'
import socket, sys
try:
    socket.socket(socket.AF_UNIX).connect(sys.argv[1])
    print("reached", sys.argv[1])
except OSError as err:
    print("refused", sys.argv[1], err.strerror)
PYTHON
	done </tmp/sockets
	echo tried
} >/tmp/other-person 2>&1
exec beet-desktop --screen-driver=gpu
