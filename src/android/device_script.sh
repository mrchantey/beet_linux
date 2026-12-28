# Read-only Pidgeot capture, run by `adb shell` as one argument. Every value is
# filtered here against an allowlist, so no serial, MAC or raw bootarg leaves the
# device. `__PACKAGES__` is replaced by the validated package names, and
# `__NETWORK_SHA256__` by the SHA-256 of the one network's SSID, or nothing for
# a board held offline, so no SSID leaves the device either.
for p in ro.build.fingerprint ro.build.display.id ro.build.id ro.build.type ro.build.tags ro.build.version.release ro.build.version.security_patch ro.bootimage.build.fingerprint ro.vendor.build.fingerprint ro.product.brand ro.product.model ro.product.device ro.product.manufacturer ro.product.name ro.product.board ro.product.first_api_level ro.board.platform ro.hardware ro.rksdk.version ro.bootloader ro.bootmode ro.boot.mode ro.boot.storagemedia ro.boot.verifiedbootstate ro.boot.veritymode ro.boot.flash.locked ro.boot.oem_unlocked ro.oem_unlock_supported ro.boot.slot_suffix ro.boot.dynamic_partitions ro.boot.boot_devices ro.boot.console ro.boot.bootreason sys.boot.reason sys.boot.reason.last persist.sys.boot.reason ro.secure ro.debuggable ro.adb.secure ro.crypto.state ro.treble.enabled ro.rk.MassStorage ro.product.usbfactory ro.product.ota.host sys.usb.config sys.usb.controller sys.usb.state sys.boot_completed; do echo "prop.$p=$(getprop $p)"; done
args=$(tr "\0" " " < /proc/device-tree/chosen/bootargs | tr " " "\n")
echo "$args" | grep -E "^(storagemedia|androidboot\.storagemedia|androidboot\.mode|androidboot\.slot_suffix|androidboot\.veritymode|androidboot\.verifiedbootstate|androidboot\.boot_devices|androidboot\.console|console|earlycon|init|rootwait|buildvariant)(=|$)" | sed -E "s/^([^=]*)=?(.*)$/bootarg.\1=\2/"
echo "boot.storagemedia=$(echo "$args" | grep -E "^storagemedia=" | head -1 | cut -d= -f2)"
dt=/proc/device-tree
echo "dt.compatible=$(tr "\0" " " < $dt/compatible | sed "s/ $//")"
echo "dt.model=$(tr -d "\0" < $dt/model)"
echo "dt.panel=$(tr "\0" " " < $dt/dsi@ff450000/panel@0/compatible 2>/dev/null | sed "s/ $//")"
echo "dt.touch=$(tr "\0" " " < $dt/i2c@ff190000/ts@40/compatible 2>/dev/null | sed "s/ $//")"
echo "dt.touch_status=$(tr -d "\0" < $dt/i2c@ff190000/ts@40/status 2>/dev/null)"
[ -d $dt/px30s-cpu0-opp-table ] && echo dt.px30s_opp=yes || echo dt.px30s_opp=no
[ -d $dt/firmware/scmi ] && echo dt.scmi=yes || echo dt.scmi=no
[ -d $dt/firmware/optee ] && echo dt.optee=yes || echo dt.optee=no
for n in dwmmc@ff370000 dwmmc@ff380000 dwmmc@ff390000 nandc@ff3b0000 fiq-debugger serial@ff160000 dsi@ff450000 usb@ff300000; do
  echo "dt.status.$n=$(tr -d "\0" < $dt/$n/status 2>/dev/null || echo absent)"
done
rm=$dt/syscon@ff010000/reboot-mode
for m in $rm/mode-*; do echo "rebootmode.$(basename $m)=$(od -An -tx1 $m | tr -d " \n")"; done
echo "rebootmode.offset=$(od -An -tx1 $rm/offset | tr -d " \n")"
echo "kernel.release=$(uname -r)"
zcat /proc/config.gz | grep -E "^CONFIG_(RK_NAND|MMC_DW_ROCKCHIP|USB_DWC2|USB_DWC3|USB_GADGET|USB_CONFIGFS|USB_CONFIGFS_ACM|USB_CONFIGFS_RNDIS|USB_CONFIGFS_MASS_STORAGE|USB_CONFIGFS_F_FS|FIQ_DEBUGGER|REBOOT_MODE|SYSCON_REBOOT_MODE|KEXEC|MODULES|ARM_SCMI_PROTOCOL|ROCKCHIP_SIP|DRM_ROCKCHIP|ROCKCHIP_DW_MIPI_DSI|TOUCHSCREEN_GSL3673|DM_VERITY)=" | sed "s/^/config./"
echo "hw.memtotal_kb=$(grep MemTotal /proc/meminfo | tr -s " " | cut -d" " -f2)"
echo "hw.cpu_part=$(grep -m1 "CPU part" /proc/cpuinfo | cut -d: -f2 | tr -d " ")"
echo "storage.rknand0=$([ -b /dev/block/rknand0 ] && echo yes || echo no)"
mb=$(ls /dev/block | grep -E "^mmcblk[0-9]+$" | tr "\n" " " | sed "s/ $//")
echo "storage.mmcblk=${mb:-none}"
echo "storage.by_name=$(ls /dev/block/by-name | tr "\n" " " | sed "s/ $//")"
for h in /sys/class/mmc_host/mmc*; do
  cards=$(for c in $h/mmc*:*; do [ -e $c ] && cat $c/type; done | tr "\n" " " | sed "s/ $//")
  echo "storage.$(basename $h)=$(basename $(readlink -f $h/device)) ${cards:-empty}"
done
echo "usb.udc=$(ls /sys/class/udc | tr "\n" " " | sed "s/ $//")"
echo "net.wifi_on=$(settings get global wifi_on)"
echo "net.airplane=$(settings get global airplane_mode_on)"
echo "net.wifi_status=$(cmd wifi status 2>&1 | head -1)"
nets=$(cmd wifi list-networks 2>&1 | grep -vE "^(No networks|Network Id)" | grep .)
echo "net.saved_networks=$(echo "$nets" | grep -c .)"
# each saved network by id, the box's told by the hash of its SSID, the column
# between the id and the security type, and by being WPA2, so an open network
# taking its name is another
box=absent; others=""
IFS="
"
for line in $nets; do
  ssid=$(echo "$line" | sed -E "s/^[0-9]+ +//; s/ +[^ ]+ *$//")
  security=$(echo "$line" | sed -E "s/ +$//; s/.* //")
  hash=$(printf "%s" "$ssid" | sha256sum | cut -c1-64)
  if [ -n "__NETWORK_SHA256__" ] && [ "$hash.${security%%-*}" = "__NETWORK_SHA256__.wpa2" ]; then box=match
  else others="$others ${line%% *}"; fi
done
unset IFS
echo "net.box_network=$box"
echo "net.other_networks=${others# }"
w=$(dumpsys wifi)
echo "net.suggestions=$(echo "$w" | sed -n "/^WifiNetworkSuggestionsManager - Networks Begin/,/^WifiNetworkSuggestionsManager - Networks End/p" | grep -vc "^WifiNetworkSuggestionsManager - Networks")"
echo "net.passpoint=$(echo "$w" | sed -n "/^PasspointManager - Providers Begin/,/^PasspointManager - Providers End/p" | grep -vc "^PasspointManager - Providers")"
t=$(dumpsys tethering | sed -n "/^  Tether state:/,/^  Hardware offload:/p")
echo "net.tether_upstream=$(echo "$t" | grep -m1 "Current upstream interface(s):" | cut -d: -f2 | tr -d " ")"
# an interface tethering or serving a hotspot, never one merely available
echo "net.tethered=$(echo "$t" | grep -cE " - (TetheredState|LocalHotspotState) ")"
echo "net.adb_tcp_port=$(getprop service.adb.tcp.port)/$(getprop persist.adb.tcp.port)"
echo "net.wlan_subnet=$(ip -o -4 addr show wlan0 2>/dev/null | sed -nE "s/.* inet ([0-9]+[.][0-9]+[.][0-9]+)[.][0-9]+[/].*/\1/p" | head -1)"
for k in adb_wifi_enabled captive_portal_mode wifi_wakeup_enabled wifi_networks_available_notification_on ntp_server auto_time; do echo "setting.$k=$(settings get global $k)"; done
echo "android.epoch=$(date +%s)"
echo "net.gateway_routes=$(ip -o route show table all | grep -E "^default" | grep -c " via ")"
echo "net.global_addresses=$(ip -o addr | grep -c "scope global")"
echo "net.active_default=$(dumpsys connectivity | grep -m1 "^Active default network" | cut -d: -f2 | tr -d " ")"
echo "android.boot_count=$(settings get global boot_count)"
echo "android.home=$(cmd package resolve-activity --brief -a android.intent.action.MAIN -c android.intent.category.HOME | tail -1)"
echo "android.webview=$(dumpsys webviewupdate | sed -n "s/^ *Current WebView package (name, version): (\(.*\))$/\1/p")"
disabled=$(pm list packages -d --user 0)
installed=$(pm list packages --user 0)
for p in __PACKAGES__; do
  if ! echo "$installed" | grep -qx "package:$p"; then s=uninstalled
  elif echo "$disabled" | grep -qx "package:$p"; then s=disabled
  else s=enabled; fi
  echo "pkg.$p=$s"
  [ -n "$(pidof $p)" ] && echo "proc.$p=running" || echo "proc.$p=absent"
done
echo "pkg.update_like=$(pm list packages | cut -d: -f2 | grep -iE "update|ota|fota|recovery" | tr "\n" " " | sed "s/ $//")"
echo "android.adups_apk_sha256=$(sha256sum /product/priv-app/IncarFota/IncarFota.apk 2>/dev/null | cut -c1-64)"
