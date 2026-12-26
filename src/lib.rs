//! Linux image and board tooling for Beet.
// the harness main for `cargo test --lib`; cfg gated so a plain build does not
// need the facade's `testing` feature
#[cfg(test)]
beet::test_main!();

mod android;
mod arch;
mod board;
mod host;
mod plugin;
mod raspberry_pi;
mod rockchip;
mod samsung;
mod usb;
#[cfg(all(feature = "wayland", target_os = "linux"))]
mod wayland;

/// Exports the most commonly used items.
pub mod prelude {
	pub use crate::android::*;
	pub use crate::arch::*;
	pub use crate::board::*;
	pub use crate::host::*;
	pub use crate::plugin::*;
	pub use crate::raspberry_pi::*;
	pub use crate::rockchip::*;
	pub use crate::samsung::*;
	pub use crate::usb::*;
	#[cfg(all(feature = "wayland", target_os = "linux"))]
	pub use crate::wayland::*;
}
