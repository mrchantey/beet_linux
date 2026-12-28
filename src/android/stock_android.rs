use crate::prelude::*;
use beet::prelude::*;

/// The stock Android a board ships, as it was verified: the identity a
/// [`Capture`] must match and the vendor packages kept inactive.
///
/// Authored on the board, so the routes beneath it resolve it by ancestry:
///
/// ```bsx
/// <StockAndroid fingerprint="IQUAL/10X1/.." model="10X1" adb_usb="2207:0006" ../>
/// ```
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component)]
pub struct StockAndroid {
	/// `ro.build.fingerprint`.
	pub fingerprint: SmolStr,
	/// `ro.build.display.id`, the vendor's build id.
	pub display_id: SmolStr,
	/// `ro.product.brand`.
	pub brand: SmolStr,
	/// `ro.product.model`, also the model ADB reports for the transport.
	pub model: SmolStr,
	/// `ro.product.manufacturer`.
	pub manufacturer: SmolStr,
	/// `ro.board.platform`.
	pub platform: SmolStr,
	/// The `storagemedia` boot argument, `nand` for raw NAND behind `rknand0`.
	pub storagemedia: SmolStr,
	/// The device tree root `compatible`, space separated.
	pub compatible: SmolStr,
	/// The DSI panel's `compatible`, space separated.
	pub panel: SmolStr,
	/// The touch controller's `compatible`.
	pub touch: SmolStr,
	/// Whether the live device tree carries the PX30S operating points.
	pub px30s: bool,
	/// The activity HOME resolves to.
	pub home: SmolStr,
	/// The kiosk activity that takes the page HOME shows as its `url`
	/// string extra, ie `org.beet.kiosk/.KioskActivity`.
	#[reflect(default)]
	pub kiosk: Option<SmolStr>,
	/// The USB `vendor:product` while ADB is enabled, ie `2207:0006`.
	pub adb_usb: SmolStr,
	/// The USB `vendor:product` in photo transfer mode, ie `2207:0007`.
	pub photo_usb: SmolStr,
	/// Packages that must stay disabled for user 0.
	pub disabled_packages: Vec<SmolStr>,
	/// Packages that must stay uninstalled for user 0.
	pub uninstalled_packages: Vec<SmolStr>,
}

/// Network and host state every capture must show: no route out, no way
/// onto a network but the declared one, no wireless ADB and no ADB port
/// mapping.
const SEALED: &[(&str, &str)] = &[
	("net.gateway_routes", "0"),
	("net.other_networks", ""),
	("net.suggestions", "0"),
	("net.passpoint", "0"),
	("net.tether_upstream", "null"),
	("net.tethered", "0"),
	("net.adb_tcp_port", "/"),
	("setting.adb_wifi_enabled", "0"),
	("host.adb_reverse", ""),
	("host.adb_forward", ""),
];

/// A board held offline: Wi-Fi off, nothing saved and no address.
const OFFLINE: &[(&str, &str)] = &[
	("net.wifi_on", "0"),
	("net.wifi_status", "Wifi is disabled"),
	("net.saved_networks", "0"),
	("net.global_addresses", "0"),
	("net.active_default", "none"),
];

/// How far a networked board's clock may be from this machine's, in
/// seconds.
const CLOCK_TOLERANCE: u64 = 60;

impl StockAndroid {
	/// The nearest [`StockAndroid`] above `entity`, ie the board a route
	/// is authored under.
	pub async fn of(entity: &AsyncEntity) -> Result<Self> {
		entity
			.with_state::<AncestorQuery<&Self>, _>(|entity, boards| {
				boards.get(entity).cloned()
			})
			.await?
	}

	/// The hosts the nearest [`StockAndroid`] above `entity` and everything
	/// inside it reach, refusing a board that declares none.
	pub async fn reached_hosts(entity: &AsyncEntity) -> Result<AllowedHosts> {
		entity
			.with_state::<(AncestorQuery<(), With<Self>>, AllowedHostsQuery), _>(
				|entity, (boards, hosts)| {
					hosts.reached_by(boards.get_entity(entity)?).ok_or_else(
						|| {
							bevyhow!(
								"refused: the board declares no `AllowedHosts`"
							)
						},
					)
				},
			)
			.await?
	}

	/// The USB vendor id shared by every identity of the board, ie `2207`.
	pub fn usb_vendor(&self) -> &str {
		self.adb_usb.split(':').next().unwrap_or_default()
	}

	/// Refuses a name that is not an Android package name, so it can only
	/// ever reach a device shell as one word.
	pub fn check_package_name(name: &str) -> Result<()> {
		if name.is_empty()
			|| !name
				.chars()
				.all(|ch| ch.is_ascii_alphanumeric() || ch == '.' || ch == '_')
		{
			bevybail!("`{name}` is not a package name");
		}
		Ok(())
	}

	/// Every vendor package named, disabled first.
	pub fn packages(&self) -> impl Iterator<Item = &SmolStr> {
		self.disabled_packages
			.iter()
			.chain(self.uninstalled_packages.iter())
	}

	/// Each capture key and the value this board must show for it, joined
	/// to `network` or held offline.
	fn expected(
		&self,
		network: Option<&NetworkLogin>,
	) -> Vec<(SmolStr, SmolStr)> {
		let identity = [
			("prop.ro.build.fingerprint", &self.fingerprint),
			("prop.ro.build.display.id", &self.display_id),
			("prop.ro.product.brand", &self.brand),
			("prop.ro.product.model", &self.model),
			("prop.ro.product.manufacturer", &self.manufacturer),
			("prop.ro.board.platform", &self.platform),
			("boot.storagemedia", &self.storagemedia),
			("dt.compatible", &self.compatible),
			("dt.panel", &self.panel),
			("dt.touch", &self.touch),
			("android.home", &self.home),
		]
		.into_iter()
		.map(|(key, value)| (SmolStr::new(key), value.clone()));
		let opp = (
			SmolStr::new("dt.px30s_opp"),
			SmolStr::new(if self.px30s { "yes" } else { "no" }),
		);
		let pairs = |pairs: &[(&str, &str)]| {
			pairs
				.iter()
				.map(|(key, value)| (SmolStr::new(key), SmolStr::new(value)))
				.collect::<Vec<_>>()
		};
		let connectivity = match network {
			None => pairs(OFFLINE),
			Some(network) => {
				let host = network.host.to_string();
				let subnet = network.subnet();
				pairs(&[
					("net.wifi_on", "1"),
					("net.wifi_status", "Wifi is enabled"),
					("net.saved_networks", "1"),
					("net.box_network", "match"),
					("net.global_addresses", "1"),
					("net.wlan_subnet", &subnet),
					("setting.captive_portal_mode", "0"),
					("setting.wifi_wakeup_enabled", "0"),
					("setting.wifi_networks_available_notification_on", "0"),
					("setting.ntp_server", &host),
					("setting.auto_time", "1"),
				])
			}
		};
		let package_states = self
			.disabled_packages
			.iter()
			.map(|name| (name, "disabled"))
			.chain(
				self.uninstalled_packages
					.iter()
					.map(|name| (name, "uninstalled")),
			)
			.flat_map(|(name, state)| {
				[
					(format!("pkg.{name}").into(), state.into()),
					(format!("proc.{name}").into(), "absent".into()),
				]
			});
		identity
			.chain([opp])
			.chain(pairs(SEALED))
			.chain(connectivity)
			.chain(package_states)
			.collect()
	}

	/// Every way `capture` differs from this board joined to `network`, or
	/// held offline without one, empty for an intact board.
	///
	/// An eMMC lookalike is named first, and any capture holding a unique
	/// identifier is refused whatever else it shows. A networked board's
	/// clock must read within [`CLOCK_TOLERANCE`] of this machine's.
	pub fn evaluate(
		&self,
		capture: &Capture,
		network: Option<&NetworkLogin>,
	) -> Vec<SmolStr> {
		let mut mismatches = Vec::new();
		if self.storagemedia == "nand"
			&& (capture.get("storage.mmcblk").unwrap_or("none") != "none"
				|| capture.get("boot.storagemedia") == Some("emmc"))
		{
			mismatches.push(
				"eMMC lookalike: an mmcblk disk or emmc storagemedia, the board has raw NAND only"
					.into(),
			);
		}
		if self.storagemedia == "nand"
			&& capture.get("storage.rknand0") != Some("yes")
		{
			mismatches.push("storage.rknand0: expected `yes`".into());
		}
		for (key, expected) in self.expected(network) {
			let actual = capture.get(&key);
			if actual != Some(expected.as_str()) {
				mismatches.push(
					format!("{key}: expected `{expected}`, found {actual:?}")
						.into(),
				);
			}
		}
		if network.is_some() {
			let epoch = |key: &str| {
				capture.get(key).and_then(|value| value.parse::<u64>().ok())
			};
			match (epoch("android.epoch"), epoch("host.epoch")) {
				(Some(board), Some(host))
					if board.abs_diff(host) <= CLOCK_TOLERANCE => {}
				(Some(board), Some(host)) => mismatches.push(
					format!(
						"android.epoch: {} s from this machine's clock, expected within {CLOCK_TOLERANCE} s",
						board as i64 - host as i64
					)
					.into(),
				),
				_ => mismatches.push(
					"android.epoch: the board's or this machine's clock is unread"
						.into(),
				),
			}
		}
		for key in capture.identifier_keys() {
			mismatches.push(
				format!("{key}: capture holds a unique identifier").into(),
			);
		}
		mismatches
	}
}

#[cfg(test)]
impl StockAndroid {
	/// The profile a verified `capture` shows, so a test derives its
	/// expectations from the fixture rather than restating them.
	pub(crate) fn from_capture(capture: &Capture) -> Self {
		let value =
			|key: &str| SmolStr::new(capture.get(key).unwrap_or_default());
		let packages_in = |state: &str| {
			capture
				.iter()
				.filter_map(|(key, value)| {
					key.strip_prefix("pkg.")
						.filter(|name| *name != "update_like" && value == state)
						.map(SmolStr::new)
				})
				.collect()
		};
		Self {
			fingerprint: value("prop.ro.build.fingerprint"),
			display_id: value("prop.ro.build.display.id"),
			brand: value("prop.ro.product.brand"),
			model: value("prop.ro.product.model"),
			manufacturer: value("prop.ro.product.manufacturer"),
			platform: value("prop.ro.board.platform"),
			storagemedia: value("boot.storagemedia"),
			compatible: value("dt.compatible"),
			panel: value("dt.panel"),
			touch: value("dt.touch"),
			px30s: capture.get("dt.px30s_opp") == Some("yes"),
			home: value("android.home"),
			kiosk: None,
			adb_usb: "2207:0006".into(),
			photo_usb: "2207:0007".into(),
			disabled_packages: packages_in("disabled"),
			uninstalled_packages: packages_in("uninstalled"),
		}
	}

	/// The verified Pidgeot capture and the profile it shows.
	pub(crate) fn pidgeot_fixture() -> (Self, Capture) {
		let capture = Capture::parse(include_str!(
			"../../boards/pidgeot/fixtures/capture.txt"
		));
		(Self::from_capture(&capture), capture)
	}

	/// The fixture as provisioning leaves it joined to
	/// [`NetworkLogin::fixture`]'s network, its clock this machine's.
	pub(crate) fn pidgeot_networked_fixture() -> (Self, Capture, NetworkLogin) {
		let (stock, mut capture) = Self::pidgeot_fixture();
		let login = NetworkLogin::fixture();
		let host = login.host.to_string();
		let epoch = capture.get("host.epoch").unwrap_or_default().to_string();
		for (key, value) in [
			("net.wifi_on", "1"),
			("net.wifi_status", "Wifi is enabled"),
			("net.saved_networks", "1"),
			("net.box_network", "match"),
			("net.global_addresses", "1"),
			("net.wlan_subnet", "192.168.4"),
			("net.active_default", "100"),
			("setting.captive_portal_mode", "0"),
			("setting.wifi_wakeup_enabled", "0"),
			("setting.wifi_networks_available_notification_on", "0"),
			("setting.ntp_server", &host),
			("setting.auto_time", "1"),
			("android.epoch", &epoch),
		] {
			capture.insert(key, value);
		}
		(stock, capture, login)
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet::prelude::*;

	/// The first mismatch `stock` reports for the fixture with `patch` applied.
	fn first_mismatch(patch: &[(&str, &str)]) -> Option<SmolStr> {
		let (stock, mut capture) = StockAndroid::pidgeot_fixture();
		for (key, value) in patch {
			capture.insert(*key, *value);
		}
		stock.evaluate(&capture, None).into_iter().next()
	}

	#[beet::test]
	fn verified_capture_matches() { first_mismatch(&[]).xpect_none(); }

	#[beet::test]
	fn names_an_emmc_lookalike_first() {
		first_mismatch(&[
			("storage.mmcblk", "mmcblk0"),
			("storage.rknand0", "no"),
			("boot.storagemedia", "emmc"),
		])
		.unwrap()
		.xpect_contains("eMMC lookalike");
	}

	#[beet::test]
	fn refuses_a_wrong_fingerprint() {
		first_mismatch(&[(
			"prop.ro.build.fingerprint",
			"IQUAL/10X1/10X1:11/RP1A.201105.002/other:user/release-keys",
		)])
		.unwrap()
		.xpect_contains("prop.ro.build.fingerprint");
	}

	#[beet::test]
	fn refuses_network_and_mappings() {
		first_mismatch(&[("net.wifi_on", "1")])
			.unwrap()
			.xpect_contains("net.wifi_on");
		first_mismatch(&[("host.adb_reverse", "UsbFfs tcp:4173 tcp:4173")])
			.unwrap()
			.xpect_contains("host.adb_reverse");
	}

	/// Every mismatch of the networked fixture with `patch` applied.
	fn networked_mismatches(patch: &[(&str, &str)]) -> Vec<SmolStr> {
		let (stock, mut capture, login) =
			StockAndroid::pidgeot_networked_fixture();
		for (key, value) in patch {
			capture.insert(*key, *value);
		}
		stock.evaluate(&capture, Some(&login))
	}

	#[beet::test]
	fn a_board_on_its_network_matches() {
		networked_mismatches(&[]).xpect_empty();
		let (stock, capture, _) = StockAndroid::pidgeot_networked_fixture();
		stock
			.evaluate(&capture, None)
			.join("\n")
			.xpect_contains("net.wifi_on");
	}

	#[beet::test]
	fn refuses_every_other_way_onto_a_network() {
		for (key, value) in [
			("net.box_network", "absent"),
			("net.other_networks", "3"),
			("net.suggestions", "1"),
			("net.passpoint", "1"),
			("net.tethered", "1"),
			("net.tether_upstream", "wlan0"),
			("net.adb_tcp_port", "5555/"),
			("setting.adb_wifi_enabled", "1"),
			("net.gateway_routes", "1"),
			("net.wlan_subnet", "10.0.0"),
		] {
			networked_mismatches(&[(key, value)])
				.join("\n")
				.xpect_contains(key);
		}
	}

	#[beet::test]
	fn reads_the_clock_against_this_machines() {
		let (_, capture, _) = StockAndroid::pidgeot_networked_fixture();
		let host = capture.get("host.epoch").unwrap().parse::<u64>().unwrap();
		networked_mismatches(&[("android.epoch", &(host + 30).to_string())])
			.xpect_empty();
		networked_mismatches(&[("android.epoch", &(host - 3600).to_string())])
			.join("\n")
			.xpect_contains("android.epoch: -3600 s");
		networked_mismatches(&[("android.epoch", "")])
			.join("\n")
			.xpect_contains("unread");
	}

	#[beet::test]
	fn refuses_a_reenabled_vendor_package() {
		first_mismatch(&[("pkg.net.frameo.frame", "enabled")])
			.unwrap()
			.xpect_contains("pkg.net.frameo.frame");
		first_mismatch(&[("proc.com.incar.update", "running")])
			.unwrap()
			.xpect_contains("proc.com.incar.update");
	}

	#[beet::test]
	fn refuses_unique_identifiers() {
		first_mismatch(&[("net.iface", "wlan0 aa:bb:cc:dd:ee:ff")])
			.unwrap()
			.xpect_contains("unique identifier");
		first_mismatch(&[("prop.ro.boot.serialno", "redacted")])
			.unwrap()
			.xpect_contains("unique identifier");
	}
}
