use crate::prelude::*;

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
