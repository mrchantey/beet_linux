use crate::prelude::*;
use beet::exports::bevy::math::UVec2;
use beet::prelude::*;

/// The screen a surface is shown on, on the entity holding its `PixelBuffer`
/// beside the [`SeatRef`] naming the seat it is a screen of. The surface takes
/// the screen's size and scale as it opens, and is shown by the gpu or the cpu
/// as the [`ScreenDriver`] beside it says, with nothing painted while the page
/// rests. Its seat's keyboard works it, so its pages read what a [`Keyboard`]
/// binds.
///
/// ```
/// # #![allow(unused)]
/// # use beet::prelude::*;
/// # use beet_linux::prelude::*;
/// # let mut world = World::new();
/// let seat = world.spawn(Seat::default()).id();
/// world.spawn((Screen::buffer(), Screen::named("HDMI-A-1"), SeatRef(seat)));
/// ```
#[derive(Debug, Default, Clone, PartialEq, Component)]
#[require(ScreenState, Keyboard)]
pub struct Screen {
	/// The connector it is plugged into, ie `HDMI-A-1`, the first with a screen
	/// where empty.
	pub connector: SmolStr,
}

impl Screen {
	/// The screen on `connector`.
	pub fn named(connector: impl Into<SmolStr>) -> Self {
		Self {
			connector: connector.into(),
		}
	}

	/// A surface in the format a screen shows, laid out at a common size until
	/// its own is known.
	pub fn buffer() -> PixelBuffer {
		PixelBuffer::new(UVec2::new(1280, 720), PixelFormat::Bgra8888)
	}
}

/// How a surface's [`Screen`] is.
#[derive(Debug, Default, Clone, PartialEq, Eq, Component)]
pub enum ScreenState {
	/// It is not open, its seat being another login session's or not yet given.
	#[default]
	Closed,
	/// It shows the surface.
	Open(ScreenMode),
	/// It could not be opened, or was lost, for the reason given, and is tried
	/// again shortly.
	Refused(SmolStr),
}
