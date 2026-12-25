# The kiosk APK

GeckoView showing one page, full screen and HTTPS only, every request through an authenticated CONNECT proxy, HOME on a board's stock Android. It has no other UI. A Frameo frame's system WebView is Chromium 113 signed with the vendor's keys and cannot be updated, so a page that loads images from other hosts runs here instead, updated by reinstalling this APK.

```sh
just cli pidgeot/kiosk-build --twice     # build and sign it twice, refusing two that differ
```

Installing it and serving it a proxy need the frame's own credentials, so they run from its operator's entry, which depends on this repository's package and mounts `{Provision}` and `{KioskProxy}` as routes under the board's and this app's documents, ie a route `frame`:

```sh
just cli --entry=<operator entry> frame/provision --apk=out/kiosk/kiosk.apk --url=<page> --proxy=192.168.4.1:8342   # dry run
just cli --entry=<operator entry> frame/kiosk-proxy --execute   # serve it a proxy from this machine over adb reverse
```

## What reaches the app

Nothing is built in. Provisioning starts `KioskActivity` with the page, the proxy (an IPv4 literal, since the board resolves no names) and the credential as `am start` extras, `url`, `proxy_host`, `proxy_port`, `proxy_username` and `proxy_password`, and the app keeps the last complete set in its private preferences, so a launch as HOME shows the same page. A new proxy restarts the app, since Gecko reads its proxy once, from the prefs file the app writes before the runtime starts (`GeckoRuntimeSettings.Builder.configFilePath`, read in release builds). The app answers the proxy's `407` in `PromptDelegate.onAuthPrompt` when the challenge is the proxy's and has not already failed, so a wrong credential never loops, and dismisses every other prompt.

HOME is the alias `com.android.launcher3.Home`, not `KioskActivity` itself. Pidgeot's framework keeps the boot animation on screen until an activity whose component name holds `net.frameo.frame`, `com.housebrain.album`, `com.android.launcher3` or `com.zeasn.frame` draws, so a HOME under any other name stays hidden behind it. When it draws, the same framework code also turns on auto-rotation.

The credential is the `kiosk` user's in the `proxy` realm, the password the record `KIOSK_PROXY_PASSWORD` of the operator's secrets document, the same value as the box's `BOX_PROXY_PASSWORD` in beet_esp.

## The build

`build.sh` runs Gradle in the container `Containerfile` describes, a JDK over the pinned Debian base and snapshot, with Gradle and the Android SDK platform and build tools as files `kiosk.bsx` pins by sha256. Every other input, AGP, GeckoView and both their closures, resolves only from the repositories `settings.gradle` names, `org.mozilla` only from Mozilla's, each checked against `gradle/verification-metadata.xml`. That file changes only by `kiosk-build --write-verification-metadata`, which records what the build resolves for review.

The APK is the same bytes every build, which `--twice` checks by building again from a fresh copy:

- AGP's known leaks are off: the ART profile tasks, dependency info and VCS info.
- Gradle runs with no daemon, cache or parallel task order, and a fixed worker count.
- Gradle builds it unsigned, and `apksigner` signs it with v2 and v3 signatures alone. Android 11 needs no v1, and an RSA signature carries no timestamp or randomness.

The signing key is the secrets record `KIOSK_SIGNING_KEY`, a base64 PKCS#8 RSA key, its certificate `signing.pem`. The route writes it to the script's stdin, which writes it into the container's own tmpfs, so it never lands on disk. Android refuses an update signed by another key, so a new key means uninstalling the kiosk first.
