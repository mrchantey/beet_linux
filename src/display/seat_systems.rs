use super::seat_input::*;
use crate::prelude::*;
use async_io::Async;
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
			.init_non_send::<HeldSeats>()
			.add_systems(
				PreUpdate,
				(give_seats_back, take_seats, read_seats)
					.chain()
					.in_set(DriverInputSet),
			);
	}
}

/// Shows each surface holding a [`Screen`] on its seat's.
#[derive(Default)]
pub struct ScreenPlugin;

impl Plugin for ScreenPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<(SeatPlugin, PixelSurfacePlugin)>()
			.add_systems(PreUpdate, open_screens.after(DriverInputSet))
			.add_systems(PostParseTree, show_screens.after(PixelRenderSet));
	}
}

/// The seats this process has asked for, by entity. They hold the devices of
/// libraries bound to the thread that opened them, so they are no component.
#[derive(Default)]
struct HeldSeats(HashMap<Entity, HeldSeat>);

struct HeldSeat {
	// the screens first, which are given up through the seat
	screens: HashMap<Entity, ScreenDriver>,
	device: Box<dyn SeatDevice>,
	input: SeatInput,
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

/// System: a seat no surface names, or whose entity is gone, is given back.
fn give_seats_back(
	mut held: NonSendMut<HeldSeats>,
	mut seats: Query<&mut SeatState, With<SeatRefs>>,
	mut all: Query<&mut SeatState, Without<SeatRefs>>,
	mut commands: Commands,
) {
	held.0.retain(|entity, _| {
		if seats.get_mut(*entity).is_ok() {
			return true;
		}
		if let Ok(mut state) = all.get_mut(*entity) {
			*state = SeatState::Free;
			commands.entity(*entity).try_remove::<SeatWatch>();
		}
		false
	});
}

/// System: a seat a surface names is asked for, then again after a refusal.
fn take_seats(
	mut held: NonSendMut<HeldSeats>,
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
				held.0.insert(entity, HeldSeat {
					screens: default(),
					device,
					input,
				});
				commands
					.entity(entity)
					.queue_task_local(SeatWatch, move |_| wake_on(watched));
			}
			Err(err) => {
				refuse_seat(entity, &mut state, err, &provider, &mut commands)
			}
		}
	}
}

/// Reports why a seat is refused or lost, and has it asked for again.
fn refuse_seat(
	entity: Entity,
	state: &mut SeatState,
	err: BevyError,
	provider: &SeatProvider,
	commands: &mut Commands,
) {
	let reason = reason(&err);
	// said once, however often it is asked for again
	if *state != SeatState::Refused(reason.clone()) {
		warn!("{reason}");
		*state = SeatState::Refused(reason);
	}
	let retry = provider.retry();
	commands.entity(entity).queue_task_local(
		SeatWatch,
		move |entity| async move {
			time_ext::sleep(retry).await;
			entity.take::<SeatWatch>().await.map(drop)
		},
	);
}

/// What `err` says to a person, without the line of code it came from.
fn reason(err: &BevyError) -> SmolStr {
	err.to_string().lines().next().unwrap_or_default().into()
}

/// System: what each seat held has to say, its keys and pointer written as the
/// messages of the surface it works.
fn read_seats(
	mut held: NonSendMut<HeldSeats>,
	provider: Res<SeatProvider>,
	mut seats: Query<(&SeatRefs, &mut SeatState)>,
	surfaces: Query<SurfaceScale>,
	mut screens: Query<(Entity, &mut ScreenState)>,
	mut messages: InputMessages,
	mut frames: MessageWriter<RequestFrame>,
	mut commands: Commands,
) {
	let now = Instant::now();
	held.0.retain(|&entity, seat| {
		let Ok((refs, mut state)) = seats.get_mut(entity) else {
			return true;
		};
		let surface = refs
			.surface()
			.and_then(|surface| surfaces.get(surface).ok())
			.map(|surface| surface.worked());
		let read = seat.read(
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
				seat.close_screens(&mut screens, &mut commands);
				refuse_seat(entity, &mut state, err, &provider, &mut commands);
				false
			}
		}
	});
}

/// A surface's extent.
#[derive(QueryData)]
struct SurfaceScale {
	entity: Entity,
	metrics: &'static SurfaceMetrics,
	buffer: &'static PixelBuffer,
}

impl SurfaceScaleItem<'_, '_> {
	fn worked(&self) -> WorkedSurface {
		WorkedSurface {
			entity: self.entity,
			size: self.buffer.size().as_vec2(),
			scale: self.metrics.window_scale,
		}
	}
}

impl HeldSeat {
	/// Answers everything the seat has to say.
	fn read(
		&mut self,
		surface: Option<WorkedSurface>,
		now: Instant,
		state: &mut Mut<SeatState>,
		screens: &mut Query<(Entity, &mut ScreenState)>,
		messages: &mut InputMessages,
		commands: &mut Commands,
	) -> Result {
		for event in self.device.events()? {
			match event {
				SeatEvent::Held => {
					// another session has used its screens since
					for driver in self.screens.values_mut() {
						driver.restart();
					}
					state.set_if_neq(SeatState::Held);
				}
				SeatEvent::Away => {
					if let Some(surface) = surface {
						self.input.release(surface, now, messages);
					}
					state.set_if_neq(SeatState::Away);
					self.device.release()?;
				}
				SeatEvent::ScreensChanged => {
					self.follow_screens(screens, commands)
				}
				event => {
					let asked = surface.and_then(|surface| {
						self.input.write(event, surface, now, messages)
					});
					if let Some(terminal) = asked {
						self.device.switch_to(terminal)?;
					}
				}
			}
		}
		if let Some(surface) = surface {
			self.input.repeat(surface.entity, now, messages);
		}
		OK
	}

	/// Closes each screen taken away, and has each refused tried again.
	fn follow_screens(
		&mut self,
		screens: &mut Query<(Entity, &mut ScreenState)>,
		commands: &mut Commands,
	) {
		self.screens.retain(|surface, driver| {
			let is_connected = driver.device().is_connected();
			if !is_connected {
				Self::close_screen(*surface, screens, commands);
			}
			is_connected
		});
		for (surface, state) in screens.iter() {
			if matches!(state, ScreenState::Refused(_)) {
				commands.entity(surface).try_remove::<ScreenWatch>();
			}
		}
	}

	fn close_screens(
		&mut self,
		screens: &mut Query<(Entity, &mut ScreenState)>,
		commands: &mut Commands,
	) {
		for (surface, _) in self.screens.drain() {
			Self::close_screen(surface, screens, commands);
		}
	}

	fn close_screen(
		surface: Entity,
		screens: &mut Query<(Entity, &mut ScreenState)>,
		commands: &mut Commands,
	) {
		if let Ok((_, mut state)) = screens.get_mut(surface) {
			*state = ScreenState::Closed;
			commands.entity(surface).try_remove::<ScreenWatch>();
		}
	}
}

/// System: each surface's screen is opened once its seat is held, the surface
/// taking its size and scale, and given up with the surface.
fn open_screens(
	mut held: NonSendMut<HeldSeats>,
	provider: Res<SeatProvider>,
	seats: Query<&SeatState>,
	mut surfaces: Query<(
		Entity,
		&Screen,
		&SeatRef,
		&mut ScreenState,
		&mut PixelBuffer,
		&mut SurfaceMetrics,
		Has<ScreenWatch>,
	)>,
	mut commands: Commands,
) {
	for (entity, seat) in held.0.iter_mut() {
		seat.screens.retain(|surface, _| {
			surfaces
				.get(*surface)
				.is_ok_and(|(_, _, named, ..)| named.0 == *entity)
		});
	}
	for (
		entity,
		screen,
		seat,
		mut state,
		mut buffer,
		mut metrics,
		is_watched,
	) in surfaces.iter_mut()
	{
		if is_watched || seats.get(seat.0) != Ok(&SeatState::Held) {
			continue;
		}
		let Some(seat) = held.0.get_mut(&seat.0) else {
			continue;
		};
		let opened = seat.device.open_screen(screen).and_then(|device| {
			let watched = device.watched()?;
			(ScreenDriver::new(device), watched).xok()
		});
		match opened {
			Ok((driver, watched)) => {
				let mode = driver.mode();
				info!(
					"the page is on a {}x{} screen at {} Hz",
					mode.size.x, mode.size.y, mode.refresh_hz
				);
				buffer.resize(mode.size);
				metrics.set_if_neq(PixelBuffer::metrics(mode.scale()));
				*state = ScreenState::Open(mode);
				seat.screens.insert(entity, driver);
				commands
					.entity(entity)
					.queue_task_local(ScreenWatch, move |_| {
						wake_on(watched.into_iter().collect())
					});
			}
			Err(err) => {
				refuse_screen(entity, &mut state, err, &provider, &mut commands)
			}
		}
	}
}

/// Reports why a screen is refused or lost, and has it opened again.
fn refuse_screen(
	surface: Entity,
	state: &mut ScreenState,
	err: BevyError,
	provider: &SeatProvider,
	commands: &mut Commands,
) {
	let reason = reason(&err);
	if *state != ScreenState::Refused(reason.clone()) {
		warn!("{reason}");
		*state = ScreenState::Refused(reason);
	}
	let retry = provider.retry();
	commands.entity(surface).queue_task_local(
		ScreenWatch,
		move |surface| async move {
			time_ext::sleep(retry).await;
			surface.take::<ScreenWatch>().await.map(drop)
		},
	);
}

/// System: what each surface repainted, and its pointer, shown on its screen.
fn show_screens(
	mut held: NonSendMut<HeldSeats>,
	provider: Res<SeatProvider>,
	seats: Query<&SeatState>,
	mut surfaces: Query<(&mut PixelBuffer, Option<&Pointer>, &mut ScreenState)>,
	mut commands: Commands,
) {
	for (entity, seat) in held.0.iter_mut() {
		if seats.get(*entity) != Ok(&SeatState::Held) {
			continue;
		}
		seat.screens.retain(|surface, driver| {
			let Ok((mut buffer, pointer, mut state)) =
				surfaces.get_mut(*surface)
			else {
				return true;
			};
			let started = Instant::now();
			let pointer = pointer
				.and_then(|pointer| pointer.position)
				.map(|position| position.as_ivec2());
			// taking its damage is no change to the page
			let buffer = buffer.bypass_change_detection();
			match driver.show(buffer, pointer) {
				Ok(true) => {
					debug!(
						"frame {} shown in {:?}",
						driver.frame_count(),
						started.elapsed()
					);
					true
				}
				Ok(false) => true,
				Err(err) => {
					refuse_screen(
						*surface,
						&mut state,
						err,
						&provider,
						&mut commands,
					);
					false
				}
			}
		});
	}
}

/// Wakes this process each time one of `files` is readable, until it is
/// cancelled: a task's own wake brings the update whose systems read them.
async fn wake_on(files: Vec<OwnedFd>) -> Result {
	let files = files
		.into_iter()
		.map(Async::new_nonblocking)
		.collect::<Result<Vec<_>, _>>()?;
	let mut waits = files
		.iter()
		.map(|file| {
			let wait: std::pin::Pin<Box<dyn Future<Output = Result>>> =
				Box::pin(async move {
					loop {
						file.readable().await?;
					}
				});
			wait
		})
		.collect::<Vec<_>>();
	// polled together, ending with the first that errors
	futures_lite::future::poll_fn(|cx| {
		for wait in &mut waits {
			if let std::task::Poll::Ready(ended) = wait.as_mut().poll(cx) {
				return std::task::Poll::Ready(ended);
			}
		}
		std::task::Poll::Pending
	})
	.await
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

	/// The kernel's numbers for what a case presses.
	const KEY_ENTER: u32 = 28;
	const KEY_TAB: u32 = 15;
	const KEY_A: u32 = 30;
	const LEFT_BUTTON: u32 = 0x110;

	/// A page of one group on `seat`'s screen.
	struct Case {
		app: App,
		seat: TestSeat,
		/// The [`Seat`]'s entity.
		held: Entity,
		surface: Entity,
	}

	impl Case {
		fn new(seat: TestSeat) -> Self {
			let mut app = App::new();
			app.add_plugins((
				MinimalPlugins,
				AsyncPlugin,
				ScreenPlugin,
				BsxDefaultsPlugin,
			))
			.insert_resource(seat.provider());
			let held = app.world_mut().spawn(Seat::default()).id();
			let surface = app
				.world_mut()
				.spawn((
					Screen::buffer(),
					Screen::default(),
					SeatRef(held),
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
				held,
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
				.get::<SeatState>(self.held)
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
		let held = case.held;
		case.until(|world| {
			world.get::<SeatState>(held)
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

	/// Another session has the screen until the seat is held again, the page
	/// then shown whole over what it left, its keys let go.
	#[beet::test]
	async fn gives_the_seat_to_another_session() {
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
		// nothing is shown on a screen that is not this session's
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
}
