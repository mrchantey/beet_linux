use crate::prelude::*;
use beet::prelude::*;

/// The boot stage a board shows on USB, so a host follows it with no display
/// or serial console. Anything else is refused as unexpected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Reflect)]
pub enum UsbStage {
	/// Stock Android with ADB enabled.
	AndroidAdb,
	/// Stock Android in photo transfer mode.
	AndroidPhoto,
	/// The vendor U-Boot's rockusb, entered by `adb reboot loader`.
	Loader,
	/// The BootROM's USB download, entered by `rkdeveloptool rd 3`.
	Maskrom,
	/// Our U-Boot, run from RAM, waiting for `fastboot boot`.
	Fastboot,
	/// Our kernel, run from RAM, with its CDC ACM console.
	Kernel,
	/// No device of the board's vendor or ours on the bus.
	Absent,
}

/// The USB identity of everything Beet boots on a board: our U-Boot's
/// fastboot gadget and our kernel's CDC ACM gadget, told apart by product
/// string and interface, each product string ending in the build marker.
///
/// A board's U-Boot and kernel configuration must match these values.
pub struct BeetGadget;

impl BeetGadget {
	/// The pid.codes test id, for private use until Beet registers its own.
	pub const USB_ID: &str = "1209:0001";
	/// Our U-Boot's product string, before the build marker.
	pub const UBOOT_PRODUCT: &str = "beet-uboot";
	/// Our kernel's product string, before the build marker.
	pub const LINUX_PRODUCT: &str = "beet-linux";
	/// The fastboot interface class, subclass and protocol.
	pub const FASTBOOT_INTERFACE: &str = "ff/42/03";
	/// A CDC ACM control interface, any protocol.
	pub const ACM_INTERFACE: &str = "02/02";

	/// The build marker a gadget's product string carries, after its
	/// product prefix.
	pub fn marker(device: &UsbDevice) -> Option<&str> {
		device.product.split_once(' ').map(|(_, marker)| marker)
	}
}

impl UsbStage {
	/// The USB id the Rockchip loader and maskrom share.
	pub const ROCKUSB: &str = "2207:330d";
	/// Google's vendor id, which Android recovery, fastbootd and the vendor
	/// U-Boot's fastboot enumerate under, every one of them a stage to stop
	/// at.
	const GOOGLE: &str = "18d1";

	/// The stage `bus` and `rkdeveloptool ld` show, an error naming any
	/// identity outside the expected stages or any mass storage interface.
	pub fn classify(
		stock: &StockAndroid,
		bus: &UsbBus,
		rk_ld: &str,
	) -> Result<Self> {
		let watched = [stock.usb_vendor(), Self::GOOGLE, BeetGadget::USB_ID];
		let devices = bus.matching(&watched);
		if let Some(device) =
			devices.iter().find(|device| device.has_mass_storage())
		{
			bevybail!(
				"refused: {} exposes a mass storage interface",
				device.id
			);
		}
		match devices.as_slice() {
			[] => Self::Absent.xok(),
			[device] if device.id == stock.adb_usb => Self::AndroidAdb.xok(),
			[device] if device.id == stock.photo_usb => {
				Self::AndroidPhoto.xok()
			}
			[device] if device.id == Self::ROCKUSB => Self::rockusb_mode(rk_ld),
			[device] if device.id == BeetGadget::USB_ID => Self::gadget(device),
			[device] => bevybail!("unexpected USB identity {}", device.id),
			devices => bevybail!(
				"unexpected USB identities {:?}, expected at most one",
				devices.iter().map(|device| &device.id).collect::<Vec<_>>()
			),
		}
	}

	/// Loader or maskrom, from the one device `rkdeveloptool ld` lists.
	fn rockusb_mode(rk_ld: &str) -> Result<Self> {
		let modes = rk_ld
			.lines()
			.filter(|line| line.contains("Vid=0x2207,Pid=0x330d"))
			.filter_map(|line| line.split_whitespace().last())
			.collect::<Vec<_>>();
		match modes.as_slice() {
			["Loader"] => Self::Loader.xok(),
			["Maskrom"] => Self::Maskrom.xok(),
			modes => bevybail!("unexpected rockusb devices {modes:?}"),
		}
	}

	/// Our U-Boot or kernel, by product string and interface.
	fn gadget(device: &UsbDevice) -> Result<Self> {
		let prefix = device.product.split(' ').next().unwrap_or_default();
		match prefix {
			BeetGadget::UBOOT_PRODUCT
				if device.has_interface(BeetGadget::FASTBOOT_INTERFACE) =>
			{
				Self::Fastboot.xok()
			}
			BeetGadget::LINUX_PRODUCT
				if device.has_interface(BeetGadget::ACM_INTERFACE) =>
			{
				Self::Kernel.xok()
			}
			_ => bevybail!(
				"unexpected {} gadget `{}`",
				BeetGadget::USB_ID,
				device.product
			),
		}
	}

	/// The board's stage on this host now, with the bus it was read from.
	/// `rkdeveloptool ld` only lists devices, and runs only when a rockusb
	/// device is present.
	pub async fn current(stock: &StockAndroid) -> Result<(Self, UsbBus)> {
		let bus = UsbBus::read()?;
		let rk_ld = if !bus.matching(&[Self::ROCKUSB]).is_empty() {
			WalkCommand::rk_list()
				.into_process()?
				.run_async_unchecked()
				.await?
				.stdout
				.xmap(|stdout| String::from_utf8_lossy(&stdout).to_string())
		} else {
			String::new()
		};
		let stage = Self::classify(stock, &bus, &rk_ld)?;
		(stage, bus).xok()
	}
}

/// Reports the board's USB stage, or with `--until` polls each second until
/// it reaches one, stopping early on any unexpected identity.
///
/// Only reads the bus: it never reboots the board or sends to a rockusb
/// device.
#[action(route = "usb-stage")]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
pub async fn UsbStageCheck(
	/// The stage to wait for, ie `Loader` or `Maskrom`.
	#[param]
	until: Option<UsbStage>,
	/// Seconds to wait for `--until`, defaults to 60.
	#[param]
	timeout: Option<u64>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let stock = StockAndroid::of(&cx.caller).await?;
	let Some(target) = until else {
		return format!("{:?}\n", UsbStage::current(&stock).await?.0).xok();
	};
	StageWait::new(target, Duration::from_secs(timeout.unwrap_or(60)))
		.run(&stock)
		.await
		.map(|(log, _)| log)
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

	fn classify(bus: &str, rk_ld: &str) -> Result<UsbStage, String> {
		let (stock, _) = StockAndroid::pidgeot_fixture();
		UsbStage::classify(&stock, &UsbBus::parse(bus).unwrap(), rk_ld)
			.map_err(|err| err.to_string())
	}

	#[beet::test]
	fn classifies_each_stage() {
		let none = fixture!("rk_ld_none.txt");
		for (bus, rk_ld, stage) in [
			(fixture!("bus_adb.txt"), none, UsbStage::AndroidAdb),
			(fixture!("bus_photo_mode.txt"), none, UsbStage::AndroidPhoto),
			(
				fixture!("bus_rockusb.txt"),
				fixture!("rk_ld_loader.txt"),
				UsbStage::Loader,
			),
			(
				fixture!("bus_rockusb.txt"),
				fixture!("rk_ld_maskrom.txt"),
				UsbStage::Maskrom,
			),
			(fixture!("bus_fastboot.txt"), none, UsbStage::Fastboot),
			(fixture!("bus_kernel.txt"), none, UsbStage::Kernel),
			(fixture!("bus_empty.txt"), none, UsbStage::Absent),
		] {
			classify(bus, rk_ld).unwrap().xpect_eq(stage);
		}
	}

	#[beet::test]
	fn refuses_unexpected_identities() {
		let none = fixture!("rk_ld_none.txt");
		for (bus, reason) in [
			(fixture!("bus_rockusb.txt"), "unexpected rockusb"),
			(fixture!("bus_recovery.txt"), "18d1:d001"),
			(fixture!("bus_unknown_rockchip.txt"), "2207:0010"),
			(fixture!("bus_two.txt"), "at most one"),
			(fixture!("bus_gadget_unknown.txt"), "something-else"),
			(fixture!("bus_mass_storage.txt"), "mass storage"),
		] {
			classify(bus, none).unwrap_err().xpect_contains(reason);
		}
	}
}
