use crate::prelude::*;
use beet::prelude::*;

/// A page on this machine's screen: the [`ScreenServer`] and, with the
/// `display` feature, what takes its [`Seat`], shows its surface and reads its
/// keyboard and pointer.
#[derive(Default)]
pub struct DisplayPlugin;

impl Plugin for DisplayPlugin {
	fn build(&self, app: &mut App) {
		app.register_type::<ScreenServer>()
			.register_type::<Seat>()
			.register_type::<ScreenOutput>()
			.install(SubtreeParams::declare_on::<ScreenServer, ScreenParams>());
		#[cfg(all(feature = "display", target_os = "linux"))]
		app.install_types::<(
			PixelSurfacePlugin,
			NavigatorPlugin,
			PageHostPlugin,
			SeatPlugin,
			ScreenPlugin,
		)>();
	}
}
