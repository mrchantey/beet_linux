use crate::prelude::*;
use beet::prelude::*;

/// The one authorized USB ADB transport of a board, named by the transport
/// id ADB assigns, so the device serial is never kept or printed.
#[derive(Debug, Clone, PartialEq, Eq, Get)]
pub struct AdbTransport {
	/// The id `adb -t` addresses.
	id: SmolStr,
}

impl AdbTransport {
	/// The transport matching `stock` among `adb devices -l` and `lsusb`
	/// output, refusing anything ambiguous: no device or several, an
	/// unauthorized or network transport, another model, or a bus without
	/// exactly one device of the board's vendor, in ADB mode.
	pub fn select(
		stock: &StockAndroid,
		adb_devices: &str,
		lsusb: &str,
	) -> Result<Self> {
		let rows = adb_devices
			.lines()
			.skip(1)
			.filter(|line| !line.trim().is_empty())
			.collect::<Vec<_>>();
		let row = match rows.as_slice() {
			[] => bevybail!("no adb device"),
			[row] => row.split_whitespace().collect::<Vec<_>>(),
			rows => bevybail!(
				"{} adb devices attached, expected exactly one",
				rows.len()
			),
		};
		let (serial, state) = (row[0], row.get(1).copied().unwrap_or_default());
		let field = |name: &str| {
			row.iter()
				.skip(2)
				.find_map(|field| field.strip_prefix(name)?.strip_prefix(':'))
		};
		if state != "device" {
			bevybail!("adb device state is `{state}`");
		}
		if serial.contains(':')
			|| serial.starts_with("emulator-")
			|| field("usb").is_none()
		{
			bevybail!("adb transport is not USB");
		}
		for key in ["product", "model", "device"] {
			if field(key) != Some(stock.model.as_str()) {
				bevybail!(
					"adb {key} is {:?}, expected `{}`",
					field(key),
					stock.model
				);
			}
		}
		let vendor = format!("ID {}:", stock.usb_vendor());
		let on_bus = lsusb
			.lines()
			.filter(|line| line.contains(&vendor))
			.collect::<Vec<_>>();
		let adb = format!("ID {}", stock.adb_usb);
		if on_bus.len() != 1 || !on_bus[0].contains(&adb) {
			bevybail!(
				"expected one {} USB device, found {} of vendor {}",
				stock.adb_usb,
				on_bus.len(),
				stock.usb_vendor()
			);
		}
		let Some(id) = field("transport_id") else {
			bevybail!("adb did not report a transport id");
		};
		Self { id: id.into() }.xok()
	}

	/// The board's transport on this host now.
	pub async fn find(stock: &StockAndroid) -> Result<Self> {
		let devices = ChildProcess::new("adb")
			.with_args(["devices", "-l"])
			.run_async_stdout()
			.await?;
		let lsusb = ChildProcess::new("lsusb").run_async_stdout().await?;
		Self::select(stock, &devices, &lsusb)
	}

	/// `adb -t <id> <args>`, addressing the device by transport, never by
	/// serial.
	pub fn command<'a>(
		&self,
		args: impl IntoIterator<Item = &'a str>,
	) -> ChildProcess {
		let mut argv = vec![SmolStr::new("-t"), self.id.clone()];
		argv.extend(args.into_iter().map(SmolStr::new));
		ChildProcess::new("adb").with_args(argv)
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet::prelude::*;

	macro_rules! fixture {
		($name:literal) => {
			include_str!(concat!("../../boards/pidgeot/fixtures/", $name))
		};
	}

	/// Selection's answer for the fixtures, the refusal as its message.
	fn select(adb_devices: &str, lsusb: &str) -> Result<SmolStr, String> {
		let (stock, _) = StockAndroid::pidgeot_fixture();
		AdbTransport::select(&stock, adb_devices, lsusb)
			.map(|transport| transport.id().clone())
			.map_err(|err| err.to_string())
	}

	#[beet::test]
	fn selects_the_one_transport() {
		select(fixture!("adb_one.txt"), fixture!("lsusb_one.txt"))
			.unwrap()
			.xpect_eq("2");
	}

	#[beet::test]
	fn refuses_ambiguous_transports() {
		let lsusb = fixture!("lsusb_one.txt");
		for (adb, reason) in [
			(fixture!("adb_none.txt"), "no adb device"),
			(fixture!("adb_two.txt"), "2 adb devices"),
			(fixture!("adb_unauthorized.txt"), "unauthorized"),
			(fixture!("adb_wrong_model.txt"), "expected `10X1`"),
			(fixture!("adb_tcp.txt"), "not USB"),
		] {
			select(adb, lsusb).unwrap_err().xpect_contains(reason);
		}
	}

	#[beet::test]
	fn refuses_an_ambiguous_bus() {
		let adb = fixture!("adb_one.txt");
		select(adb, fixture!("lsusb_two.txt"))
			.unwrap_err()
			.xpect_contains("found 2");
		select(adb, fixture!("lsusb_photo_mode.txt"))
			.unwrap_err()
			.xpect_contains("expected one 2207:0006");
	}

	#[beet::test]
	fn never_addresses_by_serial() {
		AdbTransport { id: "2".into() }
			.command(["shell", "true"])
			.to_string()
			.xpect_contains("adb -t 2 shell true");
	}
}
