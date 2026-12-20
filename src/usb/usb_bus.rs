use beet::prelude::*;

/// The devices on the host's USB bus, read from sysfs: each one's
/// `vendor:product` id, product string and interface classes.
///
/// A device's `serial` is never read, so the board's serial is never held.
/// The text form, one device per line, is what fixtures are written in:
///
/// ```text
/// # id	product	interfaces, class/subclass/protocol, an ACM tty after `@`
/// 2207:0006	10X1	ff/42/01
/// 303a:1001	USB JTAG/serial debug unit	02/02/00@ttyACM0,0a/00/00,ff/ff/01
/// ```
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct UsbBus {
	/// Every device, in sysfs order.
	pub devices: Vec<UsbDevice>,
}

/// One device on a [`UsbBus`].
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct UsbDevice {
	/// `vendor:product` in lowercase hex, ie `2207:330d`.
	pub id: SmolStr,
	/// The product string the device reports, empty when it reports none.
	pub product: SmolStr,
	/// Each interface of the active configuration.
	pub interfaces: Vec<UsbInterface>,
}

/// One interface of a [`UsbDevice`].
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct UsbInterface {
	/// `class/subclass/protocol` in lowercase hex, ie `02/02/01` for a CDC
	/// ACM control interface.
	pub class: SmolStr,
	/// The host tty the interface is bound to, ie `ttyACM0`.
	pub tty: Option<SmolStr>,
}

impl UsbBus {
	/// Where the kernel lists every USB device and interface.
	const SYSFS: &str = "/sys/bus/usb/devices";

	/// The bus on this host now.
	pub fn read() -> Result<Self> {
		let entries = ReadDir::dirs(Self::SYSFS)?;
		let mut devices = Vec::new();
		for dir in entries.iter().filter(|dir| dir.join("idVendor").exists()) {
			let name = dir.file_name().unwrap_or_default().to_string_lossy();
			let read = |file: &str| {
				fs_ext::read_to_string(dir.join(file))
					.map(|text| SmolStr::new(text.trim()))
					.unwrap_or_default()
			};
			let interface_prefix = format!("{name}:");
			let interfaces = entries
				.iter()
				.filter(|entry| {
					entry.file_name().is_some_and(|file| {
						file.to_string_lossy().starts_with(&interface_prefix)
					})
				})
				.map(|entry| UsbInterface::read(entry))
				.collect::<Vec<_>>();
			devices.push(UsbDevice {
				id: format!("{}:{}", read("idVendor"), read("idProduct"))
					.into(),
				product: read("product"),
				interfaces,
			});
		}
		Self { devices }.xok()
	}

	/// The bus written as [`UsbBus`]'s text form, skipping blank and `#`
	/// lines.
	pub fn parse(text: &str) -> Result<Self> {
		text.lines()
			.map(str::trim_end)
			.filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
			.map(UsbDevice::parse)
			.collect::<Result<Vec<_>>>()?
			.xmap(|devices| Self { devices })
			.xok()
	}

	/// The devices whose vendor or full `vendor:product` id is one of `ids`.
	pub fn matching(&self, ids: &[&str]) -> Vec<&UsbDevice> {
		self.devices
			.iter()
			.filter(|device| {
				ids.iter()
					.any(|id| device.id == *id || device.vendor() == *id)
			})
			.collect()
	}
}

impl UsbDevice {
	/// The USB mass storage interface class, which would expose a board's
	/// storage to the host.
	pub const MASS_STORAGE: &str = "08";

	/// The vendor half of the id, ie `2207`.
	pub fn vendor(&self) -> &str {
		self.id.split(':').next().unwrap_or_default()
	}

	/// Whether any interface is USB mass storage.
	pub fn has_mass_storage(&self) -> bool {
		self.interfaces
			.iter()
			.any(|interface| interface.class.starts_with(Self::MASS_STORAGE))
	}

	/// Whether an interface's class starts with `class`, ie `02/02` for any
	/// CDC ACM control interface.
	pub fn has_interface(&self, class: &str) -> bool {
		self.interfaces
			.iter()
			.any(|interface| interface.class.starts_with(class))
	}

	/// The first host tty any interface is bound to.
	pub fn tty(&self) -> Option<&str> {
		self.interfaces
			.iter()
			.find_map(|interface| interface.tty.as_deref())
	}

	fn parse(line: &str) -> Result<Self> {
		let mut fields = line.split('\t');
		let id = fields.next().unwrap_or_default();
		if id.split(':').count() != 2 {
			bevybail!("malformed usb id `{id}` in `{line}`");
		}
		let product = fields.next().unwrap_or_default();
		let interfaces = fields
			.next()
			.unwrap_or_default()
			.split(',')
			.filter(|interface| !interface.is_empty())
			.map(|interface| match interface.split_once('@') {
				Some((class, tty)) => UsbInterface {
					class: class.into(),
					tty: Some(tty.into()),
				},
				None => UsbInterface {
					class: interface.into(),
					tty: None,
				},
			})
			.collect();
		Self {
			id: id.to_lowercase().into(),
			product: product.into(),
			interfaces,
		}
		.xok()
	}
}

impl UsbInterface {
	fn read(dir: &std::path::Path) -> Self {
		let read = |file: &str| {
			fs_ext::read_to_string(dir.join(file))
				.map(|text| text.trim().to_string())
				.unwrap_or_default()
		};
		let tty = ReadDir::dirs(dir.join("tty"))
			.ok()
			.and_then(|ttys| ttys.into_iter().next())
			.and_then(|tty| {
				tty.file_name().map(|name| name.to_string_lossy().into())
			});
		Self {
			class: format!(
				"{}/{}/{}",
				read("bInterfaceClass"),
				read("bInterfaceSubClass"),
				read("bInterfaceProtocol")
			)
			.into(),
			tty,
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet::prelude::*;

	#[beet::test]
	fn parses_the_text_form() {
		let bus = UsbBus::parse(
			"# a comment\n2207:0006\t10X1\tff/42/01\n303a:1001\tUSB JTAG/serial debug unit\t02/02/00@ttyACM0,0a/00/00\n",
		)
		.unwrap();
		bus.devices.len().xpect_eq(2);
		bus.devices[1].tty().xpect_eq(Some("ttyACM0"));
		bus.devices[1].has_interface("02/02").xpect_true();
		bus.devices[0].has_mass_storage().xpect_false();
		UsbBus::parse("nonsense\n")
			.unwrap_err()
			.to_string()
			.xpect_contains("malformed");
	}
}
