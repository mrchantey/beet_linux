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
	/// string extra, ie `com.wesbos.homehq/.MainActivity`.
	#[reflect(default)]
	pub kiosk: Option<SmolStr>,
	/// The USB `vendor:product` while ADB is enabled, ie `2207:0006`.
	pub adb_usb: SmolStr,
	/// The USB `vendor:product` in photo transfer mode, ie `2207:0007`.
	pub photo_usb: SmolStr,
	/// Vendor packages that must stay disabled for user 0.
	pub disabled_packages: Vec<SmolStr>,
	/// Vendor packages that must stay uninstalled for user 0.
	pub uninstalled_packages: Vec<SmolStr>,
}

/// Network and host state every capture must show: Wi-Fi off, nothing
/// saved, no route out and no ADB port mapping.
const OFFLINE_INVARIANTS: &[(&str, &str)] = &[
	("net.wifi_on", "0"),
	("net.wifi_status", "Wifi is disabled"),
	("net.saved_networks", "0"),
	("net.gateway_routes", "0"),
	("net.global_addresses", "0"),
	("net.active_default", "none"),
	("host.adb_reverse", ""),
	("host.adb_forward", ""),
];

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

	/// Each capture key and the value this board must show for it.
	fn expected(&self) -> Vec<(SmolStr, SmolStr)> {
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
		let offline = OFFLINE_INVARIANTS
			.iter()
			.map(|(key, value)| (SmolStr::new(key), SmolStr::new(value)));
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
			.chain(offline)
			.chain(package_states)
			.collect()
	}

	/// Every way `capture` differs from this board and the offline
	/// invariants, empty for an intact offline board.
	///
	/// An eMMC lookalike is named first, and any capture holding a unique
	/// identifier is refused whatever else it shows.
	pub fn evaluate(&self, capture: &Capture) -> Vec<SmolStr> {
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
		for (key, expected) in self.expected() {
			let actual = capture.get(&key);
			if actual != Some(expected.as_str()) {
				mismatches.push(
					format!("{key}: expected `{expected}`, found {actual:?}")
						.into(),
				);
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
		stock.evaluate(&capture).into_iter().next()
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
