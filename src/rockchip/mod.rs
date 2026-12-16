//! Rockchip boards over USB: the boot stages a stock Rockchip Android walks
//! through, followed by their USB identity, the boot loader format the
//! BootROM's USB download takes, and the RAM boot that walks them.
mod boot_loader;
mod ram_boot;
mod stage_walk;
mod usb_stage;

pub use boot_loader::*;
pub use ram_boot::*;
pub use stage_walk::*;
pub use usb_stage::*;
