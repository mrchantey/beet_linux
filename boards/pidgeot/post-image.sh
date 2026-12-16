#!/bin/bash
# Buildroot post-image for Pidgeot: audits the build, then assembles the RAM boot from it, the
# maskrom loader `rkdeveloptool db` sends and the FIT `fastboot boot` sends. Nothing bootable is
# written until the audit passes. Arguments: the images directory, then the board directory.
set -euo pipefail
images=$1
board_dir=$2
# passed by build.sh from the board's declaration and its marker
: "${BEET_BOARD:?}" "${BEET_BUILD:?}"
work=$BUILD_DIR/beet-ram-boot
uboot=$BUILD_DIR/uboot-custom
rm -rf "$work" "$images/loader.bin" "$images/boot.img"
mkdir -p "$work"

# 1. the configs and device trees, compiling the kernel's into $BASE_DIR/dts
"$board_dir/audit.sh" "$BASE_DIR"

# 2. the build marker, read by the init and by whoever runs `pidgeot/ram-boot`
printf 'BEET_BOARD=%s\nBEET_BUILD=%s\n' "$BEET_BOARD" "$BEET_BUILD" >"$images/beet-build"

# 3. the marker init, static against the image's glibc, and its initramfs
cross=$(echo "$HOST_DIR"/bin/aarch64-*-linux-gnu-gcc)
cross=${cross%gcc}
"${cross}gcc" -static -Os -Wall -Werror -o "$work/init" "$board_dir/initramfs/init.c"
"${cross}strip" "$work/init"
# gen_init_cpio's -t dates only the entries it creates, files keep their own mtime
touch -d "@$SOURCE_DATE_EPOCH" "$work/init" "$images/beet-build"
sed -e "s|@init|$work/init|" -e "s|@beet-build|$images/beet-build|" \
	"$board_dir/initramfs/files.txt" >"$work/files.txt"
"$BUILD_DIR/linux-custom/usr/gen_init_cpio" -t "$SOURCE_DATE_EPOCH" "$work/files.txt" |
	gzip -9n >"$images/initramfs.cpio.gz"

# 4. the FIT: the compressed kernel, the audited device tree and the initramfs, each hashed,
# assembled beside its source since dtc resolves /incbin/ from the source's directory
cp "$BASE_DIR/dts/rk3326-pidgeot.dtb" "$images/"
gzip -9n <"$images/Image" >"$work/Image.gz"
cp "$board_dir/boot.its" "$images/rk3326-pidgeot.dtb" "$images/initramfs.cpio.gz" "$work/"
"$uboot/tools/mkimage" -f "$work/boot.its" "$images/boot.img" >"$work/mkimage.log"

# 5. the maskrom loader: DDR init, then SPL with BL31 and U-Boot
python3 -I "$board_dir/rkloader.py" "$images/u-boot-rockchip-usb471.bin" \
	"$images/u-boot-rockchip-usb472.bin" "$images/loader.bin"
