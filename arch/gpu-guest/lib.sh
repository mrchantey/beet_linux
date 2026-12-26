export VK_DRIVER_FILES=$(ls /usr/share/vulkan/icd.d/virtio*.json) RUST_BACKTRACE=0 XDG_CACHE_HOME=/tmp/cache HOME=/tmp
modprobe virtio_input; udevadm trigger; udevadm settle -t 20
mkdir -p /tmp/page /host/out; cp /host/page/* /tmp/page; cd /tmp/page
mon() { echo "MON $*"; sleep 1.2; }
shot() { /host/shot /host/out/$1.ppm 2>&1 | tail -3; }
page() { /host/beet-linux --server=screen --entry=main.bsx --package=fs:/tmp/page "$@" > /tmp/log.$N 2>&1 & P=$!; }
until_log() { for i in $(seq 300); do grep -q "$1" /tmp/log.$N && return 0; kill -0 $P 2>/dev/null || return 1; sleep 0.2; done; return 1; }
