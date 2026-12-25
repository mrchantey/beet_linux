# Samsung TV

Model: QA55Q70CAW, a 2023 55" QLED on Tizen 7.0, platform `23_NKM2_QTV_T09`. It has a 4K 120 Hz panel, four HDMI inputs that all take 4K120, eARC, Anynet+ (HDMI-CEC), 20 W stereo speakers and far-field microphones. The Australian spec sheet lists no RS-232 (EX-LINK).

Settings -> All Settings -> Connections -> Network -> Expert Settings

- power on with mobile: true
- ip remote: true

## What it is

Unlike [pidgeot](../pidgeot/README.md), nothing of ours runs below the vendor's OS. No public root, loader or alternative OS exists for 2023 sets: `tiz0wn` reaches 2020 sets only, `samsung-tv-unlock` Tizen 6.0 only, and developer mode's `sdb shell` is blocked on retail firmware. Factory reset is the only recovery. So the TV is a peripheral a beet runtime drives, never a board it runs on.

| Gate | Finding | Seen on |
| --- | --- | --- |
| Unsigned boot | none public, the vendor holds the chain | 2023 sets |
| Console | no EX-LINK on the Australian model | this model's spec sheet |
| Recovery | factory reset only | |
| Runs a Beet platform | no, a sideloaded web app at most | |
| Offline | HDMI, tuner, USB and the LAN APIs work, Smart Hub and apps do not | 2023 sets |

## Control over the LAN

The TV answers Samsung's IP Control, JSON-RPC over https on port `1516`, in standby too, its `powerControl` switching the screen on and off. Its certificate is self-signed, so every request is pinned to the key it presents (`PeerTrust::PinnedKey`). The `KEY_POWER` remote key on the websocket API (port `8002`) only toggles, and from standby wakes the TV with its screen dark, while the device info's `PowerState` (`http://<tv>:8001/api/v2/`) then reads `on`, so neither is used. Wake-on-LAN does not wake it from network standby.

Samsung publishes no method list. The names come from the community's [protocol reference](https://github.com/TheFab21/ha-samsungtv-smart/blob/HEAD/IP_Control_Protocol_Reference.md), most of them measured on Frames and 2024 or later sets. On this unit every verb below answers except `volume`, which the TV refuses with `-32002` while its sound goes to an external speaker (`speaker` reads `optical`). `getTVStates` reports `inputSource`, `volume`, `mute`, `pictureMode`, `soundMode` and `speakerSelect`. On HDMI the picture mode reads its name, ie `Standard`, and on the tuner or home screen a generated id, `Gen_327705`, which no set accepts. Leaving the browser with `exit` returns to the `TV` input, not the one shown before.

The unit is its operator's, declared in their own entry with its address and the secrets record holding its token, never in this repository:

```html
<Route path="tv">
	<TizenTv address="192.168.1.20" ip_control_key="sha256//.." ip_control_token="SAMSUNG_TV_TOKEN">
		<Route path="info" {TvInfo}/>
		<Route path="pair" {TvPair}/>
		<Route path="power-on" {TvPowerOn}/>
		<Route path="power-off" {TvPowerOff}/>
		<Route path="volume" {TvVolume}/>
		<Route path="input" {TvInput}/>
		<Route path="picture" {TvPicture}/>
		<Route path="press" {TvPress}/>
		<Route path="open" {TvOpen}/>
	</TizenTv>
</Route>
```

`tv/pair`, with the TV on, learns the key and asks for a token, which its user allows on screen. It answers the token for `secrets/set/SAMSUNG_TV_TOKEN --role=env_var`, the role that loads it where the verbs read it, and logs the key for `ip_control_key`. The TV holds one token, so pairing again revokes the last, which IP Control then refuses as a bare `-32700` parse error.

| Verb | Method | Does |
| --- | --- | --- |
| `info` | device info, `powerControl`, `getTVStates` | model, OS, power, and while on the input, volume, mute and picture, sound and speaker modes |
| `power-on`, `power-off` | `powerControl` | switch the screen |
| `volume --level=0..100 --mute=true` | `directVolumeControl`, `muteControl` | set either, refused while the sound goes to an external speaker |
| `input --source=hdmi1` | `inputSourceControl` | `tv` or `hdmi1` to `hdmi4` |
| `picture --mode=filmmakermode` | `pictureModeControl` | `dynamic`, `standard`, `movie`, `filmmakermode`, `eco` |
| `press --key=down --key=enter` | `remoteKeyControl` | keys in order, power excluded |
| `open --url=..` | `directAccessControl` | a page in the TV's own browser |

Other services answer on the LAN. DIAL on `8080` (described at `7678/nservice/`) launches the vendor's apps. The websocket remote on `8002` adds text entry and launching an app by id. The Samsung UPnP servers on `7678`, `8187` and `9110` advertise no media renderer at a guessable path. SmartThings is cloud only and now paid, so it has no place here.

## Beyond control

The TV either shows a box's output or runs a guest web app. Both keep it on a segment whose only gateway is a box of ours, as pidgeot's network is.

As a panel, a Linux box on HDMI runs the beet runtime and the TV only shows it. With **Start with Smart Hub Home** off the TV powers on to its last input. Naming that input `PC` with **Input Signal Plus** on gives 4:4:4 chroma, and Game Mode gives low lag. A Raspberry Pi 4 or 5 sends CEC itself (`cec-ctl`), while an Intel box needs a USB CEC adapter. A Pi tops out at 4K60. The source banner cannot be hidden on a consumer set.

As a kiosk, a packaged `.wgt` loads its page from the box, installed in developer mode (`apps2samsung-cli` needs no Tizen Studio). Tizen 7 TVs take only a Samsung certificate, an author certificate under `Samsung Author CA Class` (valid to 2030-02) and a distributor certificate bound to the TV's DUID under `VD DEVELOPER Public CA Class` (valid to 2029-12), issued once by Samsung's signing service against a Samsung account. The 2027-01-01 expiry of the `Tizen Developers CA` is the signage route's, not this one. Its web engine is Chromium M94. A hosted app, one only redirecting to a page, loses every Tizen API. Home always returns to Smart Hub, **Autorun Last App** is unconfirmed for a sideload, and a firmware update or factory reset removes developer mode and the app.

Updates have installed with auto update off, so only a segment with no route out keeps the firmware as it is. Before isolating it, turn off **Viewing Information Services** (ACR, which also fingerprints HDMI input) and **Interest-Based Advertising**, and set the clock by hand. Never change the service menu's region, model or panel settings, which have bricked sets.
