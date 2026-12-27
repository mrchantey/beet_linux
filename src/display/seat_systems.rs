use super::screen_gpu::*;
use super::seat_input::*;
use crate::prelude::*;
use async_io::Async;
use beet::exports::async_channel;
use beet::prelude::*;
use std::os::fd::OwnedFd;

/// Takes each [`Seat`] a surface names, writes what its keyboard and pointer do
/// as bevy's input messages, and gives it back.
///
/// Whatever is shown on the seat's screen: a [`Screen`]'s own frames are the
/// [`ScreenPlugin`]'s.
#[derive(Default)]
pub struct SeatPlugin;

impl Plugin for SeatPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<SurfaceInputPlugin>()
			.init_resource::<SeatProvider>()
			.init_non_send::<OpenSeats>()
			.init_non_send::<LeavingScreens>()
			.add_systems(
				PreUpdate,
				(let_screens_go, give_seats_back, take_seats, read_seats)
					.chain()
					.in_set(DriverInputSet),
			);
	}
}

/// Shows each surface holding a [`Screen`] on its seat's, by the cpu or, where
/// the runtime holds a [`ScreenGpu`], as its [`ScreenDriver`] says.
#[derive(Default)]
pub struct ScreenPlugin;

impl Plugin for ScreenPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<(SeatPlugin, PixelSurfacePlugin)>()
			.add_systems(
				PreUpdate,
				(open_screens, wait_for_screens)
					.chain()
					.after(DriverInputSet),
			)
			.add_systems(PostParseTree, show_screens.after(PixelRenderSet));
	}
}

/// The seats this process has asked for, by entity. They hold the devices of
/// libraries bound to the thread that opened them, so they are no component.
#[derive(Default)]
struct OpenSeats(HashMap<Entity, OpenSeat>);

struct OpenSeat {
	// the screens first, which are given up through the seat
	screens: HashMap<Entity, OpenScreen>,
	device: Box<dyn SeatDevice>,
	input: SeatInput,
	wake: FileWake,
	/// Whether another login session waits on this one to let the seat go.
	is_release_owed: bool,
}

struct OpenScreen {
	driver: HeldDriver,
	wake: FileWake,
}

/// Screens a gpu still draws to, by the seat each is of: hidden, and given up
/// once the renderer has let go, which is the update after.
#[derive(Default)]
struct LeavingScreens(Vec<(Entity, GpuDriver)>);

impl LeavingScreens {
	/// Whether a screen of `seat` is yet to be given up.
	fn is_of(&self, seat: Entity) -> bool {
		self.0.iter().any(|(leaving, _)| *leaving == seat)
	}

	/// Closes `screen` of `seat`, which showed `surface`.
	fn close(
		&mut self,
		seat: Entity,
		surface: Entity,
		screen: OpenScreen,
		commands: &mut Commands,
	) {
		let HeldDriver::Gpu(screen) = screen.driver else {
			return;
		};
		screen.hide(commands.get_entity(surface).ok().as_mut());
		self.0.push((seat, screen));
	}
}

/// On a seat, the task waking this process as its devices have something to say
/// or, for a refused one, as it is time to ask again.
#[derive(Component)]
#[expect(dead_code, reason = "held to be cancelled with its component")]
struct SeatWatch(AsyncTask);

/// On a surface, the task waking this process as a flip completes or, for a
/// refused screen, as it is time to open it again.
#[derive(Component)]
#[expect(dead_code, reason = "held to be cancelled with its component")]
struct ScreenWatch(AsyncTask);

/// System: each screen a gpu has let go of is given up.
fn let_screens_go(mut leaving: NonSendMut<LeavingScreens>) {
	if leaving.0.is_empty() {
		return;
	}
	leaving.0 = core::mem::take(&mut leaving.0)
		.into_iter()
		.filter_map(|(seat, screen)| {
			screen.try_release().map(|screen| (seat, screen))
		})
		.collect();
}

/// System: a screen yet to be given up is asked after again.
fn wait_for_screens(
	leaving: NonSend<LeavingScreens>,
	mut frames: MessageWriter<RequestFrame>,
) {
	if !leaving.0.is_empty() {
		frames.write(RequestFrame);
	}
}

/// System: a seat no surface names, or whose entity is gone, is given back.
fn give_seats_back(
	mut open: NonSendMut<OpenSeats>,
	mut leaving: NonSendMut<LeavingScreens>,
	mut seats: Query<&mut SeatState, With<SeatRefs>>,
	mut unnamed: Query<&mut SeatState, Without<SeatRefs>>,
	mut commands: Commands,
) {
	open.0.retain(|entity, seat| {
		if seats.get_mut(*entity).is_ok() {
			return true;
		}
		for (surface, screen) in seat.screens.drain() {
			leaving.close(*entity, surface, screen, &mut commands);
		}
		if leaving.is_of(*entity) {
			return true;
		}
		if let Ok(mut state) = unnamed.get_mut(*entity) {
			*state = SeatState::Free;
			commands.entity(*entity).try_remove::<SeatWatch>();
		}
		false
	});
}

/// System: a seat a surface names is asked for, then again after a refusal.
fn take_seats(
	mut open: NonSendMut<OpenSeats>,
	provider: Res<SeatProvider>,
	mut seats: Populated<
		(Entity, &Seat, &mut SeatState),
		(With<SeatRefs>, Without<SeatWatch>),
	>,
	mut commands: Commands,
) {
	for (entity, seat, mut state) in seats.iter_mut() {
		let taken = SeatInput::new(seat).and_then(|input| {
			let device = provider.open(seat)?;
			let watched = device.watched()?;
			(input, device, watched).xok()
		});
		match taken {
			Ok((input, device, watched)) => {
				*state = SeatState::Away;
				let (wake, woken) = FileWake::new(watched);
				open.0.insert(entity, OpenSeat {
					screens: default(),
					device,
					input,
					wake,
					is_release_owed: false,
				});
				commands
					.entity(entity)
					.queue_task_local(SeatWatch, move |_| woken);
			}
			Err(err) => refuse(
				entity,
				&mut *state,
				SeatState::Refused,
				SeatWatch,
				err,
				provider.retry(),
				&mut commands,
			),
		}
	}
}

/// Puts `state` as refused for what `err` says, and has the `Watch` a refusal
/// holds taken off once `retry` has passed, so it is asked for again.
fn refuse<State: 'static + PartialEq, Watch: Component>(
	entity: Entity,
	state: &mut State,
	refused: fn(SmolStr) -> State,
	watch: fn(AsyncTask) -> Watch,
	err: BevyError,
	retry: Duration,
	commands: &mut Commands,
) {
	let reason = BevyhowError::unlocated(&err.to_string());
	let refusal = refused(reason.as_str().into());
	// said once, however often it is asked for again
	if *state != refusal {
		warn!("{reason}");
		*state = refusal;
	}
	commands
		.entity(entity)
		.queue_task_local(watch, move |entity| async move {
			time_ext::sleep(retry).await;
			entity.take::<Watch>().await.map(drop)
		});
}

/// System: what each seat held has to say, its keys and pointer written as the
/// messages of the surface it works.
fn read_seats(
	mut open: NonSendMut<OpenSeats>,
	mut leaving: NonSendMut<LeavingScreens>,
	provider: Res<SeatProvider>,
	mut seats: Query<(&SeatRefs, &mut SeatState)>,
	surfaces: Query<WorkedSurfaceQuery>,
	mut screens: Query<(Entity, &mut ScreenState)>,
	mut messages: InputMessages,
	mut frames: MessageWriter<RequestFrame>,
	mut commands: Commands,
) {
	let now = Instant::now();
	open.0.retain(|&entity, seat| {
		let Ok((refs, mut state)) = seats.get_mut(entity) else {
			return true;
		};
		let surface = refs
			.surface()
			.and_then(|surface| surfaces.get(surface).ok())
			.map(|surface| surface.worked());
		let read = seat.read(
			entity,
			&mut leaving,
			surface,
			now,
			&mut state,
			&mut screens,
			&mut messages,
			&mut commands,
		);
		if seat.input.is_repeating() {
			frames.write(RequestFrame);
		}
		match read {
			Ok(()) => true,
			Err(err) => {
				if let Some(surface) = surface {
					seat.input.release(surface, now, &mut messages);
				}
				seat.close_screens(
					entity,
					&mut leaving,
					|_| true,
					&mut screens,
					&mut commands,
				);
				refuse(
					entity,
					&mut *state,
					SeatState::Refused,
					SeatWatch,
					err,
					provider.retry(),
					&mut commands,
				);
				false
			}
		}
	});
}

/// What a [`WorkedSurface`] is read from.
#[derive(QueryData)]
struct WorkedSurfaceQuery {
	entity: Entity,
	metrics: &'static SurfaceMetrics,
	buffer: &'static PixelBuffer,
}

impl WorkedSurfaceQueryItem<'_, '_> {
	fn worked(&self) -> WorkedSurface {
		WorkedSurface {
			entity: self.entity,
			size: self.buffer.size().as_vec2(),
			scale: self.metrics.window_scale,
		}
	}
}

impl OpenSeat {
	/// Answers everything the seat has to say.
	fn read(
		&mut self,
		seat: Entity,
		leaving: &mut LeavingScreens,
		surface: Option<WorkedSurface>,
		now: Instant,
		state: &mut Mut<SeatState>,
		screens: &mut Query<(Entity, &mut ScreenState)>,
		messages: &mut InputMessages,
		commands: &mut Commands,
	) -> Result {
		let events = self.device.events()?;
		self.wake.answered();
		for event in events {
			match event {
				SeatEvent::Held => {
					// another login session has used its screens since
					for screen in self.screens.values_mut() {
						if let HeldDriver::Cpu(driver) = &mut screen.driver {
							driver.restart();
						}
					}
					state.set_if_neq(SeatState::Held);
				}
				SeatEvent::Away => {
					if let Some(surface) = surface {
						self.input.release(surface, now, messages);
					}
					if state.set_if_neq(SeatState::Away) {
						info!(
							"the seat is another login session's, the page \
							 kept until it is back"
						);
					}
					// a gpu's frame shown to a screen it has lost waits on it
					// forever, so its screens are closed until the seat is back
					self.close_screens(
						seat,
						leaving,
						|driver| matches!(driver, HeldDriver::Gpu(_)),
						screens,
						commands,
					);
					self.is_release_owed = true;
				}
				SeatEvent::ScreensChanged => {
					self.follow_screens(seat, leaving, screens, commands)
				}
				event => {
					let asked = surface.and_then(|surface| {
						self.input.write(event, surface, now, messages)
					});
					if let Some(terminal) = asked {
						// refused, the seat is held as it was
						if let Err(err) = self.device.switch_to(terminal) {
							warn!(
								"terminal {terminal} was not switched to: {}",
								BevyhowError::unlocated(&err.to_string())
							);
						}
					}
				}
			}
		}
		if let Some(surface) = surface {
			self.input.repeat(surface.entity, now, messages);
		}
		if self.is_release_owed && !leaving.is_of(seat) {
			self.is_release_owed = false;
			self.device.release()?;
		}
		OK
	}

	/// Closes each screen taken away, and has each refused tried again.
	fn follow_screens(
		&mut self,
		seat: Entity,
		leaving: &mut LeavingScreens,
		screens: &mut Query<(Entity, &mut ScreenState)>,
		commands: &mut Commands,
	) {
		self.close_screens(
			seat,
			leaving,
			|driver| !driver.device().is_connected(),
			screens,
			commands,
		);
		for (surface, state) in screens.iter() {
			if matches!(state, ScreenState::Refused(_)) {
				commands.entity(surface).try_remove::<ScreenWatch>();
			}
		}
	}

	/// Closes each screen `is_closed` holds of.
	fn close_screens(
		&mut self,
		seat: Entity,
		leaving: &mut LeavingScreens,
		is_closed: impl Fn(&HeldDriver) -> bool,
		screens: &mut Query<(Entity, &mut ScreenState)>,
		commands: &mut Commands,
	) {
		for (surface, screen) in self
			.screens
			.extract_if(|_, screen| is_closed(&screen.driver))
		{
			leaving.close(seat, surface, screen, commands);
			if let Ok((_, mut state)) = screens.get_mut(surface) {
				*state = ScreenState::Closed;
				commands.entity(surface).try_remove::<ScreenWatch>();
			}
		}
	}
}

/// System: each surface's screen is opened once its seat is held, the surface
/// taking its size and scale, and given up with the surface.
fn open_screens(
	mut open: NonSendMut<OpenSeats>,
	mut leaving: NonSendMut<LeavingScreens>,
	provider: Res<SeatProvider>,
	gpu: Option<Res<ScreenGpu>>,
	seats: Query<&SeatState>,
	mut surfaces: Query<(
		Entity,
		&Screen,
		&SeatRef,
		&mut ScreenState,
		&mut PixelBuffer,
		&mut SurfaceMetrics,
		Option<&ScreenDriver>,
		Has<GpuFailure>,
		Has<ScreenWatch>,
	)>,
	mut commands: Commands,
) {
	for (entity, seat) in open.0.iter_mut() {
		for (surface, screen) in seat.screens.extract_if(|surface, _| {
			!surfaces
				.get(*surface)
				.is_ok_and(|(_, _, named, ..)| named.0 == *entity)
		}) {
			leaving.close(*entity, surface, screen, &mut commands);
		}
	}
	for (
		entity,
		screen,
		seat,
		mut state,
		mut buffer,
		mut metrics,
		choice,
		has_failed,
		is_watched,
	) in surfaces.iter_mut()
	{
		if is_watched
			|| leaving.is_of(seat.0)
			|| seats.get(seat.0) != Ok(&SeatState::Held)
		{
			continue;
		}
		let Some(seat) = open.0.get_mut(&seat.0) else {
			continue;
		};
		let opened = seat.device.open_screen(screen).and_then(|device| {
			let (mode, watched) = (device.mode(), device.watched()?);
			let driver = HeldDriver::open(
				device,
				choice.copied().unwrap_or_default(),
				gpu.as_deref(),
				has_failed,
				&mut commands.entity(entity),
			)?;
			// a gpu reads of its own flips
			let watched =
				watched.filter(|_| matches!(driver, HeldDriver::Cpu(_)));
			(driver, mode, watched).xok()
		});
		match opened {
			Ok((driver, mode, watched)) => {
				info!(
					"the page is on a {}x{} screen at {} Hz, shown by {}",
					mode.size.x,
					mode.size.y,
					mode.refresh_hz,
					driver.shown_by()
				);
				buffer.resize(mode.size);
				metrics.set_if_neq(PixelBuffer::metrics(mode.scale()));
				*state = ScreenState::Open(mode);
				let (wake, woken) =
					FileWake::new(watched.into_iter().collect());
				if matches!(driver, HeldDriver::Gpu(_)) {
					// the one before it is no fault of this one's
					commands.entity(entity).try_remove::<GpuFailure>();
				}
				seat.screens.insert(entity, OpenScreen { driver, wake });
				commands
					.entity(entity)
					.queue_task_local(ScreenWatch, move |_| woken);
			}
			Err(err) => refuse(
				entity,
				&mut *state,
				ScreenState::Refused,
				ScreenWatch,
				err,
				provider.retry(),
				&mut commands,
			),
		}
	}
}

/// System: what each surface repainted, and its pointer, shown on its screen.
fn show_screens(
	mut open: NonSendMut<OpenSeats>,
	mut leaving: NonSendMut<LeavingScreens>,
	provider: Res<SeatProvider>,
	seats: Query<&SeatState>,
	mut surfaces: Query<(
		&mut PixelBuffer,
		Option<&Pointer>,
		&mut ScreenState,
		Option<&GpuFailure>,
	)>,
	mut commands: Commands,
) {
	for (entity, seat) in open.0.iter_mut() {
		if seats.get(*entity) != Ok(&SeatState::Held) {
			continue;
		}
		let refused = seat.screens.extract_if(|surface, screen| {
			let Ok((mut buffer, pointer, mut state, failure)) =
				surfaces.get_mut(*surface)
			else {
				return false;
			};
			let pointer = pointer
				.and_then(|pointer| pointer.position)
				.map(|position| position.as_ivec2());
			let shown = match &mut screen.driver {
				HeldDriver::Gpu(gpu) => match failure {
					Some(GpuFailure(reason)) => Err(bevyhow!("{reason}")),
					None => gpu.point(pointer),
				},
				// taking its damage is no change to the page
				HeldDriver::Cpu(driver) => show_by_cpu(
					driver,
					buffer.bypass_change_detection(),
					pointer,
				),
			};
			screen.wake.answered();
			let Err(err) = shown else {
				return false;
			};
			refuse(
				*surface,
				&mut *state,
				ScreenState::Refused,
				ScreenWatch,
				err,
				provider.retry(),
				&mut commands,
			);
			true
		});
		for (surface, screen) in refused.collect::<Vec<_>>() {
			leaving.close(*entity, surface, screen, &mut commands);
		}
	}
}

fn show_by_cpu(
	driver: &mut CpuDriver,
	buffer: &mut PixelBuffer,
	pointer: Option<beet::exports::bevy::math::IVec2>,
) -> Result {
	let started = Instant::now();
	if driver.show(buffer, pointer)? {
		debug!(
			"frame {} shown in {:?}",
			driver.frame_count(),
			started.elapsed()
		);
	}
	OK
}

/// Brings an update each time a device has something to say, whose systems
/// [`answer`](Self::answered) it.
struct FileWake(async_channel::Sender<()>);

impl FileWake {
	/// A wake for `files`, and the task that is it until cancelled, a task's own
	/// wake bringing an update.
	fn new(files: Vec<OwnedFd>) -> (Self, impl Future<Output = Result>) {
		let (answered, answers) = async_channel::bounded(1);
		(Self(answered), Self::wait(files, answers))
	}

	/// What the files had to say has been read.
	fn answered(&self) {
		// one answer is as good as many
		self.0.try_send(()).ok();
	}

	/// A file is readable for as long as it is unread, so once one is, none is
	/// waited on again before they are answered.
	async fn wait(
		files: Vec<OwnedFd>,
		answers: async_channel::Receiver<()>,
	) -> Result {
		let files = files
			.into_iter()
			.map(Async::new_nonblocking)
			.collect::<Result<Vec<_>, _>>()?;
		while let Some(ready) =
			async_ext::race_all(files.iter().map(Async::readable)).await
		{
			ready?;
			if answers.recv().await.is_err() {
				break;
			}
		}
		OK
	}
}

#[cfg(test)]
mod test {
	use super::super::test_seat::*;
	use super::*;
	use beet::exports::bevy::input::keyboard::KeyCode;
	use beet::exports::bevy::input::keyboard::KeyboardInput;
	use beet::exports::bevy::math::IVec2;
	use beet::exports::bevy::math::UVec2;
	use beet::exports::bevy::math::Vec2;
	use std::sync::Arc;
	use std::sync::atomic::AtomicUsize;
	use std::sync::atomic::Ordering;
	use std::task::Context;
	use std::task::Poll;
	use std::task::Wake;
	use std::task::Waker;

	/// The kernel's numbers for what a case presses.
	const KEY_ENTER: u32 = 28;
	const KEY_TAB: u32 = 15;
	const KEY_A: u32 = 30;
	const LEFT_BUTTON: u32 = 0x110;

	/// A page of one group on `seat`'s screen.
	struct Case {
		app: App,
		seat: TestSeat,
		seat_entity: Entity,
		surface: Entity,
	}

	impl Case {
		/// Shown by a gpu, its screen `seat`'s.
		fn with_gpu(seat: &TestSeat) -> Self {
			let mut case = Self::new(seat.clone());
			case.app.insert_resource(ScreenGpu::new(TestGpu::new(seat)));
			case
		}

		fn new(seat: TestSeat) -> Self {
			let mut app = App::new();
			app.add_plugins((
				MinimalPlugins,
				AsyncPlugin,
				ScreenPlugin,
				BsxDefaultsPlugin,
			))
			.insert_resource(seat.provider());
			let seat_entity = app.world_mut().spawn(Seat::default()).id();
			let surface = app
				.world_mut()
				.spawn((
					Screen::buffer(),
					Screen::default(),
					SeatRef(seat_entity),
					Pointer::default(),
					SurfaceRef::self_referential(),
					rsx! {
						<main><details>
							<summary>"more"</summary>
							<p>"what was folded"</p>
						</details></main>
					},
				))
				.id();
			Self {
				app,
				seat,
				seat_entity,
				surface,
			}
		}

		/// Updates until `is_reached`, each frame's flip completing after it.
		async fn until(&mut self, is_reached: impl Fn(&World) -> bool) {
			for _ in 0..200 {
				self.app.update();
				self.seat.screen.refresh();
				if is_reached(self.app.world()) {
					return;
				}
				async_ext::yield_now().await;
			}
			panic!(
				"never reached: the seat is {:?} and its screen {:?}",
				self.seat_state(),
				self.screen_state()
			);
		}

		async fn until_open(&mut self) {
			let surface = self.surface;
			self.until(|world| {
				matches!(
					world.get::<ScreenState>(surface),
					Some(ScreenState::Open(_))
				)
			})
			.await;
			self.rest();
		}

		/// Enough updates for everything asked for to be on the screen.
		fn rest(&mut self) {
			for _ in 0..4 {
				self.app.update();
				self.seat.screen.refresh();
			}
		}

		fn send(&mut self, events: impl IntoIterator<Item = SeatEvent>) {
			for event in events {
				self.seat.push(event);
			}
			self.rest();
		}

		fn press(&mut self, code: u32) {
			self.send(
				[true, false].map(|pressed| SeatEvent::Key { code, pressed }),
			);
		}

		fn seat_state(&self) -> SeatState {
			self.app
				.world()
				.get::<SeatState>(self.seat_entity)
				.unwrap()
				.clone()
		}

		fn screen_state(&self) -> ScreenState {
			self.app
				.world()
				.get::<ScreenState>(self.surface)
				.unwrap()
				.clone()
		}

		/// The first element tagged `tag`.
		fn element(&mut self, tag: &str) -> Entity {
			let world = self.app.world_mut();
			world
				.query::<(Entity, &Element)>()
				.iter(world)
				.find(|(_, element)| element.tag() == tag)
				.unwrap()
				.0
		}

		fn is_unfolded(&mut self) -> bool {
			let details = self.element("details");
			self.app.world_mut().with_state::<ElementQuery, _>(|query| {
				query.get(details).unwrap().attribute("open").is_some()
			})
		}

		/// Whether the screen shows the page as it is, its pointer hidden.
		fn is_shown(&self) -> bool {
			self.app
				.world()
				.get::<PixelBuffer>(self.surface)
				.unwrap()
				.bytes() == self.seat.screen.shown().as_slice()
		}
	}

	const SIZE: UVec2 = UVec2::new(640, 480);

	/// A key and a pointer each unfold a group of a page shown on the screen,
	/// which took its size.
	#[beet::test]
	async fn a_page_is_shown_and_worked() {
		let mut case = Case::new(TestSeat::new(SIZE));
		case.until_open().await;
		case.seat_state().xpect_eq(SeatState::Held);
		case.is_shown().xpect_true();
		let folded = case.seat.screen.shown();
		// by key
		case.is_unfolded().xpect_false();
		case.press(KEY_TAB);
		case.press(KEY_ENTER);
		case.is_unfolded().xpect_true();
		case.is_shown().xpect_true();
		(case.seat.screen.shown() == folded).xpect_false();
		// by pointer
		let summary = case.element("summary");
		let middle = case
			.app
			.world()
			.get::<LayoutRect>(summary)
			.unwrap()
			.0
			.center();
		let part = (middle.as_vec2() + 0.5) / SIZE.as_vec2();
		case.send([SeatEvent::PointerAt(part)]);
		case.app
			.world()
			.get::<Pointer>(case.surface)
			.unwrap()
			.position
			.unwrap()
			.as_ivec2()
			.xpect_eq(middle);
		case.is_shown().xpect_false();
		case.send([true, false].map(|pressed| SeatEvent::Button {
			code: LEFT_BUTTON,
			pressed,
		}));
		case.is_unfolded().xpect_false();
	}

	/// Keys pressed faster than the page is drawn each act on what the one
	/// before them did.
	#[beet::test]
	async fn keys_of_one_update_act_in_turn() {
		let mut case = Case::new(TestSeat::new(SIZE));
		case.until_open().await;
		case.send([KEY_TAB, KEY_ENTER].into_iter().flat_map(|code| {
			[true, false].map(|pressed| SeatEvent::Key { code, pressed })
		}));
		case.is_unfolded().xpect_true();
		case.is_shown().xpect_true();
	}

	/// A page at rest gives the screen no frame.
	#[beet::test]
	async fn rests_with_the_page() {
		let mut case = Case::new(TestSeat::new(SIZE));
		case.until_open().await;
		let shown = case.seat.screen.shown_buffer();
		for _ in 0..5 {
			case.app.update();
			case.seat.screen.refresh();
			case.seat.screen.shown_buffer().xpect_eq(shown);
		}
	}

	/// A seat refused is asked for again, and taken once it is given.
	#[beet::test]
	async fn asks_again_for_a_refused_seat() {
		let seat = TestSeat::new(SIZE);
		seat.refuse(Some("seatd is not running"));
		let mut case = Case::new(seat);
		let seat_entity = case.seat_entity;
		case.until(|world| {
			world.get::<SeatState>(seat_entity)
				== Some(&SeatState::Refused("seatd is not running".into()))
		})
		.await;
		case.seat.refuse(None);
		case.until_open().await;
		case.is_shown().xpect_true();
	}

	/// A seat lost lets go of its keys and screen, and is taken again.
	#[beet::test]
	async fn takes_a_lost_seat_again() {
		let mut case = Case::new(TestSeat::new(SIZE));
		case.until_open().await;
		case.send([SeatEvent::Key {
			code: KEY_A,
			pressed: true,
		}]);
		case.seat.lose("the seat was lost");
		case.app.update();
		case.seat_state()
			.xpect_eq(SeatState::Refused("the seat was lost".into()));
		case.screen_state().xpect_eq(ScreenState::Closed);
		case.app.update();
		case.app
			.world()
			.resource::<ButtonInput<KeyCode>>()
			.pressed(KeyCode::KeyA)
			.xpect_false();
		case.until_open().await;
		case.seat.take_log().xpect_eq(vec![
			SmolStr::new("taken"),
			"screen opened".into(),
			"given back".into(),
			"taken".into(),
			"screen opened".into(),
		]);
		case.is_shown().xpect_true();
	}

	/// Another login session has the screen until the seat is held again, the page
	/// then shown whole over what it left, its keys let go.
	#[beet::test]
	async fn gives_the_seat_to_another_login_session() {
		let mut case = Case::new(TestSeat::new(SIZE));
		case.until_open().await;
		case.seat.take_log();
		case.send([
			SeatEvent::Key {
				code: KEY_A,
				pressed: true,
			},
			SeatEvent::Away,
		]);
		case.seat_state().xpect_eq(SeatState::Away);
		case.seat
			.take_log()
			.xpect_eq(vec![SmolStr::new("released")]);
		case.app
			.world()
			.resource::<ButtonInput<KeyCode>>()
			.pressed(KeyCode::KeyA)
			.xpect_false();
		// nothing is shown on a screen that is not this process's
		case.seat.screen.scribble();
		let details = case.element("details");
		ElementWorldMut::new(case.app.world_mut().entity_mut(details))
			.set_attribute("open", true);
		case.rest();
		case.is_shown().xpect_false();
		case.send([SeatEvent::Held]);
		case.seat_state().xpect_eq(SeatState::Held);
		case.is_shown().xpect_true();
	}

	/// A combination naming another terminal asks for it.
	#[beet::test]
	async fn asks_for_another_terminal() {
		let (left_ctrl, left_alt, f2) = (29, 56, 60);
		let mut case = Case::new(TestSeat::new(SIZE));
		case.until_open().await;
		case.seat.take_log();
		case.send([left_ctrl, left_alt, f2].map(|code| SeatEvent::Key {
			code,
			pressed: true,
		}));
		case.seat
			.take_log()
			.xpect_eq(vec![SmolStr::new("switch to 2")]);
		// with no such terminal the page stays as it is
		let f3 = 61;
		case.press(f3);
		case.seat
			.take_log()
			.xpect_eq(vec![SmolStr::new("switch to 3")]);
		case.seat_state().xpect_eq(SeatState::Held);
		case.is_shown().xpect_true();
	}

	/// Counts the wakes of one future, passing each on to its task's.
	struct CountedWake {
		count: AtomicUsize,
		task: Waker,
	}

	impl Wake for CountedWake {
		fn wake(self: Arc<Self>) {
			self.count.fetch_add(1, Ordering::SeqCst);
			self.task.wake_by_ref();
		}
	}

	/// A device yet to be read is waited on once, and again once it is.
	#[beet::test]
	async fn wakes_once_for_what_is_not_yet_read() {
		use std::io::Read;
		use std::io::Write;
		let (mut device, mut file) =
			std::os::unix::net::UnixStream::pair().unwrap();
		let watched = file.try_clone().unwrap().into();
		let (wake, woken) = FileWake::new(vec![watched]);
		// its own wakes, the steps' timers waking the task they share
		let task =
			std::future::poll_fn(|cx| Poll::Ready(cx.waker().clone())).await;
		let wakes = Arc::new(CountedWake {
			count: default(),
			task,
		});
		let waker = Waker::from(wakes.clone());
		let mut woken = Box::pin(woken);
		let counted = std::future::poll_fn(move |_| {
			woken.as_mut().poll(&mut Context::from_waker(&waker))
		});
		let steps = async {
			for _ in 0..2 {
				wakes.count.store(0, Ordering::SeqCst);
				device.write_all(b"a").unwrap();
				while wakes.count.load(Ordering::SeqCst) == 0 {
					time_ext::sleep(Duration::from_millis(1)).await;
				}
				// unread for a while, where a wait on it would spin
				time_ext::sleep(Duration::from_millis(50)).await;
				wakes.count.load(Ordering::SeqCst).xpect_less_than(5);
				file.read_exact(&mut [0]).unwrap();
				wake.answered();
			}
		};
		beet::exports::futures_lite::future::or(steps, async {
			counted.await.unwrap();
		})
		.await;
	}

	/// A screen unplugged is closed and one plugged in is opened, the seat held
	/// throughout.
	#[beet::test]
	async fn follows_a_screen_unplugged() {
		let mut case = Case::new(TestSeat::new(SIZE));
		case.until_open().await;
		case.seat.screen.plug(false);
		case.send([SeatEvent::ScreensChanged]);
		case.screen_state()
			.xpect_eq(ScreenState::Refused("no screen is connected".into()));
		case.seat_state().xpect_eq(SeatState::Held);
		case.seat.screen.plug(true);
		case.until_open().await;
		case.is_shown().xpect_true();
	}

	/// A screen refusing a frame is closed and opened again.
	#[beet::test]
	async fn opens_a_refused_screen_again() {
		let mut case = Case::new(TestSeat::new(SIZE));
		case.until_open().await;
		case.seat.screen.refuse(Some("permission denied"));
		case.send([SeatEvent::PointerMoved(Vec2::ONE)]);
		case.screen_state()
			.xpect_eq(ScreenState::Refused("permission denied".into()));
		case.seat.screen.refuse(None);
		case.until_open().await;
		case.seat.screen.starts().xpect_eq(2);
	}

	/// The seat goes back once nothing is shown on it.
	#[beet::test]
	async fn gives_the_seat_back_with_its_surface() {
		let mut case = Case::new(TestSeat::new(SIZE));
		case.until_open().await;
		case.seat.take_log();
		let surface = case.surface;
		case.app.world_mut().entity_mut(surface).despawn();
		case.app.update();
		case.seat_state().xpect_eq(SeatState::Free);
		case.seat
			.take_log()
			.xpect_eq(vec![SmolStr::new("given back")]);
	}

	/// A server shows its page on the screen it names, and gives the seat back
	/// as it is shut down.
	#[beet::test]
	async fn a_server_shut_down_gives_the_seat_back() {
		let seat = TestSeat::new(SIZE);
		let mut app = App::new();
		app.add_plugins((
			MinimalPlugins,
			AsyncPlugin,
			RouterPlugin,
			DisplayPlugin,
		))
		.insert_resource(seat.provider());
		let world = app.world_mut();
		let server = world
			.spawn((
				ScreenServer {
					default_boot: true,
					connector: "HDMI-A-2".into(),
				},
				children![(Router::with_defaults(), children![
					render_action::fixed_func_route("", || {
						rsx! { <p>"home"</p> }
					})
				])],
			))
			.flush();
		world.entity_mut(server).run_async_local(
			async move |server: AsyncEntity| {
				server
					.call::<Request, Response>(Request::get("/"))
					.await
					.ok();
			},
		);
		// updates until the last entry logged is `entry`
		let until = async |entry: &str, app: &mut App| {
			for _ in 0..200 {
				app.update();
				seat.screen.refresh();
				if seat.log_entries().last().is_some_and(|last| last == entry) {
					return;
				}
				time_ext::sleep(Duration::from_millis(5)).await;
			}
			panic!("never reached {entry}: {:?}", seat.log_entries());
		};
		until("screen opened", &mut app).await;
		let world = app.world_mut();
		world
			.query_once::<&Screen>()
			.first()
			.unwrap()
			.connector
			.xpect_eq("HDMI-A-2");
		world.entity_mut(server).remove::<Running<Response>>();
		until("given back", &mut app).await;
	}

	/// The messages a held key and two keyboards write.
	#[beet::test]
	async fn repeats_the_key_held() {
		let mut case = Case::new(TestSeat::new(SIZE));
		let written = Store::new_vec();
		let mut cursor =
			beet::exports::bevy::ecs::message::MessageCursor::default();
		case.app.add_systems(
			Update,
			move |messages: Res<Messages<KeyboardInput>>| {
				for key in cursor.read(&messages) {
					written.push((
						key.key_code,
						key.state.is_pressed(),
						key.repeat,
					));
				}
			},
		);
		case.until_open().await;
		let key = |pressed| SeatEvent::Key {
			code: KEY_A,
			pressed,
		};
		// a second keyboard's press of a key already held is no other press
		case.send([key(true), key(true), key(false)]);
		time_ext::sleep(Duration::from_millis(450)).await;
		case.rest();
		case.send([key(false)]);
		let len = written.len();
		written.get().xpect_eq(vec![
			(KeyCode::KeyA, true, false),
			(KeyCode::KeyA, true, true),
			(KeyCode::KeyA, false, false),
		]);
		time_ext::sleep(Duration::from_millis(60)).await;
		case.rest();
		written.len().xpect_eq(len);
	}

	/// A mouse's motion is in css px and stops at the screen's edges.
	#[beet::test]
	async fn a_mouse_stays_on_the_screen() {
		let mut case = Case::new(TestSeat::new(SIZE));
		case.until_open().await;
		let mut moved = |delta| {
			case.send([SeatEvent::PointerMoved(delta)]);
			case.app
				.world()
				.get::<Pointer>(case.surface)
				.unwrap()
				.position
				.unwrap()
				.as_ivec2()
		};
		// from the middle
		moved(Vec2::new(10., -20.)).xpect_eq(IVec2::new(330, 220));
		moved(Vec2::splat(-5000.)).xpect_eq(IVec2::ZERO);
		moved(Vec2::splat(5000.)).xpect_eq(SIZE.as_ivec2() - 1);
	}

	/// A gpu shows the page, the pointer is the device's own to draw, and the
	/// two buffers the cpu would fill are never flipped between.
	#[beet::test]
	async fn a_gpu_shows_the_page() {
		let seat = TestSeat::new(UVec2::new(320, 240));
		let mut case = Case::with_gpu(&seat);
		case.until_open().await;
		seat.take_log().xpect_eq(vec![
			"taken",
			"screen opened",
			"shown by the gpu",
		]);
		case.send([SeatEvent::PointerAt(Vec2::splat(0.5))]);
		seat.screen.pointer().xpect_eq(Some(IVec2::new(160, 120)));
		seat.screen.starts().xpect_eq(1);
		seat.screen.shown_buffer().xpect_eq(Some(1));
		// worked by the same seat
		case.press(KEY_TAB);
		case.press(KEY_ENTER);
		case.is_unfolded().xpect_true();
	}

	/// The gpu gives a screen up before the seat goes to another session, and
	/// takes it again on return.
	#[beet::test]
	async fn a_gpu_lets_go_before_the_seat_does() {
		let seat = TestSeat::new(UVec2::new(320, 240));
		let mut case = Case::with_gpu(&seat);
		case.until_open().await;
		seat.take_log();
		case.send([SeatEvent::Away]);
		case.seat_state().xpect_eq(SeatState::Away);
		case.screen_state().xpect_eq(ScreenState::Closed);
		seat.take_log().xpect_eq(vec![
			"hidden by the gpu",
			"given up by the gpu",
			"released",
		]);
		seat.push(SeatEvent::Held);
		case.until_open().await;
		seat.take_log()
			.xpect_eq(vec!["screen opened", "shown by the gpu"]);
		// and before it is given back
		case.app.world_mut().entity_mut(case.surface).despawn();
		case.rest();
		seat.take_log()
			.xpect_eq(vec!["given up by the gpu", "given back"]);
	}

	/// A screen plugged in again is the gpu's again.
	#[beet::test]
	async fn a_gpu_follows_a_screen_unplugged() {
		let seat = TestSeat::new(UVec2::new(320, 240));
		let mut case = Case::with_gpu(&seat);
		case.until_open().await;
		seat.take_log();
		seat.screen.plug(false);
		case.send([SeatEvent::ScreensChanged]);
		seat.take_log()
			.xpect_eq(vec!["hidden by the gpu", "given up by the gpu"]);
		seat.screen.plug(true);
		seat.push(SeatEvent::ScreensChanged);
		case.until_open().await;
		seat.take_log()
			.xpect_eq(vec!["screen opened", "shown by the gpu"]);
	}

	/// A gpu that stops showing the page loses the screen, to the cpu unless it
	/// alone was asked for.
	#[beet::test]
	async fn a_gpu_that_fails_loses_the_screen() {
		for choice in [ScreenDriver::Auto, ScreenDriver::Gpu] {
			let seat = TestSeat::new(UVec2::new(320, 240));
			let mut case = Case::with_gpu(&seat);
			let surface = case.surface;
			case.app.world_mut().entity_mut(surface).insert(choice);
			case.until_open().await;
			seat.take_log();
			case.app
				.world_mut()
				.entity_mut(surface)
				.insert(GpuFailure("it shows no frame".into()));
			case.until(|world| {
				world.get::<ScreenState>(surface)
					== Some(&ScreenState::Refused("it shows no frame".into()))
			})
			.await;
			case.until_open().await;
			let log = seat.take_log();
			log[..3].xpect_eq([
				"hidden by the gpu",
				"given up by the gpu",
				"screen opened",
			]);
			case.app
				.world()
				.entity(surface)
				.contains::<DrawnByTestGpu>()
				.xpect_eq(choice == ScreenDriver::Gpu);
			// the page is still worked, whichever shows it
			case.press(KEY_TAB);
			case.press(KEY_ENTER);
			case.is_unfolded().xpect_true();
		}
	}

	/// A mode the kernel refuses is said whichever shows the page, and asked
	/// for again.
	#[beet::test]
	async fn a_refused_mode_is_said_and_asked_for_again() {
		for choice in [ScreenDriver::Gpu, ScreenDriver::Auto, ScreenDriver::Cpu]
		{
			let seat = TestSeat::new(UVec2::new(320, 240));
			seat.screen.refuse(Some("the mode is out of its range"));
			let mut case = Case::with_gpu(&seat);
			let surface = case.surface;
			case.app.world_mut().entity_mut(surface).insert(choice);
			case.until(|world| {
				matches!(
					world.get::<ScreenState>(surface),
					Some(ScreenState::Refused(reason))
						if reason.contains("out of its range")
				)
			})
			.await;
			case.seat_state().xpect_eq(SeatState::Held);
			seat.screen.refuse(None);
			case.until_open().await;
			case.app
				.world()
				.entity(surface)
				.contains::<DrawnByTestGpu>()
				.xpect_eq(choice != ScreenDriver::Cpu);
		}
	}

	/// The cpu takes over from a gpu refused or a software one, unless the gpu
	/// is what was asked for.
	#[beet::test]
	async fn the_cpu_takes_over_from_a_refused_gpu() {
		let opened = async |gpu: fn(&TestSeat) -> ScreenGpu, choice| {
			let seat = TestSeat::new(UVec2::new(320, 240));
			let mut case = Case::new(seat.clone());
			case.app.insert_resource(gpu(&seat));
			let surface = case.surface;
			case.app.world_mut().entity_mut(surface).insert(choice);
			case.until(|world| {
				!matches!(
					world.get::<ScreenState>(surface),
					Some(ScreenState::Closed)
				)
			})
			.await;
			let is_gpu = case
				.app
				.world()
				.entity(surface)
				.contains::<DrawnByTestGpu>();
			(case.screen_state(), is_gpu)
		};
		let refused: fn(&TestSeat) -> ScreenGpu = |seat| {
			let gpu = TestGpu::new(seat);
			gpu.refuse(Some("the display is another's"));
			ScreenGpu::new(gpu)
		};
		let software: fn(&TestSeat) -> ScreenGpu =
			|seat| ScreenGpu::new(TestGpu::software(seat));
		let absent: fn(&TestSeat) -> ScreenGpu =
			|_| ScreenGpu::refused("no driver");
		for gpu in [refused, software, absent] {
			for choice in [ScreenDriver::Auto, ScreenDriver::Cpu] {
				let (state, is_gpu) = opened(gpu, choice).await;
				matches!(state, ScreenState::Open(_)).xpect_true();
				is_gpu.xpect_false();
			}
		}
		opened(software, ScreenDriver::Gpu).await.1.xpect_true();
		for (gpu, reason) in
			[(refused, "the display is another's"), (absent, "no driver")]
		{
			let (state, is_gpu) = opened(gpu, ScreenDriver::Gpu).await;
			is_gpu.xpect_false();
			let ScreenState::Refused(said) = state else {
				panic!("the screen is {state:?}");
			};
			said.xpect_contains(reason);
		}
	}
}
