use crate::prelude::*;
use beet::prelude::*;
use std::collections::BTreeMap;

/// An allowlisted read of a board's stock Android, each value keyed
/// `area.name`, ie `prop.ro.build.fingerprint` or `net.wifi_on`.
///
/// Every value is filtered on the device by [`DEVICE_SCRIPT`] before it
/// reaches this machine, so a capture holds no serial, MAC or raw boot argument.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Capture(BTreeMap<SmolStr, SmolStr>);

/// The read-only script `adb shell` runs, one argument, never interpolating
/// host text other than validated package names.
const DEVICE_SCRIPT: &str = include_str!("device_script.sh");

impl Capture {
	/// Parses `key=value` lines, ignoring any line without `=`.
	pub fn parse(text: &str) -> Self {
		text.lines()
			.filter_map(|line| line.split_once('='))
			.map(|(key, value)| {
				(SmolStr::new(key.trim()), SmolStr::new(value.trim()))
			})
			.collect::<BTreeMap<_, _>>()
			.xmap(Self)
	}

	/// The value captured for `key`.
	pub fn get(&self, key: &str) -> Option<&str> {
		self.0.get(key).map(SmolStr::as_str)
	}

	/// Sets `key` to `value`.
	pub fn insert(
		&mut self,
		key: impl Into<SmolStr>,
		value: impl Into<SmolStr>,
	) {
		self.0.insert(key.into(), value.into());
	}

	/// Every captured pair, sorted by key.
	pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
		self.0
			.iter()
			.map(|(key, value)| (key.as_str(), value.as_str()))
	}

	/// The capture as `key=value` lines, the form [`Self::parse`] reads.
	pub fn to_lines(&self) -> String {
		self.iter()
			.map(|(key, value)| format!("{key}={value}\n"))
			.collect()
	}

	/// The keys whose name or value looks like a unique identifier: a
	/// serial number, a device id or a MAC address.
	pub fn identifier_keys(&self) -> Vec<&str> {
		self.iter()
			.filter(|(key, value)| {
				let key = key.to_ascii_lowercase();
				["serialno", "serial_number", "serial-number", "deviceid"]
					.iter()
					.any(|name| key.contains(name))
					|| key.split(['.', '_']).any(|part| part == "mac")
					|| value
						.split(|ch: char| !ch.is_ascii_hexdigit() && ch != ':')
						.any(Self::is_mac)
			})
			.map(|(key, _)| key)
			.collect()
	}

	/// The script run on the device, with the packages of `stock` and the
	/// hash of `network`'s SSID.
	fn device_script(
		stock: &StockAndroid,
		network: Option<&NetworkLogin>,
	) -> Result<String> {
		for name in stock.packages() {
			StockAndroid::check_package_name(name)?;
		}
		let packages =
			stock.packages().map(SmolStr::as_str).collect::<Vec<_>>();
		let ssid_sha256 =
			network.map(NetworkLogin::ssid_sha256).unwrap_or_default();
		DEVICE_SCRIPT
			.replace("__PACKAGES__", &packages.join(" "))
			.replace("__NETWORK_SHA256__", &ssid_sha256)
			.xok()
	}

	/// Whether `text` is six colon separated hex octets, a MAC address.
	pub fn is_mac(text: &str) -> bool {
		let octets = text.split(':').collect::<Vec<_>>();
		octets.len() == 6
			&& octets.iter().all(|octet| {
				octet.len() == 2
					&& octet.chars().all(|ch| ch.is_ascii_hexdigit())
			})
	}

	/// Reads `stock`'s board over its one USB ADB transport, its saved
	/// networks compared against `network`, and this machine's clock as
	/// `host.epoch`.
	///
	/// The transport is selected again afterwards, so a device swapped
	/// during the read is never attributed to the board.
	pub async fn collect(
		stock: &StockAndroid,
		network: Option<&NetworkLogin>,
	) -> Result<Self> {
		let transport = AdbTransport::find(stock).await?;
		let mut capture = transport
			.command(["shell", &Self::device_script(stock, network)?])
			.run_async_stdout()
			.await?
			.xmap(|text| Self::parse(&text));
		let reverse = transport
			.command(["reverse", "--list"])
			.run_async_stdout()
			.await?;
		capture.insert("host.adb_reverse", reverse.trim());
		let forward = ChildProcess::new("adb")
			.with_args(["forward", "--list"])
			.run_async_stdout()
			.await?;
		capture.insert("host.adb_forward", forward.trim());
		let epoch = std::time::SystemTime::now()
			.duration_since(std::time::UNIX_EPOCH)?
			.as_secs();
		capture.insert("host.epoch", epoch.to_string());
		if AdbTransport::find(stock).await? != transport {
			bevybail!("the adb transport changed during the capture");
		}
		capture.xok()
	}
}


#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet::prelude::*;

	#[beet::test]
	fn round_trips_lines() {
		let (_, capture) = StockAndroid::pidgeot_fixture();
		Capture::parse(&capture.to_lines()).xpect_eq(capture);
	}

	#[beet::test]
	fn finds_identifiers() {
		let capture = Capture::parse(
			"dt.status.serial@ff160000=disabled\nnet.iface=wlan0 aa:bb:cc:dd:ee:ff\nprop.ro.boot.serialno=x\nusb.udc=ff300000.usb\n",
		);
		capture
			.identifier_keys()
			.xpect_eq(vec!["net.iface", "prop.ro.boot.serialno"]);
	}

	#[beet::test]
	fn refuses_a_package_name_that_is_shell() {
		let (mut stock, _) = StockAndroid::pidgeot_fixture();
		stock.disabled_packages.push("x; reboot".into());
		Capture::device_script(&stock, None)
			.unwrap_err()
			.to_string()
			.xpect_contains("not a package name");
	}

	#[beet::test]
	fn script_names_the_vendor_packages() {
		let (stock, _) = StockAndroid::pidgeot_fixture();
		Capture::device_script(&stock, None)
			.unwrap()
			.xpect_contains(
				"for p in com.DeviceTest net.frameo.frame com.incar.update; do",
			)
			.xnot()
			.xpect_contains("__PACKAGES__");
	}

	#[beet::test]
	fn script_holds_the_ssid_by_hash_alone() {
		let (stock, _) = StockAndroid::pidgeot_fixture();
		let login = NetworkLogin::fixture();
		Capture::device_script(&stock, Some(&login))
			.unwrap()
			.xpect_contains(&format!("= \"{}.wpa2\" ]", login.ssid_sha256()))
			.xnot()
			.xpect_contains("beet-box");
		Capture::device_script(&stock, None)
			.unwrap()
			.xpect_contains("[ -n \"\" ]")
			.xnot()
			.xpect_contains("__NETWORK_SHA256__");
	}
}
