#!/bin/bash
# Builds the kiosk APK rootless in the pinned container, run by
# `just cli pidgeot/kiosk-build`, which passes every pin from
# `android/kiosk/kiosk.bsx` as the environment and the signing key, a base64
# PKCS#8 RSA key, on stdin.
#
#   android/kiosk/build.sh [--twice] [--write-verification-metadata]
#
# Gradle builds a fresh copy of this folder unsigned, its every dependency
# checked against gradle/verification-metadata.xml, then apksigner signs it
# with v2 and v3 signatures alone, deterministic for an RSA key, into
# out/kiosk/kiosk.apk. `--twice` builds a second time from nothing but the
# fetched inputs and refuses an APK that differs. `--write-verification-metadata`
# records the checksums of what the build resolves, the one way that file
# changes, written beside this script for review.
#
# exit 2: a missing pin or key, 3: an input failed its pin, 4: two builds differ
set -euo pipefail
repo=$(cd "$(dirname "$0")/../.." && pwd)
kiosk=$repo/android/kiosk
twice=false write_metadata=false
for arg in "$@"; do
	case $arg in
	--twice) twice=true ;;
	--write-verification-metadata) write_metadata=true ;;
	*) echo "refused: unknown argument $arg" >&2; exit 2 ;;
	esac
done
. "$repo/images/container.sh"
pin_container kiosk "$kiosk/container" "" CONTAINER_BASE DEBIAN_SNAPSHOT
require_pins GRADLE_URL GRADLE_VERSION GRADLE_SHA256 \
	ANDROID_PLATFORM_URL ANDROID_PLATFORM_VERSION ANDROID_PLATFORM_SHA256 \
	ANDROID_BUILD_TOOLS_URL ANDROID_BUILD_TOOLS_VERSION ANDROID_BUILD_TOOLS_SHA256

if ! $write_metadata && [ ! -f "$kiosk/gradle/verification-metadata.xml" ]; then
	echo "refused: no gradle/verification-metadata.xml, so Gradle would check nothing; record it with --write-verification-metadata" >&2
	exit 2
fi

# the key is read once and held in memory, reaching each build on its stdin
key=$(cat)
[ -n "$key" ] || { echo "refused: no signing key on stdin" >&2; exit 2; }

out=$repo/out/kiosk
mkdir -p "$out/dl" "$out/gradle-home"

# fetch <url> <sha256 pin name>: the pinned file in out/kiosk/dl unless cached, refusing one that
# does not match its pin before anything reads it
fetch() {
	local url=$1 pin=$2 dest
	dest=$out/dl/$(basename "$url")
	if [ ! -f "$dest" ]; then
		curl -fsSL -o "$dest.part" "$url" || { echo "refused: cannot fetch $url" >&2; exit 3; }
		mv "$dest.part" "$dest"
	fi
	if ! echo "${!pin}  $dest" | sha256sum -c --quiet >/dev/null 2>&1; then
		echo "refused: $dest does not match $pin, remove it to fetch it again" >&2
		exit 3
	fi
	echo "$dest"
}

# unpack <zip> <dest>: the zip's one top folder as dest, once
unpack() {
	local zip=$1 dest=$2 tmp
	[ -d "$dest" ] && return
	tmp=$(mktemp -d "$out/unpack.XXXXXX")
	unzip -q "$zip" -d "$tmp"
	mkdir -p "$(dirname "$dest")"
	mv "$tmp"/* "$dest"
	rmdir "$tmp"
}

# Gradle and the SDK, each a pinned file unpacked where its version names it
gradle=$out/gradle-$GRADLE_VERSION
sdk=$out/sdk
unpack "$(fetch "$GRADLE_URL" GRADLE_SHA256)" "$gradle"
platform=$sdk/platforms/android-$ANDROID_PLATFORM_VERSION
unpack "$(fetch "$ANDROID_PLATFORM_URL" ANDROID_PLATFORM_SHA256)" "$platform"
# the build tools under the full revision their source.properties names, ie 37.0.0 for r37
unpack "$(fetch "$ANDROID_BUILD_TOOLS_URL" ANDROID_BUILD_TOOLS_SHA256)" "$out/build-tools-$ANDROID_BUILD_TOOLS_VERSION"
tools_revision=$(sed -n 's/^Pkg.Revision=//p' "$out/build-tools-$ANDROID_BUILD_TOOLS_VERSION/source.properties")
tools=$sdk/build-tools/$tools_revision
if [ ! -d "$tools" ]; then
	rm -rf "$out/tools.part"
	mkdir -p "$sdk/build-tools"
	cp -r "$out/build-tools-$ANDROID_BUILD_TOOLS_VERSION" "$out/tools.part"
	mv "$out/tools.part" "$tools"
fi

# package_xml <dir> <path> <type details> <revision> <name>: the record sdkmanager writes beside a
# package it installs, without which AGP takes the package for missing and tries to fetch it
package_xml() {
	cat >"$1/package.xml" <<-EOF
		<?xml version="1.0" encoding="UTF-8"?>
		<ns2:repository xmlns:ns2="http://schemas.android.com/repository/android/common/02" xmlns:ns5="http://schemas.android.com/repository/android/generic/02" xmlns:ns6="http://schemas.android.com/sdk/android/repo/repository2/04">
		  <localPackage path="$2" obsolete="false">
		    $3
		    <revision>$4</revision>
		    <display-name>$5</display-name>
		  </localPackage>
		</ns2:repository>
	EOF
}
# prop <key>: a platform's own source.properties value
prop() { sed -n "s/^$1=//p" "$platform/source.properties"; }
package_xml "$platform" "platforms;android-$ANDROID_PLATFORM_VERSION" \
	"<type-details xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xsi:type=\"ns6:platformDetailsType\"><api-level>$(prop AndroidVersion.ApiLevel)</api-level><codename></codename><extension-level>$(prop AndroidVersion.ExtensionLevel)</extension-level><base-extension>$(prop AndroidVersion.IsBaseSdk)</base-extension><layoutlib api=\"$(prop Layoutlib.Api)\"/></type-details>" \
	"<major>$(prop Pkg.Revision)</major>" "Android SDK Platform $ANDROID_PLATFORM_VERSION"
IFS=. read -r major minor micro <<<"$tools_revision"
package_xml "$tools" "build-tools;$tools_revision" \
	"<type-details xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xsi:type=\"ns5:genericDetailsType\"/>" \
	"<major>$major</major><minor>$minor</minor><micro>$micro</micro>" "Android SDK Build-Tools $major"

ensure_container
in_container() {
	"${container_run_as_user[@]}" -i \
		-e ANDROID_HOME="$sdk" -e GRADLE_USER_HOME="$out/gradle-home" \
		-v "$out:$out" -v "$kiosk:/src:ro" "$container_image" "$@"
}

# build <n>: a fresh copy built and signed into out/kiosk/build-<n>/kiosk.apk
build() {
	local work=$out/build-$1
	local gradle_args=(--no-daemon --console=plain --max-workers=2 --quiet
		"-Pkiosk.platform=$ANDROID_PLATFORM_VERSION" "-Pkiosk.buildTools=$tools_revision")
	$write_metadata && gradle_args+=(--write-verification-metadata sha256)
	rm -rf "$work"
	mkdir -p "$work"
	in_container bash -euo pipefail -c '
		work=$1 gradle=$2 tools=$3; shift 3
		cp -r /src/. "$work/src"
		cd "$work/src"
		"$gradle/bin/gradle" "$@" assembleRelease
		# a tmpfs of this container alone, gone with it
		(umask 077; base64 -d > /dev/shm/key.pk8)
		"$tools/apksigner" sign --key /dev/shm/key.pk8 --cert /src/signing.pem \
			--v1-signing-enabled false --v2-signing-enabled true --v3-signing-enabled true \
			--out "$work/kiosk.apk" build/outputs/apk/release/kiosk-release-unsigned.apk
		"$tools/apksigner" verify "$work/kiosk.apk"
	' build "$work" "$gradle" "$tools" "${gradle_args[@]}" <<<"$key"
	if $write_metadata; then
		cp "$work/src/gradle/verification-metadata.xml" "$kiosk/gradle/verification-metadata.xml"
	fi
}

build 1
if $twice; then
	write_metadata=false
	build 2
	if ! cmp -s "$out/build-1/kiosk.apk" "$out/build-2/kiosk.apk"; then
		echo "refused: two builds differ, out/kiosk/build-1 and build-2 hold both" >&2
		exit 4
	fi
fi
cp "$out/build-1/kiosk.apk" "$out/kiosk.apk.part"
mv "$out/kiosk.apk.part" "$out/kiosk.apk"
echo "built out/kiosk/kiosk.apk, sha256 $(sha256sum "$out/kiosk.apk" | cut -d' ' -f1)"
