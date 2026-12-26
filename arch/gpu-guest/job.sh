. /host/lib.sh; . /host/lib2.sh
set -m
seatd > /tmp/seatd.log 2>&1 & sleep 1; bb=/host/busybox
fds() { ls -l /proc/$P/fd | grep -c dri; }
N=1; page --screen-output=gpu; until_log "shown by"; sleep 4; shot first; echo "FDS $(fds)"
mon sendkey tab; mon sendkey ret; sleep 2; shot opened; mon sendkey ret; sleep 2; shot closed; mon sendkey ret; sleep 2; shot again
mon mouse_move 20 25; mon mouse_move 20 25; sleep 1; shot pointed
for turn in 1 2; do $bb chvt 3; sleep 3; echo "AWAY fds $(fds)"; $bb chvt 1; sleep 5; echo "BACK fds $(fds)"; shot returned$turn; mon sendkey ret; sleep 2; shot pressed$turn; done
A=$(awk '{print $14+$15}' /proc/$P/stat); sleep 10; B=$(awk '{print $14+$15}' /proc/$P/stat); echo "REST ticks $((B-A)) of 1000"
kill -INT $P; wait $P; echo "EXIT $?"; shot console
N=2; page --screen-output=gpu; until_log "shown by"; sleep 4; shot second; kill -INT $P; wait $P; echo "EXIT2 $?"
N=3; VK_DRIVER_FILES=/none.json page --screen-output=gpu; until_log "no gpu shows this screen" && echo SAID; kill -INT $P; wait $P; echo "EXIT3 $?"
N=4; VK_DRIVER_FILES=/none.json page; until_log "shown by"; sleep 3; shot without; kill -INT $P; wait $P; echo "EXIT4 $?"
N=5; page; until_log "shown by"; kill -INT $P; wait $P; echo "EXIT5 $?"
for i in 1 2 3 4 5; do echo "== $i"; grep -hv "DEBUG\|records\|^$" /tmp/log.$i; done
