use crate::prelude::*;
use beet::prelude::*;

/// Samsung's IP Control, the TV's own LAN API: JSON-RPC 2.0 over https on
/// port 1516 (1515 before the 2020 models), enabled by **Expert Settings >
/// IP Remote** and, to wake from standby, **Power On with Mobile**.
///
/// The port serves a self-signed certificate, so every request is pinned to
/// its key ([`PeerTrust::PinnedKey`]). A call carries the token
/// `createAccessToken` granted, which the TV asks its user to allow on
/// screen while it is on. The TV holds one token at a time, so pairing again
/// revokes the last, which it then refuses as a bare parse error (`-32700`).
///
/// Samsung publishes no method list: the names here are the community's,
/// gathered in `ha-samsungtv-smart`'s protocol reference.
#[derive(Debug, Clone)]
pub struct IpControl {
	address: SmolStr,
	key: PublicKeyPin,
	token: Option<SecretValue>,
}

impl IpControl {
	/// The port 2020 and later models serve IP Control on.
	pub const PORT: u16 = 1516;

	/// IP Control at `address`, its certificate pinned to `key`, unpaired:
	/// only [`Self::create_access_token`] answers until [`Self::with_token`].
	pub fn new(address: SmolStr, key: PublicKeyPin) -> Self {
		Self {
			address,
			key,
			token: None,
		}
	}

	/// Pair it with the token `createAccessToken` granted.
	pub fn with_token(mut self, token: SecretValue) -> Self {
		self.token = Some(token);
		self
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
	pub async fn power(&self) -> Result<TvPower> {
		TvPower::from_ip_control(&self.get(TvSetting::Power).await?)
	}

	/// Switch the power, answering the power the TV reports after.
	pub async fn set_power(&self, power: TvPower) -> Result<TvPower> {
		TvPower::from_ip_control(
			&self.set(TvSetting::Power, power.as_ip_control()).await?,
		)
	}

	/// Read `setting`.
	pub async fn get(&self, setting: TvSetting) -> Result<Value> {
		self.call(setting.method(), value!({}))
			.await?
			.xmap(|result| Self::field_of(setting, result))
	}

	/// Set `setting` to `value`, answering the value the TV reports after.
	pub async fn set(
		&self,
		setting: TvSetting,
		value: impl Into<Value>,
	) -> Result<Value> {
		let mut params = value!({});
		params.insert(setting.field(), value)?;
		self.call(setting.method(), params)
			.await?
			.xmap(|result| Self::field_of(setting, result))
	}

	/// The TV's state in one read, `getTVStates`: its `inputSource`,
	/// `volume`, `mute`, `pictureMode`, `soundMode`, `speakerSelect` and
	/// `pictureSize`, the fields varying by model.
	pub async fn states(&self) -> Result<Value> {
		self.call("getTVStates", value!({})).await
	}

	/// Press a remote key.
	pub async fn press(&self, key: TvKey) -> Result<()> {
		self.call(
			"remoteKeyControl",
			value!({ "remoteKey": key.as_ip_control() }),
		)
		.await?;
		Ok(())
	}

	/// Open `url` in the TV's own browser.
	pub async fn open_url(&self, url: &str) -> Result<()> {
		self.call(
			"directAccessControl",
			value!({ "applicationName": "webBrowser", "url": url }),
		)
		.await?;
		Ok(())
	}

	/// The field `setting` reports in a method's result.
	fn field_of(setting: TvSetting, result: Value) -> Result<Value> {
		result.get(setting.field()).cloned().ok_or_else(|| {
			bevyhow!(
				"`{}` reported no `{}`: {}",
				setting.method(),
				setting.field(),
				result.to_json_string()
			)
		})
	}

	/// Call `method` with `params`, the token added to them, refusing an
	/// unpaired IP Control.
	async fn call(&self, method: &str, mut params: Value) -> Result<Value> {
		let token = self.token.as_ref().ok_or_else(|| {
			bevyhow!("IP Control at `{}` is unpaired", self.address)
		})?;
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
		.xmap(|result| IpControl::field_of(TvSetting::Power, result))
		.unwrap()
		.xmap(|power| TvPower::from_ip_control(&power))
		.unwrap()
		.xpect_eq(TvPower::On);
		// a result lacking the setting's field
		IpControl::field_of(TvSetting::Volume, value!({ "mute": "muteOff" }))
			.unwrap_err()
			.to_string()
			.xpect_contains("`directVolumeControl` reported no `volume`");
		// an error under `error`
		IpControl::result_of(r#"{"jsonrpc":"2.0","id":"1","error":{"code":-32601,"message":"Method not found"}}"#)
			.unwrap_err()
			.to_string()
			.xpect_contains("Method not found");
		// and as the whole response, as a malformed request or a revoked
		// token is answered
		IpControl::result_of(r#"{"code": -32700, "message": "Parse error"}"#)
			.unwrap_err()
			.to_string()
			.xpect_contains("Parse error");
	}
}
