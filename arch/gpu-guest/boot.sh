# boot.sh <secs> <gpu device..>: boots the tree as its own guest under Xvfb
S=${GUEST:?}; T=$1; shift
for d in proc dev sys; do mountpoint -q $S/trixie/$d || mount --bind /$d $S/trixie/$d; done
R=${ROOT:-trixie}; mkdir -p $S/trixie/g $S/trixie/t9; mountpoint -q $S/trixie/g || mount --bind $S $S/trixie/g
umount $S/trixie/t9 2>/dev/null; mount --bind -o ro $S/$R $S/trixie/t9
exec chroot $S/trixie env HOME=/tmp XDG_RUNTIME_DIR=/tmp LIBGL_ALWAYS_SOFTWARE=1 $VMENV timeout $T sh -c 'Xvfb :7 -screen 0 1400x900x24 -nolisten tcp >/dev/null 2>&1 & X=$!; sleep 1; DISPLAY=:7 "$@"; R=$?; kill $X; exit $R' x qemu-system-x86_64 -M q35 -accel tcg,thread=multi -cpu max -smp 4 -m 3G -no-reboot -nic none \
 -kernel /boot/vmlinuz-6.12.117+deb13-amd64 -initrd /g/ird.gz -append "console=ttyS0 quiet loglevel=4" -serial file:/g/serial.log -monitor unix:/g/mon,server,nowait \
 -virtfs local,path=/t9,mount_tag=root,security_model=none,readonly=on,multidevs=remap -virtfs local,path=/g/share,mount_tag=share,security_model=none,multidevs=remap "$@"
