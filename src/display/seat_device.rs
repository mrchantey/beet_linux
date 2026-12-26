use crate::prelude::*;
use beet::exports::bevy::input::mouse::MouseScrollUnit;
use beet::exports::bevy::math::IVec2;
use beet::exports::bevy::math::UVec2;
use beet::exports::bevy::math::Vec2;
use beet::prelude::*;
use std::os::fd::OwnedFd;
use std::sync::Arc;

/// How a [`Seat`] is taken, this machine's own by default. A test gives one
/// holding no device.
#[derive(Clone, Resource)]
pub struct SeatProvider {
	open: Arc<
		dyn 'static + Send + Sync + Fn(&Seat) -> Result<Box<dyn SeatDevice>>,
	>,
	/// How long a refused seat or screen is left before it is asked for again.
	retry: Duration,
}

impl Default for SeatProvider {
	fn default() -> Self {
		Self::new(Duration::from_secs(1), |seat| {
			super::linux_seat::LinuxSeat::open(seat)?
				.xmap(|seat| Box::new(seat) as Box<dyn SeatDevice>)
				.xok()
		})
	}
}

impl SeatProvider {
	/// Takes each seat by `open`, waiting `retry` after a refusal.
	pub fn new(
		retry: Duration,
		open: impl 'static + Send + Sync + Fn(&Seat) -> Result<Box<dyn SeatDevice>>,
	) -> Self {
		Self {
			open: Arc::new(open),
			retry,
		}
	}

	/// Asks for `seat`, answering before it is given.
	pub(super) fn open(&self, seat: &Seat) -> Result<Box<dyn SeatDevice>> {
		(self.open)(seat)
	}

	pub(super) fn retry(&self) -> Duration { self.retry }
}

/// A seat asked for, the one holder of every file it gives. Dropping it gives
/// the seat back.
pub trait SeatDevice {
	/// What has happened since this was last asked, without waiting.
	///
	/// ## Errors
	/// Errors where the seat is lost, after which only dropping it is of use.
	fn events(&mut self) -> Result<Vec<SeatEvent>>;

	/// Lets the seat go, answering [`SeatEvent::Away`] once nothing here uses
	/// its devices.
	fn release(&mut self) -> Result;

	/// Asks for the login session on virtual terminal `terminal`, whose user
	/// is then at this seat in this one's place.
	///
	/// ## Errors
	/// Errors where there is none to switch to, the seat held as before.
	fn switch_to(&mut self, terminal: i32) -> Result;

	/// Opens the screen `screen` names.
	///
	/// ## Errors
	/// Errors where none is connected, or its device refuses this process.
	fn open_screen(&mut self, screen: &Screen)
	-> Result<Box<dyn ScreenDevice>>;

	/// A duplicate of each file that is readable once [`Self::events`] has
	/// something to answer.
	fn watched(&self) -> Result<Vec<OwnedFd>>;
}

/// What happened at a seat.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SeatEvent {
	/// The seat is this process's, for the first time or again.
	Held,
	/// The seat is wanted by another login session, which waits on
	/// [`SeatDevice::release`].
	Away,
	/// A screen was plugged in or taken away.
	ScreensChanged,
	/// A key, by its number in the kernel's `input-event-codes.h`.
	Key {
		/// The key's number.
		code: u32,
		/// Whether it went down.
		pressed: bool,
	},
	/// A mouse moved by this many pixels.
	PointerMoved(Vec2),
	/// A tablet or touch pointer is at this part of the screen, each axis from
	/// 0 to 1.
	PointerAt(Vec2),
	/// A pointer's button, by its number in `input-event-codes.h`.
	Button {
		/// The button's number.
		code: u32,
		/// Whether it went down.
		pressed: bool,
	},
	/// A wheel's notches or a trackpad's pixels, positive to the right and up.
	Wheel(MouseScrollUnit, Vec2),
}

/// A screen of a seat, its mode picked: two buffers in its memory, one shown
/// while the other is written. Dropping it gives the screen up.
pub trait ScreenDevice {
	/// The mode it is in.
	fn mode(&self) -> ScreenMode;

	/// The bytes from the start of one row of a buffer to the next, its width
	/// padded as the device asks.
	fn stride(&self) -> usize;

	/// Gives `write` the memory of `buffer`, `0` or `1`, its pixels as
	/// `PixelFormat::Bgra8888`.
	fn map(
		&mut self,
		buffer: usize,
		write: &mut dyn FnMut(&mut [u8]),
	) -> Result;

	/// Sets the mode with `buffer` shown, as a screen starts and as its seat is
	/// held again.
	fn start(&mut self, buffer: usize) -> Result;

	/// Shows `buffer` from the next refresh, which [`Self::flipped`] tells of.
	fn flip(&mut self, buffer: usize) -> Result;

	/// Whether a flip has completed since this was last asked, without waiting.
	fn flipped(&mut self) -> Result<bool>;

	/// Whether the screen is still plugged in.
	fn is_connected(&self) -> bool;

	/// A duplicate of the file that is readable once a flip has completed.
	fn watched(&self) -> Result<Option<OwnedFd>>;

	/// Draws the pointer over whatever is shown, its tip at `tip`, or hides it,
	/// without a frame of its own: for a screen shown by a gpu, a
	/// [`ScreenDriver`] drawing its own.
	///
	/// ## Errors
	/// Errors where the device draws none.
	fn point(&mut self, tip: Option<IVec2>) -> Result;

	/// What a gpu shows this screen by, once [`Self::start`] has lit it. While
	/// it does, only [`Self::point`] is of use here.
	///
	/// ## Errors
	/// Errors where nothing is shown on it.
	fn scanout(&self) -> Result<Scanout>;
}

/// How a screen shows: its pixels, how often it refreshes and how large it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreenMode {
	/// Its pixels.
	pub size: UVec2,
	/// Its refreshes a second.
	pub refresh_hz: u32,
	/// Its size in millimeters, zero where the screen does not say.
	pub physical_size: UVec2,
}

impl ScreenMode {
	/// The dots an inch a css px is drawn at.
	const CSS_DPI: f32 = 96.;

	/// The screen's pixels to the css px, a whole number since text is set in a
	/// bitmap face: one until the screen is twice as dense as css assumes.
	pub fn scale(&self) -> f32 {
		if self.physical_size.x == 0 {
			return 1.;
		}
		let dpi = self.size.x as f32 / (self.physical_size.x as f32 / 25.4);
		(dpi / Self::CSS_DPI).floor().max(1.)
	}
}

#[cfg(test)]
mod test {
	use super::*;

	#[beet::test]
	fn scales_only_a_dense_screen() {
		let scale = |size, physical_size| {
			ScreenMode {
				size,
				refresh_hz: 60,
				physical_size,
			}
			.scale()
		};
		// a guest's, a 27" monitor, a 13" laptop at 4K and a silent projector
		scale(UVec2::new(1280, 800), UVec2::new(325, 203)).xpect_eq(1.);
		scale(UVec2::new(2560, 1440), UVec2::new(597, 336)).xpect_eq(1.);
		scale(UVec2::new(3840, 2400), UVec2::new(288, 180)).xpect_eq(3.);
		scale(UVec2::new(1920, 1080), UVec2::ZERO).xpect_eq(1.);
	}
}
