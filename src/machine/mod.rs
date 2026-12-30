//! What this machine offers a board: its block devices and its USB
//! Ethernet adapters, and the addresses it keeps to itself.
mod block_device;
pub mod mac_ext;
mod usb_ethernet;

pub use block_device::*;
pub use usb_ethernet::*;
