#!/bin/sh
# Audits everything Pidgeot's RAM boot is assembled from, refusing anything that
# could reach internal storage, keep state or name the unit: the kernel and
# U-Boot configs, the kernel device tree it compiles, and U-Boot's built device
# tree. Run inside the build container by post-image.sh before any bootable
# artifact is written, and by `just cli pidgeot/test` with --self-test.
#
#   audit.sh <objdir>              compile the kernel device tree and audit
#   audit.sh <objdir> --self-test  also prove each audit refuses its forbidden variants
#
# Reads BEET_BUILD, the marker U-Boot's product string must carry. Exit 1 naming
# each failure.
set -eu

BOARD_DIR=$(cd "$(dirname "$0")" && pwd)
OBJDIR=${1:?usage: audit.sh <objdir> [--self-test]}
KERNEL=$OBJDIR/build/linux-custom
UBOOT=$OBJDIR/build/uboot-custom
OUT=$OBJDIR/dts
DTS_NAME=rk3326-pidgeot
: "${BEET_BUILD:?}"

# --- configs

# CONFIG_ symbols, as extended regexes, that must not be set in each config
KERNEL_FORBIDDEN='MTD MTD_NAND_ROCKCHIP RK_NAND RK_FLASH MMC_SDHCI[A-Z_]* MMC_TEST
	USB_CONFIGFS_MASS_STORAGE USB_MASS_STORAGE USB_STORAGE ARM_ROCKCHIP_DMC_DEVFREQ
	WLAN BT CFG80211'
KERNEL_REQUIRED='BLK_DEV_INITRD RD_GZIP DEVTMPFS USB_DWC2 USB_CONFIGFS USB_CONFIGFS_ACM
	MMC_DW_ROCKCHIP'
UBOOT_FORBIDDEN='CMD_SAVEENV CMD_ERASEENV ENV_IS_IN_[A-Z_]+ CMD_USB_MASS_STORAGE
	USB_FUNCTION_MASS_STORAGE CMD_ROCKUSB USB_FUNCTION_ROCKUSB FASTBOOT_FLASH
	FASTBOOT_UUU_SUPPORT FASTBOOT_CMD_OEM_[A-Z_]+ MMC SPL_MMC CMD_MMC MTD MTD_RAW_NAND NAND
	CMD_NAND CMD_MTD ROCKCHIP_NAND SPI SPI_FLASH DM_SPI_FLASH SPL_DM_SPI_FLASH
	SPL_SPI_FLASH_SUPPORT ROCKCHIP_SFC CMD_SF FAT_WRITE CMD_USB USB_EHCI_HCD MISC_INIT_R
	ROCKCHIP_OTP NET CMD_NET'
UBOOT_REQUIRED='ENV_IS_NOWHERE USB_FUNCTION_FASTBOOT ROCKCHIP_MASKROM_IMAGE
	ROCKCHIP_EXTERNAL_TPL'

# every audit failure for the kernel config $1, one per line
audit_kernel_config() {
	forbid "$1" "$KERNEL_FORBIDDEN"
	require "$1" "$KERNEL_REQUIRED"
}

# every audit failure for the U-Boot config $1, one per line
audit_uboot_config() {
	forbid "$1" "$UBOOT_FORBIDDEN"
	require "$1" "$UBOOT_REQUIRED"
	value "$1" USB_GADGET_VENDOR_NUM 0x1209
	value "$1" USB_GADGET_PRODUCT_NUM 0x0001
	value "$1" USB_GADGET_PRODUCT "\"beet-uboot $BEET_BUILD\""
	value "$1" BOOTCOMMAND '"fastboot usb 0"'
}

forbid() {
	for symbol in $2; do
		grep -Eo "^CONFIG_($symbol)=.*" "$1" | sed 's/^CONFIG_/forbidden /' || true
	done
}

require() {
	for symbol in $2; do
		grep -Eq "^CONFIG_$symbol=y\$" "$1" || echo "missing CONFIG_$symbol=y"
	done
}

value() {
	actual=$(sed -n "s/^CONFIG_$2=//p" "$1")
	[ "$actual" = "$3" ] || echo "CONFIG_$2 is ${actual:-unset}, not $3"
}

# --- device trees

# cpp then dtc: compile <source> <out prefix> <include dir>.., leaving warnings in <prefix>.warn
# and printing a failure if either refuses the source
compile() {
	src=$1 prefix=$2
	shift 2
	includes=
	for dir in "$@"; do includes="$includes -I $dir"; done
	rm -f "$prefix.dtb" "$prefix.dts"
	# shellcheck disable=SC2086
	if ! cpp -nostdinc -undef -x assembler-with-cpp -D__DTS__ $includes -o "$prefix.pre" "$src" 2>"$prefix.err" ||
		! dtc -I dts -O dtb -@ -o "$prefix.dtb" "$prefix.pre" 2>"$prefix.warn"; then
		echo "$src does not compile: $(cat "$prefix.err" "$prefix.warn" 2>/dev/null | grep -i error | head -1)"
		return 0
	fi
	# drop source locations, so warnings compare by node across trees
	sed -i -e 's/^[^ ]*: Warning/Warning/' -e '/^ *also defined at /d' "$prefix.warn"
	dts_text "$prefix.dtb" "$prefix.dts"
}

dts_text() {
	dtc -I dtb -O dts -s -o "$2" "$1" 2>/dev/null
}

compile_kernel_tree() {
	compile "$1" "$2" "$KERNEL/include" "$KERNEL/arch/arm64/boot/dts/rockchip"
}

prop() {
	fdtget -t s "$DTB" "$1" "$2" 2>/dev/null || true
}

phandle() {
	fdtget -t x "$DTB" "$1" phandle 2>/dev/null || true
}

# fails unless node $1 exists and is not disabled
require_node() {
	if ! fdtget -l "$DTB" "$1" >/dev/null 2>&1; then
		echo "missing $1"
	elif [ "$(prop "$1" status)" = disabled ]; then
		echo "$1 is disabled"
	fi
}

# internal storage and identifiers, for any tree: <prefix> with .dtb and .dts
audit_storage() {
	DTB="$1.dtb"
	text="$1.dts"

	# every node on the NAND, eMMC or SPI flash controller, whichever binding names it
	if ! grep -Eq '^	[^ ]+@ff3b0000 \{' "$text"; then
		echo "no NAND controller node to audit"
	fi
	for node in $(grep -Eo '^	[^ ]+@ff3[9ab]0000 \{' "$text" | tr -d '\t {'); do
		if [ "$(prop "/$node" status)" != disabled ]; then
			case "$node" in
			*@ff3b0000) echo "the NAND controller /$node is not disabled" ;;
			*) echo "internal storage /$node is enabled" ;;
			esac
		fi
	done

	# identifiers and boot arguments
	for name in serial-number mac-address local-mac-address bootargs; do
		if grep -Eq "^[[:space:]]*$name( =|;)" "$text"; then
			echo "has $name"
		fi
	done
	if grep -Eq '^[[:space:]]*(cpuinfo|id@7) \{' "$text"; then
		echo "has the unique id cell or its reader"
	fi
	if grep -Eq 'nvmem-cell-names = [^;]*"(id|cpu-code|cpu-version|[^"]*serial[^"]*)"' "$text"; then
		echo "a node reads a unique id cell"
	fi
}

# every audit failure for the compiled kernel tree <prefix>, one per line
audit_kernel_tree() {
	audit_storage "$1"

	# required nodes
	for path in /dwmmc@ff370000 /usb@ff300000 /dsi@ff450000 /dsi@ff450000/panel@0 \
		/backlight /pwm@ff200010 /i2c@ff180000/pmic@20/regulators \
		/i2c@ff190000/touchscreen@40 /memory@0 /reserved-memory; do
		require_node "$path"
	done
	if [ "$(prop /usb@ff300000 dr_mode)" != peripheral ]; then
		echo "USB OTG is not a peripheral"
	fi
	if ! fdtget "$DTB" /dsi@ff450000/panel@0 panel-init-sequence >/dev/null 2>&1; then
		echo "the panel has no init sequence"
	fi
	# DDR frequency changes are unproven under the 333 MHz DDR blob
	if [ "$(prop /dmc status)" != disabled ]; then
		echo "DDR frequency scaling is on"
	fi

	# the PX30S fixups
	if [ "$(prop /bus-apll status)" != disabled ]; then
		echo "the bus APLL is not disabled"
	fi
	scmi=$(phandle /firmware/scmi/protocol@14)
	for path in /cpus/cpu@0 /gpu@ff400000; do
		clock=$(fdtget -t x "$DTB" "$path" clocks 2>/dev/null | cut -d' ' -f1)
		if [ -z "$scmi" ] || [ "$clock" != "$scmi" ]; then
			echo "$path is not clocked over SCMI"
		fi
	done
	px30s="$(phandle /px30s-cpu0-opp-table) $(phandle /px30s-gpu-opp-table) $(phandle /px30s-dmc-opp-table)"
	for path in /cpus/cpu@0 /cpus/cpu@1 /cpus/cpu@2 /cpus/cpu@3 /gpu@ff400000 /dmc; do
		table=$(fdtget -t x "$DTB" "$path" operating-points-v2 2>/dev/null || echo none)
		case " $px30s " in
		*" $table "*) ;;
		*) echo "$path does not use its px30s OPP table" ;;
		esac
	done

	# warnings beyond those the SoC tree raises alone
	sort -u "$1.warn" | comm -23 - "$OUT/baseline.warn" | sed 's/^/new dtc warning: /'
}

# compiles the kernel tree $1 as $2 and prints its audit failures
check_kernel_tree() {
	failure=$(compile_kernel_tree "$1" "$OUT/$2")
	if [ -n "$failure" ]; then
		echo "$failure"
		return 0
	fi
	audit_kernel_tree "$OUT/$2"
}

# --- the audit

fail_on() {
	if [ -n "$2" ]; then
		echo "$2" | sed "s/^/FAIL: $1: /"
		return 1
	fi
	echo "ok: $1 passes the audit"
}

audit() {
	mkdir -p "$OUT"
	# the SoC tree alone gives the baseline warnings
	printf '/dts-v1/;\n#include "rk3326.dtsi"\n/ { model = "baseline"; };\n' >"$OUT/baseline.src"
	failure=$(compile_kernel_tree "$OUT/baseline.src" "$OUT/baseline")
	[ -z "$failure" ] || { echo "FAIL: the SoC tree: $failure"; exit 1; }
	sort -u -o "$OUT/baseline.warn" "$OUT/baseline.warn"
	dts_text "$UBOOT/u-boot.dtb" "$OUT/u-boot.dts"
	cp "$UBOOT/u-boot.dtb" "$OUT/u-boot.dtb"

	status=0
	fail_on "the kernel config" "$(audit_kernel_config "$KERNEL/.config")" || status=1
	fail_on "the U-Boot config" "$(audit_uboot_config "$UBOOT/.config")" || status=1
	fail_on "$DTS_NAME.dtb" "$(check_kernel_tree "$BOARD_DIR/dts/$DTS_NAME.dts" "$DTS_NAME")" || status=1
	fail_on "U-Boot's device tree" "$(audit_storage "$OUT/u-boot")" || status=1
	[ "$status" = 0 ] || exit 1
	echo "ok: $(sort -u "$OUT/$DTS_NAME.warn" | wc -l) dtc warnings, all raised by the SoC tree alone"
}

# --- the self-test: each variant must be refused, and for the reason it was made

# refused <name> <expected failure> <failures>
refused() {
	if echo "$3" | grep -q -- "$2"; then
		echo "ok: refuses $1"
	else
		echo "FAIL: accepted $1"
		return 1
	fi
}

self_test() {
	status=0
	variant=$OUT/variant

	# configs: a line appended overrides the audited one
	while IFS='|' read -r kind name expect line; do
		case "$kind" in
		kernel) base=$KERNEL/.config ;;
		uboot) base=$UBOOT/.config ;;
		esac
		{ grep -v "^CONFIG_${line%%=*}=" "$base" || true; echo "CONFIG_$line"; } >"$variant.config"
		refused "$name" "$expect" "$(audit_"$kind"_config "$variant.config")" || status=1
	done <<-EOF
		kernel|the Rockchip NAND driver|forbidden MTD_NAND_ROCKCHIP|MTD_NAND_ROCKCHIP=y
		kernel|the vendor NAND driver|forbidden RK_NAND|RK_NAND=y
		kernel|the vendor flash driver|forbidden RK_FLASH|RK_FLASH=y
		kernel|a mass storage gadget|forbidden USB_CONFIGFS_MASS_STORAGE|USB_CONFIGFS_MASS_STORAGE=y
		kernel|DDR frequency scaling|forbidden ARM_ROCKCHIP_DMC_DEVFREQ|ARM_ROCKCHIP_DMC_DEVFREQ=y
		kernel|a kernel without the ACM gadget|missing CONFIG_USB_CONFIGFS_ACM|USB_CONFIGFS_ACM=n
		uboot|saving the environment|forbidden CMD_SAVEENV|CMD_SAVEENV=y
		uboot|an environment in storage|forbidden ENV_IS_IN_MMC|ENV_IS_IN_MMC=y
		uboot|ums|forbidden CMD_USB_MASS_STORAGE|CMD_USB_MASS_STORAGE=y
		uboot|fastboot flash|forbidden FASTBOOT_FLASH|FASTBOOT_FLASH=y
		uboot|rockusb|forbidden USB_FUNCTION_ROCKUSB|USB_FUNCTION_ROCKUSB=y
		uboot|NAND|forbidden CMD_NAND|CMD_NAND=y
		uboot|SPI flash|forbidden SPI_FLASH|SPI_FLASH=y
		uboot|reading the unique id|forbidden MISC_INIT_R|MISC_INIT_R=y
		uboot|another build's marker|CONFIG_USB_GADGET_PRODUCT is|USB_GADGET_PRODUCT="beet-uboot 0ther0000000"
	EOF

	# the kernel tree: a node or property appended overrides the audited one
	while IFS='|' read -r name expect patch; do
		{
			cat "$BOARD_DIR/dts/$DTS_NAME.dts"
			printf '%b\n' "$patch"
		} >"$variant.src"
		refused "$name" "$expect" "$(check_kernel_tree "$variant.src" variant)" || status=1
	done <<-'EOF'
		an enabled NAND controller|NAND controller /nandc@ff3b0000|&nandc0 { status = "okay"; };
		the mainline NAND binding|NAND controller /nand-controller@ff3b0000|&nfc { status = "okay"; };
		a serial number|has serial-number|/ { serial-number = "x"; };
		bootargs|has bootargs|/ { chosen { bootargs = "x"; }; };
		a MAC address|has local-mac-address|&gmac { local-mac-address = [02 00 00 00 00 01]; };
		the unique id reader|unique id|/ { cpuinfo { compatible = "rockchip,cpuinfo"; }; };
		an enabled eMMC|internal storage|&emmc { status = "okay"; };
		a disabled SD slot|dwmmc@ff370000 is disabled|&sdmmc { status = "disabled"; };
		DDR frequency scaling|DDR frequency scaling is on|&dmc { status = "okay"; };
		the vendor CPU clock|not clocked over SCMI|&cpu0 { clocks = <&cru ARMCLK>; };
		the PX30 GPU OPP table|OPP table|&gpu { operating-points-v2 = <&gpu_opp_table>; };
		a new dtc warning|new dtc warning|/ { bogus@1 { }; };
	EOF

	# U-Boot's tree: the built one with its NAND controller enabled
	cp "$OUT/u-boot.dtb" "$variant.dtb"
	fdtput -t s "$variant.dtb" /nand-controller@ff3b0000 status okay
	dts_text "$variant.dtb" "$variant.dts"
	refused "U-Boot with its NAND controller enabled" "NAND controller /nand-controller@ff3b0000" \
		"$(audit_storage "$variant")" || status=1
	return $status
}

audit
if [ "${2:-}" = --self-test ]; then
	self_test
fi
