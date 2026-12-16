//! The host's USB bus, and the gadgets Beet's own bootloader and kernel
//! enumerate as on any board.
mod beet_gadget;
mod usb_bus;

pub use beet_gadget::*;
pub use usb_bus::*;
