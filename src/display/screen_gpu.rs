use crate::prelude::*;
use beet::exports::bevy::math::IVec2;
use beet::prelude::*;
use std::any::Any;
use std::os::fd::OwnedFd;
use std::sync::Arc;
use std::sync::Weak;

/// The gpu showing the pages of this machine's screens, or why none does. A
/// runtime holding none shows every page by the cpu.
#[derive(Clone, Resource)]
pub struct ScreenGpu(Result<Arc<dyn ScreenAdapter>, SmolStr>);

/// A gpu that shows surfaces on a machine's own screens.
pub trait ScreenAdapter: 'static + Send + Sync {
	/// What it is, ie its name and driver.
	fn name(&self) -> SmolStr;

	/// Whether it is software, drawing on the cpu.
	fn is_software(&self) -> bool;

	/// Has `surface` shown on the screen `scanout` names, in the mode it is in,
	/// until [`Self::hide`].
	///
	/// ## Errors
	/// Errors where the gpu cannot show there, having changed nothing.
	fn show(
		&self,
		surface: &mut EntityCommands,
		mode: ScreenMode,
		scanout: Scanout,
	) -> Result<GpuHold>;

	/// Stops showing `surface`, which the cpu paints from here on. The gpu has
	/// let go of the screen once its [`GpuHold::is_ended`].
	fn hide(&self, surface: &mut EntityCommands);
}

/// On a surface a gpu showed: why it shows it no longer, found by whoever
/// watches its frames. The screen is refused for it, and opened again as its
/// [`ScreenDriver`] says, by the cpu where that is [`ScreenDriver::Auto`].
#[derive(Debug, Clone, PartialEq, Eq, Component)]
pub struct GpuFailure(pub SmolStr);

/// What a gpu shows a screen by, the screen lit.
#[derive(Debug)]
pub struct Scanout {
	/// The screen's device, opened by its seat.
	pub card: OwnedFd,
	/// Readable once that seat has something to say, the screen's loss among
	/// it.
	pub seat_events: OwnedFd,
	/// The kernel's number for the plane showing on it.
	pub plane: u32,
	/// The kernel's number for its connector.
	pub connector: u32,
	/// Its refreshes in a thousand seconds.
	pub refresh_millihertz: u32,
}

/// A gpu's hold on a screen.
pub struct GpuHold {
	/// What the renderer draws to, gone once it draws there no more.
	drawn: Weak<dyn Any + Send + Sync>,
	/// Told as the screen is hidden, the renderer yet to let go of it.
	on_hide: Option<Box<dyn Fn()>>,
	release: Box<dyn FnOnce() -> Result>,
}

impl GpuHold {
	/// A hold lasting as long as `drawn` is held anywhere, `release` then
	/// giving the screen up.
	pub fn new<Drawn: 'static + Send + Sync>(
		drawn: &Arc<Drawn>,
		release: impl 'static + FnOnce() -> Result,
	) -> Self {
		let drawn: Arc<dyn Any + Send + Sync> = drawn.clone();
		Self {
			drawn: Arc::downgrade(&drawn),
			on_hide: None,
			release: Box::new(release),
		}
	}

	/// Has `on_hide` told as the screen is hidden, for a renderer that may need
	/// help to let go of it.
	pub fn with_on_hide(mut self, on_hide: impl 'static + Fn()) -> Self {
		self.on_hide = Some(Box::new(on_hide));
		self
	}

	/// Whether nothing draws to the screen any more.
	fn is_ended(&self) -> bool { self.drawn.strong_count() == 0 }
}

impl ScreenGpu {
	/// Pages are shown by `adapter`.
	pub fn new(adapter: impl ScreenAdapter) -> Self {
		Self(Ok(Arc::new(adapter)))
	}

	/// No page is, for `reason`.
	pub fn refused(reason: impl Into<SmolStr>) -> Self {
		Self(Err(reason.into()))
	}

	/// The gpu `choice` asks for, `None` where the cpu is to show the page.
	///
	/// ## Errors
	/// Errors where it asks for no other and there is none.
	fn choose(
		gpu: Option<&Self>,
		choice: ScreenDriver,
	) -> Result<Option<Arc<dyn ScreenAdapter>>> {
		match (choice, gpu) {
			(ScreenDriver::Cpu, _) | (ScreenDriver::Auto, None) => None.xok(),
			(ScreenDriver::Auto, Some(Self(gpu))) => gpu
				.as_ref()
				.ok()
				.filter(|adapter| !adapter.is_software())
				.cloned()
				.xok(),
			(ScreenDriver::Gpu, Some(Self(Ok(adapter)))) => {
				adapter.clone().xsome().xok()
			}
			(ScreenDriver::Gpu, Some(Self(Err(reason)))) => {
				bevybail!("no gpu shows this screen: {reason}")
			}
			(ScreenDriver::Gpu, None) => bevybail!(
				"no gpu shows this screen: `--screen-driver=gpu` takes a \
				 runtime built with the `gpu_screen` feature, launched with \
				 `--server=screen`"
			),
		}
	}
}

/// What shows a surface on the screen of a seat held.
pub(super) enum HeldDriver {
	Cpu(CpuDriver),
	Gpu(GpuDriver),
}

impl HeldDriver {
	/// Shows `surface` on `device` by what `choice` asks for, the cpu taking
	/// over from a gpu refused, or one that `has_failed` it, where it may.
	pub fn open(
		mut device: Box<dyn ScreenDevice>,
		choice: ScreenDriver,
		gpu: Option<&ScreenGpu>,
		has_failed: bool,
		surface: &mut EntityCommands,
	) -> Result<Self> {
		let choice = match (choice, has_failed) {
			(ScreenDriver::Auto, true) => ScreenDriver::Cpu,
			(choice, _) => choice,
		};
		if let Some(adapter) = ScreenGpu::choose(gpu, choice)? {
			match GpuDriver::take(&*adapter, &mut *device, surface) {
				Ok(hold) => {
					return Self::Gpu(GpuDriver {
						hold,
						pointer: None,
						adapter,
						device,
					})
					.xok();
				}
				Err(err) if choice == ScreenDriver::Gpu => return Err(err),
				Err(err) => warn!("{err}\nthe cpu shows the page instead"),
			}
		}
		Self::Cpu(CpuDriver::new(device)).xok()
	}

	pub fn device(&self) -> &dyn ScreenDevice {
		match self {
			Self::Cpu(driver) => driver.device(),
			Self::Gpu(screen) => &*screen.device,
		}
	}

	/// What shows the surface, for a person.
	pub fn shown_by(&self) -> SmolStr {
		match self {
			Self::Cpu(_) => "the cpu".into(),
			Self::Gpu(screen) => {
				let kind = match screen.adapter.is_software() {
					true => "a software gpu",
					false => "the gpu",
				};
				format!("{kind}, {}", screen.adapter.name()).into()
			}
		}
	}
}

/// A screen whose frames are the renderer's own, the pointer alone drawn over
/// them here.
pub(super) struct GpuDriver {
	hold: GpuHold,
	/// Where the pointer is drawn.
	pointer: Option<IVec2>,
	adapter: Arc<dyn ScreenAdapter>,
	// dropped last, the screen given up through it
	device: Box<dyn ScreenDevice>,
}

impl GpuDriver {
	/// Lights `device`, which a gpu shows on in the mode it finds it in, and
	/// has `adapter` show `surface` there.
	fn take(
		adapter: &dyn ScreenAdapter,
		device: &mut dyn ScreenDevice,
		surface: &mut EntityCommands,
	) -> Result<GpuHold> {
		// not the buffer a `CpuDriver` writes first, should it take over
		device.start(1)?;
		// no pointer yet, asked for now as a page worked blind is no page
		device.point(None)?;
		adapter.show(surface, device.mode(), device.scanout()?)
	}

	/// Draws the pointer at `tip`, or hides it.
	pub fn point(&mut self, tip: Option<IVec2>) -> Result {
		if tip != self.pointer {
			self.device.point(tip)?;
			self.pointer = tip;
		}
		OK
	}

	/// Stops the renderer drawing `surface` here, `None` where it is despawned
	/// and what the renderer drew with it. The screen is given up once
	/// [`Self::try_release`] answers so.
	pub fn hide(&self, surface: Option<&mut EntityCommands>) {
		if let Some(surface) = surface {
			self.adapter.hide(surface);
		}
		if let Some(on_hide) = &self.hold.on_hide {
			on_hide();
		}
	}

	/// Gives the screen up if the renderer has let go of it, answering `self`
	/// where it has not.
	pub fn try_release(self) -> Option<Self> {
		if !self.hold.is_ended() {
			return Some(self);
		}
		if let Err(err) = (self.hold.release)() {
			warn!("the gpu did not give a screen up: {err}");
		}
		None
	}
}
