use crate::prelude::*;
use beet::prelude::*;

/// Reads the TV: its model, OS and developer mode from the device info and,
/// where paired, its power from IP Control and, while on, its input, volume,
/// mute, picture and sound modes. Changes nothing.
#[action(exchange)]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
pub async fn TvInfo(cx: ActionContext<RequestParts>) -> Result<String> {
	let tv = TizenTv::of(&cx.caller).await?;
	let device = tv.device_info().await?;
	let mut out = format!(
		"model       {}\nos          {}\n",
		field_text(&device, "modelName"),
		field_text(&device, "OS"),
	);
	out.push_str(&match TizenTv::developer_host(&device) {
		None => "developer   off\n".to_string(),
		Some(host) if host == tv.local_address()? => {
			format!("developer   on, for this host, {host}\n")
		}
		Some(host) => format!("developer   on, for another host, {host}\n"),
	});
	if tv.ip_control_key.is_none() {
		out.push_str("power       unknown, IP Control unpaired\n");
		return out.xok();
	}
	let ip_control = tv.ip_control(&cx.caller).await?;
	let power = ip_control.power().await?;
	out.push_str(&format!("power       {power}\n"));
	if power == TvPower::On {
		// the fields vary by model, so a state the TV omits is left out
		let states = ip_control.states().await?;
		for (label, key) in [
			("input", "inputSource"),
			("volume", "volume"),
			("mute", "mute"),
			("picture", "pictureMode"),
			("sound", "soundMode"),
			("speaker", "speakerSelect"),
		] {
			if states.get(key).is_some() {
				out.push_str(&format!(
					"{label:<12}{}\n",
					field_text(&states, key)
				));
			}
		}
	}
	out.xok()
}

/// Pairs with the TV's IP Control: learns the key its port presents,
/// trusting it on first use, then asks the TV for a token, which its user
/// allows on screen, so the TV must be on.
///
/// Answers the token alone, for the record the TV declares, ie piped to
/// `secrets/set`, and logs the key for its `ip_control_key`. A declared key
/// the TV no longer presents is refused: a reset TV, or another answering.
/// The TV holds one token, so pairing revokes the last.
#[action(exchange)]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
pub async fn TvPair(cx: ActionContext<RequestParts>) -> Result<String> {
	let tv = TizenTv::of(&cx.caller).await?;
	let key = IpControl::probe_key(&tv.address).await?;
	if let Some(declared) = &tv.ip_control_key
		&& *declared != key
	{
		bevybail!(
			"the TV presents the key `{key}`, not the declared `{declared}`: \
			 a reset TV, or another device answering at `{}`",
			tv.address
		);
	}
	info!("press Allow on the TV to grant the token");
	let token = IpControl::new(tv.address.clone(), key.clone())
		.create_access_token()
		.await?;
	info!(
		"paired: declare ip_control_key=\"{key}\" and store the token in the `{}` record",
		tv.ip_control_token
	);
	format!("{}\n", token.expose()).xok()
}

/// Turns the TV on from standby through IP Control. Slotted within a
/// [`TizenKiosk`] it then brings the kiosk to the front, which the TV does by
/// itself only where the kiosk was the last thing shown.
#[action(exchange)]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
pub async fn TvPowerOn(cx: ActionContext<RequestParts>) -> Result<String> {
	/// How long a waking TV may refuse sdb.
	const WAKING: Duration = Duration::from_secs(45);
	let power = set_power(&cx.caller, TvPower::On).await?;
	let Ok(kiosk) = TizenKiosk::of(&cx.caller).await else {
		return power.xok();
	};
	let tv = TizenTv::of(&cx.caller).await?;
	let woken = Instant::now();
	while let Err(error) = kiosk.open(&tv).await {
		if woken.elapsed() > WAKING {
			return Err(error);
		}
		time_ext::sleep_secs(2).await;
	}
	format!("{power}launched {}\n", kiosk.application()).xok()
}

/// Puts the TV into standby through IP Control, its network still up.
#[action(exchange)]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
pub async fn TvPowerOff(cx: ActionContext<RequestParts>) -> Result<String> {
	set_power(&cx.caller, TvPower::Off).await
}

/// Sets the volume or the mute, answering each as the TV then reports it.
/// `info` reads both. The TV refuses either while its sound goes to an
/// external speaker, `info`'s `speaker`.
#[action(exchange)]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
pub async fn TvVolume(
	/// The volume, 0 to 100.
	#[param]
	level: Option<u8>,
	/// Mute with `true`, unmute with `false`.
	#[param]
	mute: Option<bool>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	if level.is_none() && mute.is_none() {
		bevybail!("pass `--level` or `--mute`, `info` reads both");
	}
	if let Some(level) = level
		&& level > 100
	{
		bevybail!("`--level` is 0 to 100, not {level}");
	}
	let ip_control = paired(&cx.caller).await?;
	let mut out = String::new();
	if let Some(level) = level {
		let reported = ip_control.set(TvSetting::Volume, level).await?;
		out.push_str(&format!("volume      {}\n", value_text(&reported)));
	}
	if let Some(mute) = mute {
		let reported = ip_control
			.set(TvSetting::Mute, if mute { "muteOn" } else { "muteOff" })
			.await?;
		out.push_str(&format!("mute        {}\n", value_text(&reported)));
	}
	out.xok()
}

/// Switches the input, ie to the HDMI port a box drives the panel from.
#[action(exchange)]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
pub async fn TvInput(
	/// The input to show.
	#[param]
	source: TvSource,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	set_text(&cx.caller, TvSetting::Source, source.as_ip_control()).await
}

/// Sets the picture mode, ie `--mode=filmmakermode` to turn the TV's
/// processing off for a box's own output.
#[action(exchange)]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
pub async fn TvPicture(
	/// The picture mode.
	#[param]
	mode: TvPictureMode,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	set_text(&cx.caller, TvSetting::PictureMode, mode.as_ip_control()).await
}

/// Presses remote keys in the order given, ie
/// `--key=down --key=down --key=enter`.
#[action(exchange)]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
pub async fn TvPress(
	/// A key to press, repeated for a sequence.
	#[param]
	key: Vec<TvKey>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	if key.is_empty() {
		bevybail!("pass at least one `--key`");
	}
	let ip_control = paired(&cx.caller).await?;
	for key in &key {
		ip_control.press(*key).await?;
	}
	format!("pressed {}\n", key.len()).xok()
}

/// Opens a page in the TV's own browser, nothing installed.
#[action(exchange)]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
pub async fn TvOpen(
	/// The page to open, ie `http://192.168.1.10:8080`.
	#[param]
	url: String,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	paired(&cx.caller).await?.open_url(&url).await?;
	format!("opened {url}\n").xok()
}

/// The IP Control of the nearest [`TizenTv`] at or above `entity`, paired.
async fn paired(entity: &AsyncEntity) -> Result<IpControl> {
	TizenTv::of(entity).await?.ip_control(entity).await
}

/// Switch the power, answering it as the TV then reports it.
async fn set_power(entity: &AsyncEntity, power: TvPower) -> Result<String> {
	paired(entity)
		.await?
		.set_power(power)
		.await?
		.xmap(|power| format!("{power}\n"))
		.xok()
}

/// Set `setting` to `value`, answering it as the TV then reports it.
async fn set_text(
	entity: &AsyncEntity,
	setting: TvSetting,
	value: &str,
) -> Result<String> {
	paired(entity)
		.await?
		.set(setting, value)
		.await?
		.xmap(|reported| format!("{}\n", value_text(&reported)))
		.xok()
}

/// `object`'s `key` as text, `unknown` where absent.
fn field_text(object: &Value, key: &str) -> String {
	object
		.get(key)
		.map(value_text)
		.unwrap_or_else(|| "unknown".to_string())
}

/// A reported value as text, a string unquoted.
fn value_text(value: &Value) -> String {
	value
		.as_str()
		.map(str::to_string)
		.unwrap_or_else(|_| value.to_json_string())
}
