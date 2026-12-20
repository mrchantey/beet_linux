# Samsung TV

Model: QA55Q70CAW

Settings -> All Settings -> Connections -> Network -> Expert Settings

- power on with mobile: true
- ip remote: true


## Control over the LAN

The TV answers Samsung's IP Control, JSON-RPC over https on port `1516`, in standby too, its `powerControl` switching the screen on and off. Its certificate is self-signed, so every request is pinned to the key it presents (`PeerTrust::PinnedKey`). The `KEY_POWER` remote key on the websocket API (port `8002`) only toggles, and from standby wakes the TV with its screen dark, while the device info's `PowerState` (`http://<tv>:8001/api/v2/`) then reads `on`, so neither is used. Wake-on-LAN does not wake it from network standby.

The unit is its operator's, declared in their own entry with its address and the secrets record holding its token, never in this repository:

```html
<Route path="tv">
	<TizenTv address="192.168.1.20" ip_control_key="sha256//.." ip_control_token="SAMSUNG_TV_TOKEN">
		<TvInfo/>
		<TvPair/>
		<TvPowerOn/>
		<TvPowerOff/>
	</TizenTv>
</Route>
```

`tv/pair`, with the TV on, learns the key and asks for a token, which its user allows on screen. It answers the token for `secrets/set` and logs the key for `ip_control_key`.
