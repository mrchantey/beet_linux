//! Linux image and board tooling for Beet.
// the harness main for `cargo test --lib`; cfg gated so a plain build does not
// need the facade's `testing` feature
#[cfg(test)]
beet::test_main!();

#[cfg(feature = "tools")]
mod android;
#[cfg(all(feature = "applications", target_os = "linux"))]
mod applications;
#[cfg(feature = "tools")]
mod arch;
#[cfg(feature = "tools")]
mod board;
mod display;
mod image_build;
#[cfg(all(any(feature = "display", feature = "wayland"), target_os = "linux"))]
mod input_code;
#[cfg(feature = "tools")]
mod machine;
mod plugin;
#[cfg(feature = "tools")]
mod raspberry_pi;
#[cfg(feature = "tools")]
mod rockchip;
#[cfg(feature = "tools")]
mod samsung;
#[cfg(feature = "tools")]
mod usb;
#[cfg(all(feature = "wayland", target_os = "linux"))]
mod wayland;

/// Exports the most commonly used items.
pub mod prelude {
	#[cfg(feature = "tools")]
	pub use crate::android::*;
	#[cfg(all(feature = "applications", target_os = "linux"))]
	pub use crate::applications::*;
	#[cfg(feature = "tools")]
	pub use crate::arch::*;
	#[cfg(feature = "tools")]
	pub use crate::board::*;
	pub use crate::display::*;
	pub use crate::image_build::*;
	#[cfg(feature = "tools")]
	pub use crate::machine::*;
	pub use crate::plugin::*;
	#[cfg(feature = "tools")]
	pub use crate::raspberry_pi::*;
	#[cfg(feature = "tools")]
	pub use crate::rockchip::*;
	#[cfg(feature = "tools")]
	pub use crate::samsung::*;
	#[cfg(feature = "tools")]
	pub use crate::usb::*;
	#[cfg(all(feature = "wayland", target_os = "linux"))]
	pub use crate::wayland::*;
}
