use crate::prelude::*;
use beet::prelude::*;

/// Reads the TV: its model and OS from the device info, and the power its
/// IP Control reports where paired. Changes nothing.
#[action(route = "info")]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
pub async fn TvInfo(cx: ActionContext<RequestParts>) -> Result<String> {
	let tv = TizenTv::of(&cx.caller).await?;
	let device = tv.device_info().await?;
	let field = |key: &str| {
		device
			.get(key)
			.and_then(|value| value.as_str().ok())
			.unwrap_or("unknown")
			.to_string()
	};
	let power = match tv.ip_control() {
		Ok(ip_control) => {
			let token = tv.token(&cx.caller).await?;
			ip_control.power(&token).await?.to_string()
		}
		Err(_) => "unknown, IP Control unpaired".to_string(),
	};
	format!(
		"model       {}\nos          {}\npower       {power}\n",
		field("modelName"),
		field("OS"),
	)
	.xok()
}

/// Pairs with the TV's IP Control: learns the key its port presents,
/// trusting it on first use, then asks the TV for a token, which its user
/// allows on screen, so the TV must be on.
///
/// Answers the token alone, for the record the TV declares, ie piped to
/// `secrets/set`, and logs the key for its `ip_control_key`. A declared key
/// the TV no longer presents is refused: a reset TV, or another answering.
#[action(route = "pair")]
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

/// Turns the TV on from standby through IP Control.
#[action(route = "power-on")]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
pub async fn TvPowerOn(cx: ActionContext<RequestParts>) -> Result<String> {
	TizenTv::of(&cx.caller)
		.await?
		.set_power(&cx.caller, TvPower::On)
		.await?
		.xmap(|power| format!("{power}\n"))
		.xok()
}

/// Puts the TV into standby through IP Control, its network still up.
#[action(route = "power-off")]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
pub async fn TvPowerOff(cx: ActionContext<RequestParts>) -> Result<String> {
	TizenTv::of(&cx.caller)
		.await?
		.set_power(&cx.caller, TvPower::Off)
		.await?
		.xmap(|power| format!("{power}\n"))
		.xok()
}
