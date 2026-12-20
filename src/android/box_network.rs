use crate::prelude::*;
use beet::prelude::*;
use std::net::Ipv4Addr;

/// The one Wi-Fi network a board's stock Android may join, a proxy box's,
/// which serves its address, its time and its only way out. Its SSID and
/// passphrase are records of the secrets document, never authored here.
///
/// Authored as a child of the board's [`StockAndroid`]; a board without one
/// is held offline:
///
/// ```bsx
/// <StockAndroid ..>
/// 	<BoxNetwork ssid="BOX_AP_SSID" password="BOX_AP_PASSWORD" host="192.168.4.1"/>
/// 	<slot/>
/// </StockAndroid>
/// ```
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component)]
pub struct BoxNetwork {
	/// The secrets record holding the network's SSID.
	pub ssid: SmolStr,
	/// The secrets record holding the network's WPA2 passphrase.
	pub password: SmolStr,
	/// The box's address on its network, a `/24`, ie `192.168.4.1`.
	pub host: SmolStr,
}

/// A [`BoxNetwork`] resolved: the SSID and passphrase it names and the box's
/// address. [`Debug`] never prints the SSID or the passphrase.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkLogin {
	/// The network's SSID.
	pub ssid: SecretValue,
	/// The network's WPA2 passphrase.
	pub password: SecretValue,
	/// The box, the board's time server and proxy.
	pub host: Ipv4Addr,
}

impl BoxNetwork {
	/// The network declared under the nearest [`StockAndroid`] above
	/// `entity`, `None` for a board held offline, refusing two.
	pub async fn of(entity: &AsyncEntity) -> Result<Option<Self>> {
		entity
			.with_state::<(
				AncestorQuery<&StockAndroid>,
				Query<&Children>,
				Query<&Self>,
			), _>(|entity, (boards, children, networks)| {
				let mut found = children
					.get(boards.get_entity(entity)?)
					.into_iter()
					.flatten()
					.filter_map(|child| networks.get(*child).ok());
				match (found.next(), found.next()) {
					(network, None) => network.cloned().xok(),
					_ => bevybail!("the board declares two networks"),
				}
			})
			.await?
	}
}

impl NetworkLogin {
	/// The login for the box at `host`, refusing a host that is not an IPv4
	/// address and an SSID or passphrase the board's shell could not take as
	/// one single quoted word, without echoing either.
	pub fn new(
		ssid: SecretValue,
		password: SecretValue,
		host: &str,
	) -> Result<Self> {
		let Ok(host) = host.parse::<Ipv4Addr>() else {
			bevybail!("the box's host `{host}` is not an IPv4 address");
		};
		let quotable = |value: &str| {
			!value.is_empty()
				&& value.chars().all(|ch| {
					(ch.is_ascii_graphic() || ch == ' ') && ch != '\''
				})
		};
		if !quotable(ssid.expose()) {
			bevybail!(
				"the box network's SSID is empty or holds a quote or a character outside printable ASCII"
			);
		}
		if !quotable(password.expose()) {
			bevybail!(
				"the box network's passphrase is empty or holds a quote or a character outside printable ASCII"
			);
		}
		Self {
			ssid,
			password,
			host,
		}
		.xok()
	}

	/// The network declared for the board above `entity`, resolved from the
	/// secrets document, `None` for a board held offline.
	pub async fn of(entity: &AsyncEntity) -> Result<Option<Self>> {
		let Some(network) = BoxNetwork::of(entity).await? else {
			return Ok(None);
		};
		Self::new(
			required_secret(entity, &network.ssid).await?,
			required_secret(entity, &network.password).await?,
			&network.host,
		)?
		.xsome()
		.xok()
	}

	/// The lowercase hex SHA-256 of the SSID, which the board compares its
	/// saved networks against, so the SSID never enters a capture.
	pub fn ssid_sha256(&self) -> String {
		digest_ext::hex::<sha2::Sha256>(self.ssid.expose().as_bytes())
	}

	/// The first three octets of the box's `/24`, ie `192.168.4`.
	pub fn subnet(&self) -> String {
		let [a, b, c, _] = self.host.octets();
		format!("{a}.{b}.{c}")
	}
}

/// The record `label` in the nearest secrets store above `entity`, required,
/// its absence naming the record to set.
pub(crate) async fn required_secret(
	entity: &AsyncEntity,
	label: &str,
) -> Result<SecretValue> {
	let id = entity.id();
	let owned = label.to_string();
	let secret = entity
		.world()
		.with(move |world| StoredSecret::nearest(world, id, &owned))
		.await
		.required(format!("set it with `just cli secrets/set {label}`"));
	secret
		.get()
		.await?
		.ok_or_else(|| bevyhow!("no `{label}` in {}", secret.describe()))
}

#[cfg(test)]
impl NetworkLogin {
	/// A login for tests, the SSID `beet-box` at `192.168.4.1`.
	pub(crate) fn fixture() -> Self {
		Self::new(
			SecretValue::new("beet-box"),
			SecretValue::new("hunter2hunter2"),
			"192.168.4.1",
		)
		.unwrap()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet::prelude::*;

	#[beet::test]
	fn refuses_what_the_shell_could_split() {
		let login = |ssid: &str, password: &str, host: &str| {
			NetworkLogin::new(
				SecretValue::new(ssid),
				SecretValue::new(password),
				host,
			)
			.map(|_| ())
			.map_err(|err| err.to_string())
		};
		login("beet box", "a b c", "192.168.4.1").xpect_ok();
		login("beet'box", "pass", "192.168.4.1")
			.unwrap_err()
			.xpect_contains("SSID")
			.xnot()
			.xpect_contains("beet'box");
		login("beet-box", "", "192.168.4.1")
			.unwrap_err()
			.xpect_contains("passphrase");
		login("beet-box", "pass", "box.local")
			.unwrap_err()
			.xpect_contains("not an IPv4 address");
	}

	#[beet::test]
	fn hashes_the_ssid() {
		let login = NetworkLogin::fixture();
		login.ssid_sha256().len().xpect_eq(64);
		login.subnet().xpect_eq("192.168.4");
	}
}
