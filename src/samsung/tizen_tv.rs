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

	/// The TV's IP Control, its key pinned, refusing a TV not yet paired.
	pub fn ip_control(&self) -> Result<IpControl> {
		let key = self.ip_control_key.clone().ok_or_else(|| {
			bevyhow!(
				"the TV at `{}` declares no `ip_control_key`: run `pair` first",
				self.address
			)
		})?;
		IpControl::new(self.address.clone(), key).xok()
	}

	/// The IP Control token, read from the record [`Self::ip_control_token`]
	/// names in the nearest secret store at or above `entity`, its absence
	/// an error naming the record.
	pub async fn token(&self, entity: &AsyncEntity) -> Result<SecretValue> {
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

	/// Switch the power through IP Control.
	pub async fn set_power(
		&self,
		entity: &AsyncEntity,
		power: TvPower,
	) -> Result<TvPower> {
		let token = self.token(entity).await?;
		self.ip_control()?.set_power(&token, power).await
	}
}
