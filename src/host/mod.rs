//! What the host itself offers a board: its block devices and its USB
//! Ethernet adapters.
mod block_device;
mod usb_ethernet;

pub use block_device::*;
pub use usb_ethernet::*;
