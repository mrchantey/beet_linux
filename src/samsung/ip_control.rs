use beet::prelude::*;

/// Samsung's IP Control, the TV's own LAN API: JSON-RPC 2.0 over https on
/// port 1516 (1515 before the 2020 models), enabled by **Expert Settings >
/// IP Remote** and, to wake from standby, **Power On with Mobile**.
///
/// The port serves a self-signed certificate, so every request is pinned to
/// its key ([`PeerTrust::PinnedKey`]). A call carries the token
/// `createAccessToken` granted, which the TV asks its user to allow on
/// screen while it is on.
#[derive(Debug, Clone)]
pub struct IpControl {
	address: SmolStr,
	key: PublicKeyPin,
}

/// The TV's power as IP Control reports and sets it, which, unlike the
/// device info's `PowerState`, follows the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TvPower {
	/// The screen is on.
	On,
	/// In standby, the network still up.
	Off,
}

impl TvPower {
	/// The word IP Control's `powerControl` speaks, ie `powerOn`.
	pub fn as_ip_control(&self) -> &'static str {
		match self {
			Self::On => "powerOn",
			Self::Off => "powerOff",
		}
	}

	/// The power a `powerControl` result reports.
	fn of_result(result: Value) -> Result<Self> {
		match result
			.get("power")
			.ok_or_else(|| bevyhow!("`powerControl` reported no `power`"))?
			.as_str()?
		{
			"powerOn" => Self::On.xok(),
			"powerOff" => Self::Off.xok(),
			other => {
				bevybail!("IP Control reported an unknown power `{other}`")
			}
		}
	}
}

impl core::fmt::Display for TvPower {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match self {
			Self::On => write!(f, "on"),
			Self::Off => write!(f, "off"),
		}
	}
}

impl IpControl {
	/// The port 2020 and later models serve IP Control on.
	pub const PORT: u16 = 1516;

	/// IP Control at `address`, its certificate pinned to `key`.
	pub fn new(address: SmolStr, key: PublicKeyPin) -> Self {
		Self { address, key }
	}

	/// Learn the key the TV at `address` presents on IP Control's port,
	/// trusting it on first use: run it on a network you trust.
	pub async fn probe_key(address: &str) -> Result<PublicKeyPin> {
		PublicKeyPin::probe(address, Self::PORT).await
	}

	/// Ask the TV for a token, which waits on its user allowing it on the
	/// screen, so the TV must be on.
	pub async fn create_access_token(&self) -> Result<SecretValue> {
		self.send(
			value!({ "jsonrpc": "2.0", "id": 1, "method": "createAccessToken" }),
		)
		.await?
		.get("AccessToken")
		.and_then(|token| token.as_str().ok())
		.map(SecretValue::new)
		.ok_or_else(|| bevyhow!("the TV granted no `AccessToken`"))
	}

	/// The power, as the screen has it.
	pub async fn power(&self, token: &SecretValue) -> Result<TvPower> {
		self.call(token, "powerControl", value!({}))
			.await?
			.xmap(TvPower::of_result)
	}

	/// Switch the power, answering the power the TV reports after.
	pub async fn set_power(
		&self,
		token: &SecretValue,
		power: TvPower,
	) -> Result<TvPower> {
		self.call(
			token,
			"powerControl",
			value!({ "power": power.as_ip_control() }),
		)
		.await?
		.xmap(TvPower::of_result)
	}

	/// Call `method` with `params`, the token added to them.
	async fn call(
		&self,
		token: &SecretValue,
		method: &str,
		mut params: Value,
	) -> Result<Value> {
		params.insert("AccessToken", token.expose())?;
		self.send(
			value!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }),
		)
		.await
	}

	/// Send one JSON-RPC request, answering its `result`, an error refused
	/// with its code and message.
	async fn send(&self, body: Value) -> Result<Value> {
		let text =
			Request::post(format!("https://{}:{}/", self.address, Self::PORT))
				.with_trust(PeerTrust::PinnedKey(self.key.clone()))
				.with_header_raw("accept", "application/json")
				.with_body(body.to_json_string())
				.with_content_type(MediaType::Json)
				.send()
				.await?
				.into_result()
				.await?
				.text()
				.await?;
		Self::result_of(&text)
	}

	/// A JSON-RPC response's `result`, an error refused with its message and
	/// code, which the TV sends under `error` or as the whole response.
	fn result_of(text: &str) -> Result<Value> {
		let response = Value::parse_json(text)?;
		let error = response.get("error").or_else(|| {
			(response.get("code").is_some() && response.get("result").is_none())
				.then_some(&response)
		});
		if let Some(error) = error {
			bevybail!(
				"IP Control refused the request: {} ({})",
				error
					.get("message")
					.map(Value::to_json_string)
					.unwrap_or_default(),
				error
					.get("code")
					.map(Value::to_json_string)
					.unwrap_or_default(),
			);
		}
		response
			.get("result")
			.cloned()
			.ok_or_else(|| bevyhow!("IP Control answered no `result`: {text}"))
	}
}

#[cfg(test)]
mod test {
	use super::*;

	#[beet::test]
	fn reads_results_and_errors() {
		IpControl::result_of(
			r#"{"jsonrpc":"2.0","id":"1","result":{"power":"powerOn"}}"#,
		)
		.unwrap()
		.xmap(TvPower::of_result)
		.unwrap()
		.xpect_eq(TvPower::On);
		// an error under `error`
		IpControl::result_of(r#"{"jsonrpc":"2.0","id":"1","error":{"code":-32601,"message":"Method not found"}}"#)
			.unwrap_err()
			.to_string()
			.xpect_contains("Method not found");
		// and as the whole response, as a malformed request is answered
		IpControl::result_of(r#"{"code": -32700, "message": "Parse error"}"#)
			.unwrap_err()
			.to_string()
			.xpect_contains("Parse error");
	}
}
