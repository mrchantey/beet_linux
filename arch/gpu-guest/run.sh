export PATH=/usr/sbin:/usr/bin:/sbin:/bin HOME=/tmp XDG_RUNTIME_DIR=/run
modprobe virtio_gpu; modprobe udmabuf 2>/dev/null; modprobe evdev
/usr/lib/systemd/systemd-udevd --daemon; udevadm trigger; udevadm settle -t 20
ls -la /dev/dri /dev/udmabuf 2>&1; dmesg | grep -i "drm\|virtio_gpu" | tail -12
. /host/job.sh; echo JOB DONE; sync; echo o > /proc/sysrq-trigger; sleep 5
