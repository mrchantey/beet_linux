//! A seat and a screen holding no device, which a case drives.
use crate::prelude::*;
use beet::exports::bevy::math::IVec2;
use beet::exports::bevy::math::UVec2;
use beet::prelude::*;
use std::collections::VecDeque;
use std::fs::File;
use std::os::fd::OwnedFd;
use std::sync::Arc;

/// A screen in memory, its rows padded, shared with the driver showing on it.
#[derive(Clone)]
pub(super) struct TestScreen(Store<TestScreenState>);

#[derive(Clone)]
struct TestScreenState {
	size: UVec2,
	buffers: [Vec<u8>; 2],
	shown: Option<usize>,
	/// The buffer shown at the next refresh.
	flipping: Option<usize>,
	/// Flips completed and not yet told of.
	flipped: usize,
	starts: usize,
	refusal: Option<SmolStr>,
	is_connected: bool,
	/// Where the device draws the pointer.
	pointer: Option<IVec2>,
}

impl TestScreen {
	/// The bytes past each row's pixels.
	const PADDING: usize = 28;
	/// What the memory holds before it is written.
	const UNWRITTEN: u8 = 0xa5;

	pub fn new(size: UVec2) -> Self {
		let bytes = (size.x as usize * 4 + Self::PADDING) * size.y as usize;
		Self(Store::new(TestScreenState {
			size,
			buffers: [vec![Self::UNWRITTEN; bytes], vec![
				Self::UNWRITTEN;
				bytes
			]],
			shown: None,
			flipping: None,
			flipped: 0,
			starts: 0,
			refusal: None,
			is_connected: true,
			pointer: None,
		}))
	}

	fn with<Out>(&self, func: impl FnOnce(&mut TestScreenState) -> Out) -> Out {
		let mut state = self.0.get();
		let out = func(&mut state);
		self.0.set(state);
		out
	}

	/// Opened again, its buffers new and neither shown.
	fn reopen(&self) {
		self.with(|state| {
			state.shown = None;
			state.flipping = None;
			state.flipped = 0;
		});
	}

	/// The screen refreshes, completing a flip.
	pub fn refresh(&self) {
		self.with(|state| {
			if let Some(buffer) = state.flipping.take() {
				state.shown = Some(buffer);
				state.flipped += 1;
			}
		});
	}

	/// Every request from here on is refused for `reason`, none with `None`.
	pub fn refuse(&self, reason: Option<&str>) {
		self.with(|state| state.refusal = reason.map(SmolStr::new));
	}

	pub fn plug(&self, is_connected: bool) {
		self.with(|state| state.is_connected = is_connected);
	}

	/// Another session writes over both buffers.
	pub fn scribble(&self) {
		self.with(|state| {
			for buffer in &mut state.buffers {
				buffer.fill(0);
			}
		});
	}

	pub fn shown_buffer(&self) -> Option<usize> { self.0.get().shown }

	pub fn pointer(&self) -> Option<IVec2> { self.0.get().pointer }

	pub fn starts(&self) -> usize { self.0.get().starts }

	/// The pixels shown, their rows packed.
	pub fn shown(&self) -> Vec<u8> {
		let state = self.0.get();
		let row = state.size.x as usize * 4;
		state.buffers[state.shown.expect("nothing is shown")]
			.chunks(row + Self::PADDING)
			.flat_map(|line| line[..row].to_vec())
			.collect()
	}

	pub fn padding_is_untouched(&self) -> bool {
		let state = self.0.get();
		let row = state.size.x as usize * 4;
		state.buffers.iter().all(|buffer| {
			buffer.chunks(row + Self::PADDING).all(|line| {
				line[row..].iter().all(|byte| *byte == Self::UNWRITTEN)
			})
		})
	}

	fn assert_allowed(&self) -> Result {
		match self.0.get().refusal {
			Some(reason) => bevybail!("{reason}"),
			None => OK,
		}
	}
}

impl ScreenDevice for TestScreen {
	fn mode(&self) -> ScreenMode {
		ScreenMode {
			size: self.0.get().size,
			refresh_hz: 60,
			millimeters: UVec2::ZERO,
		}
	}

	fn stride(&self) -> usize {
		self.0.get().size.x as usize * 4 + Self::PADDING
	}

	fn map(
		&mut self,
		buffer: usize,
		write: &mut dyn FnMut(&mut [u8]),
	) -> Result {
		self.assert_allowed()?;
		self.with(|state| {
			// what a person would see torn
			assert_ne!(state.shown, Some(buffer), "wrote the buffer shown");
			assert_eq!(state.flipping, None, "wrote during a flip");
			write(&mut state.buffers[buffer]);
		});
		OK
	}

	fn start(&mut self, buffer: usize) -> Result {
		self.assert_allowed()?;
		self.with(|state| {
			state.shown = Some(buffer);
			state.starts += 1;
		});
		OK
	}

	fn flip(&mut self, buffer: usize) -> Result {
		self.assert_allowed()?;
		self.with(|state| state.flipping = Some(buffer));
		OK
	}

	fn flipped(&mut self) -> Result<bool> {
		self.assert_allowed()?;
		self.with(|state| core::mem::take(&mut state.flipped) > 0)
			.xok()
	}

	fn is_connected(&self) -> bool { self.0.get().is_connected }

	fn watched(&self) -> Result<Option<OwnedFd>> { None.xok() }

	fn point(&mut self, tip: Option<IVec2>) -> Result {
		self.assert_allowed()?;
		self.with(|state| state.pointer = tip);
		OK
	}

	fn scanout(&self) -> Result<Scanout> {
		Scanout {
			card: File::open("/dev/null")?.into(),
			seat: File::open("/dev/null")?.into(),
			plane: 1,
			connector: 2,
			refresh_millihertz: 60_000,
		}
		.xok()
	}
}

/// On a surface, the hold of a [`TestGpu`]'s renderer.
#[derive(Component)]
#[expect(dead_code, reason = "held for the renderer's hold on it")]
pub(super) struct DrawnByTestGpu(Arc<()>);

/// A gpu showing nothing, which logs what it is asked in its seat's log.
#[derive(Clone)]
pub(super) struct TestGpu {
	seat: TestSeat,
	is_software: bool,
	/// Why it shows no screen, where it does not.
	refusal: Store<Option<SmolStr>>,
}

impl TestGpu {
	pub fn new(seat: &TestSeat) -> Self {
		Self {
			seat: seat.clone(),
			is_software: false,
			refusal: default(),
		}
	}

	pub fn software(seat: &TestSeat) -> Self {
		Self {
			is_software: true,
			..Self::new(seat)
		}
	}

	pub fn refuse(&self, reason: Option<&str>) {
		self.refusal.set(reason.map(SmolStr::new));
	}
}

impl ScreenAdapter for TestGpu {
	fn name(&self) -> SmolStr { "a gpu of a test's".into() }

	fn is_software(&self) -> bool { self.is_software }

	fn show(
		&self,
		surface: &mut EntityCommands,
		_: ScreenMode,
		_: Scanout,
	) -> Result<GpuHold> {
		if let Some(reason) = self.refusal.get() {
			bevybail!("{reason}");
		}
		let drawn = Arc::new(());
		let hold: Arc<dyn std::any::Any + Send + Sync> = drawn.clone();
		surface.insert(DrawnByTestGpu(drawn));
		self.seat.log("shown by the gpu");
		let seat = self.seat.clone();
		GpuHold::new(Arc::downgrade(&hold), move || {
			seat.log("given up by the gpu");
			OK
		})
		.xok()
	}

	fn hide(&self, surface: &mut EntityCommands) {
		self.seat.log("hidden by the gpu");
		surface.try_remove::<DrawnByTestGpu>();
	}
}

/// A seat whose events a case writes, shared with whoever takes it.
#[derive(Clone)]
pub(super) struct TestSeat {
	pub screen: TestScreen,
	events: Store<VecDeque<SeatEvent>>,
	log: Store<Vec<SmolStr>>,
	/// Why the seat is refused, where it is.
	refusal: Store<Option<SmolStr>>,
	/// Why the seat was lost.
	loss: Store<Option<SmolStr>>,
	/// Why another terminal is refused, where one is.
	switch_refusal: Store<Option<SmolStr>>,
}

impl TestSeat {
	pub fn new(size: UVec2) -> Self {
		Self {
			screen: TestScreen::new(size),
			events: default(),
			log: default(),
			refusal: default(),
			loss: default(),
			switch_refusal: default(),
		}
	}

	/// Answers every seat asked for with this one, a refused one asked for
	/// again at once.
	pub fn provider(&self) -> SeatProvider {
		let seat = self.clone();
		SeatProvider::new(Duration::ZERO, move |_| {
			if let Some(reason) = seat.refusal.get() {
				bevybail!("{reason}");
			}
			seat.log("taken");
			seat.push(SeatEvent::Held);
			(Box::new(HeldTestSeat(seat.clone())) as Box<dyn SeatDevice>).xok()
		})
	}

	pub fn push(&self, event: SeatEvent) {
		let mut events = self.events.get();
		events.push_back(event);
		self.events.set(events);
	}

	pub fn refuse(&self, reason: Option<&str>) {
		self.refusal.set(reason.map(SmolStr::new));
	}

	/// Refuses every other terminal asked for.
	pub fn refuse_switch(&self, reason: &str) {
		self.switch_refusal.set(Some(reason.into()));
	}

	/// The seat is lost once, as its daemon stopping does.
	pub fn lose(&self, reason: &str) { self.loss.set(Some(reason.into())); }

	fn log(&self, entry: impl Into<SmolStr>) { self.log.push(entry.into()); }

	/// What was asked of the seat since this was last read.
	pub fn take_log(&self) -> Vec<SmolStr> {
		let log = self.log.get();
		self.log.set(default());
		log
	}
}

/// The seat taken, given back as it drops.
struct HeldTestSeat(TestSeat);

impl Drop for HeldTestSeat {
	fn drop(&mut self) {
		self.0.events.set(default());
		self.0.log("given back");
	}
}

impl SeatDevice for HeldTestSeat {
	fn events(&mut self) -> Result<Vec<SeatEvent>> {
		if let Some(reason) = self.0.loss.get() {
			self.0.loss.set(None);
			bevybail!("{reason}");
		}
		let events = self.0.events.get().into_iter().collect::<Vec<_>>();
		self.0.events.set(default());
		events.xok()
	}

	fn release(&mut self) -> Result {
		self.0.log("released");
		OK
	}

	fn switch_to(&mut self, terminal: i32) -> Result {
		self.0.log(format!("switch to {terminal}"));
		match self.0.switch_refusal.get() {
			Some(reason) => bevybail!("{reason}"),
			None => OK,
		}
	}

	fn open_screen(&mut self, _: &Screen) -> Result<Box<dyn ScreenDevice>> {
		self.0.screen.assert_allowed()?;
		if !self.0.screen.is_connected() {
			bevybail!("no screen is connected");
		}
		self.0.screen.reopen();
		self.0.log("screen opened");
		(Box::new(self.0.screen.clone()) as Box<dyn ScreenDevice>).xok()
	}

	fn watched(&self) -> Result<Vec<OwnedFd>> { Vec::new().xok() }
}
