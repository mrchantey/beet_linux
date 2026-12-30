#!/bin/bash
# The first process of each container `images/container.sh` runs, which runs the arguments as its one
# command and ends with it, or with the script that ran the container. Every other process ends as the
# first does, by the kernel.
#
# The kernel spares a container's first process any signal it has no handler for, so a command run as
# that hears neither Ctrl+C nor a request to end.
trap 'exit 130' INT
trap 'exit 143' TERM HUP
# a command in the background is given no input and ignores Ctrl+C, unless each is given back
(trap - INT QUIT; exec "$@") <&0 3<&- &
command=$!
# file 3 closes as the script ends, however it does
{ cat <&3; kill -TERM $$; } >/dev/null 2>&1 &
wait "$command"
