use crate::prelude::*;
use beet::prelude::*;

/// A Samsung TV running Tizen, reached on the LAN through Samsung's IP
/// Control ([`IpControl`]), and read through its unauthenticated device
/// info, both of which answer in standby.
///
/// The board document holds what every such TV shares, and the operator's
/// own entry fills in the unit: its address, the key its IP Control port
/// presents and the secrets record holding its token, each learned by
/// `pair`. None of them belongs in a shared repository.
///
/// ```bsx
/// <TizenTv address="192.168.1.20" ip_control_key="sha256//47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU=" ip_control_token="SAMSUNG_TV_TOKEN">
/// 	<slot/>
/// </TizenTv>
/// ```
#[derive(Debug, Clone, PartialEq, Component, Reflect)]
#[reflect(Component)]
pub struct TizenTv {
	/// The TV's host on the LAN, ie `192.168.1.20`.
	pub address: SmolStr,
	/// The key the IP Control port's self-signed certificate carries, the
	/// only certificate a request to it accepts. `pair` learns it.
	#[reflect(default)]
	pub ip_control_key: Option<PublicKeyPin>,
	/// The secrets record holding the IP Control token `pair` was granted,
	/// ie `SAMSUNG_TV_TOKEN`.
	pub ip_control_token: SmolStr,
}

impl TizenTv {
	/// The port serving the device info, plain http.
	pub const DEVICE_INFO_PORT: u16 = 8001;

	/// The nearest [`TizenTv`] at or above `entity`.
	pub async fn of(entity: &AsyncEntity) -> Result<Self> {
		entity
			.with_state::<AncestorQuery<&Self>, _>(|entity, tvs| {
				tvs.get(entity).cloned()
			})
			.await?
	}

	/// The device info the TV serves unauthenticated, in standby too: its
	/// model, OS and `PowerState` beside identifiers of the unit.
	///
	/// `PowerState` reads `on` while the TV is half woken with a dark
	/// screen, so the power a route reports is IP Control's.
	pub async fn device_info(&self) -> Result<Value> {
		let text = Request::get(format!(
			"http://{}:{}/api/v2/",
			self.address,
			Self::DEVICE_INFO_PORT
		))
		.send()
		.await?
		.into_result()
		.await?
		.text()
		.await?;
		Value::parse_json(&text)?
			.get("device")
			.cloned()
			.ok_or_else(|| {
				bevyhow!("the device info holds no `device`: {text}")
			})
	}

	/// The TV's device id, which a certificate for it names. Only sdb answers
	/// it, the device info's `duid` being another id.
	pub async fn duid(&self) -> Result<SmolStr> {
		self.require_developer_mode().await?;
		let answer = self
			.sdb()
			.await?
			.shell("0 getduid", |out| !out.trim().is_empty())
			.await?;
		let duid = answer.trim();
		if duid.is_empty()
			|| !duid.chars().all(|letter| letter.is_ascii_alphanumeric())
		{
			bevybail!("the TV answered no device id");
		}
		SmolStr::from(duid).xok()
	}

	/// The host the TV's developer mode takes sdb from, `None` while it is
	/// off.
	pub fn developer_host(device: &Value) -> Option<&str> {
		let field = |key| device.get(key).and_then(|value| value.as_str().ok());
		(field("developerMode") == Some("1"))
			.then(|| field("developerIP"))
			.flatten()
	}

	/// Refuse a TV whose developer mode is off or names another host, with
	/// the steps that turn it on for this one.
	pub async fn require_developer_mode(&self) -> Result {
		let host = self.local_address()?;
		let device = self.device_info().await?;
		let found = match Self::developer_host(&device) {
			Some(named) if named == host => return Ok(()),
			Some(named) => format!("names `{named}`, not this host"),
			None => "is off".to_string(),
		};
		bevybail!(
			"the TV's developer mode {found}. On the TV: open Apps, then App Settings at its end where there is one, type 12345, turn Developer mode on with the host PC IP `{host}`, then switch the TV off at the wall and on again"
		)
	}

	/// This host's address on the TV's network, no packet sent.
	pub fn local_address(&self) -> Result<String> {
		let socket = std::net::UdpSocket::bind("0.0.0.0:0")?;
		socket.connect((self.address.as_str(), Self::DEVICE_INFO_PORT))?;
		socket.local_addr()?.ip().to_string().xok()
	}

	/// Connect to the TV's sdb, which only developer mode's host may. The TV
	/// takes one connection at a time and resets another, one closed the moment
	/// before included, so it is tried for a while.
	pub async fn sdb(&self) -> Result<SdbClient<AsyncIoStream>> {
		const ANSWER: Duration = Duration::from_secs(10);
		let mut refusal = None;
		let connecting = async {
			loop {
				match self.dial_sdb().await {
					Ok(sdb) => return sdb,
					Err(error) => refusal = Some(error),
				}
				time_ext::sleep_millis(500).await;
			}
		};
		match async_ext::timeout(ANSWER, connecting).await {
			Ok(sdb) => sdb.xok(),
			Err(_) => refusal
				.unwrap_or_else(|| bevyhow!("the TV's sdb did not answer"))
				.xerr(),
		}
	}

	async fn dial_sdb(&self) -> Result<SdbClient<AsyncIoStream>> {
		AsyncIoDialer
			.dial(&self.address, SdbClient::<AsyncIoStream>::PORT)
			.await?
			.xmap(SdbClient::connect)
			.await
	}

	/// The TV's IP Control, its key pinned and paired with the token its
	/// record holds, refusing a TV not yet paired.
	pub async fn ip_control(&self, entity: &AsyncEntity) -> Result<IpControl> {
		let key = self.ip_control_key.clone().ok_or_else(|| {
			bevyhow!(
				"the TV at `{}` declares no `ip_control_key`: run `pair` first",
				self.address
			)
		})?;
		IpControl::new(self.address.clone(), key)
			.with_token(self.token(entity).await?)
			.xok()
	}

	/// The IP Control token, read from the record [`Self::ip_control_token`]
	/// names in the nearest secret store at or above `entity`, its absence
	/// an error naming the record.
	async fn token(&self, entity: &AsyncEntity) -> Result<SecretValue> {
		let label = self.ip_control_token.clone();
		entity
			.with_world(move |world, entity| {
				StoredSecret::nearest(world, entity, &label)
			})
			.await?
			.get()
			.await?
			.ok_or_else(|| bevyhow!("no `{}` record", self.ip_control_token))
	}
}
