//! A board's boot stage, followed by its USB identity, and the RAM boot that
//! walks it.
mod ram_boot;
mod stage_walk;
mod usb_bus;
mod usb_stage;

pub use ram_boot::*;
pub use stage_walk::*;
pub use usb_bus::*;
pub use usb_stage::*;
