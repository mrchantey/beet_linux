//! [`Desk`], a page on a panel of pixels in memory, beside a Wayland server.
use super::*;
use crate::wayland::*;
use beet::exports::bevy::math::UVec2;
use beet::prelude::*;
use std::sync::Arc;
use std::sync::Mutex;

/// A world with a panel, a server and a room for what it launches.
pub struct Desk {
	pub app: App,
	pub panel: Entity,
	/// Where clients are launched from.
	pub room: Entity,
	pub engine: TestEngine,
}

/// Starts [`TestClient`]s in this process and any other program on the
/// machine as it is, neither in a unit of its own.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_insert = EnvironmentEngine::on_insert::<Self>)]
pub struct TestEngine {
	#[reflect(ignore)]
	clients: Arc<Mutex<Vec<TestClient>>>,
	/// What each scripted client told to be the only one was given.
	#[reflect(ignore)]
	only: Arc<Mutex<HashSet<Vec<SmolStr>>>>,
	/// The activation token each scripted client was launched with.
	#[reflect(ignore)]
	tokens: Arc<Mutex<Vec<SmolStr>>>,
}

impl TestEngine {
	/// The command a [`TestClient`] is, given its title and its color, and
	/// [`ONLY`](Self::ONLY) for one that exits at once where it runs already.
	pub const SCRIPTED: &'static str = "scripted";
	pub const ONLY: &'static str = "only";

	/// The last scripted client started, held by whoever takes it.
	pub fn take_client(&self) -> Option<TestClient> {
		self.clients.lock().unwrap().pop()
	}

	/// The token of the scripted client started last.
	pub fn last_token(&self) -> SmolStr {
		self.tokens.lock().unwrap().last().unwrap().clone()
	}
}

impl EnvironmentEngineProvider for TestEngine {
	fn id(&self) -> &'static str { "test" }
	fn limits(&self) -> EngineLimits { default() }
	fn build(&self, _spec: &EnvironmentSpec) -> SendBoxedFuture<Result> {
		Box::pin(async { OK })
	}
	fn start(
		&self,
		spec: &EnvironmentSpec,
		process: &ChildProcess,
	) -> SendBoxedFuture<Result<EnvironmentProcess>> {
		let envs = spec.process_envs(process);
		if process.command() != Self::SCRIPTED {
			let process = process
				.clone()
				.with_envs(envs)
				.with_cwd(spec.process_cwd(process));
			return Box::pin(async move {
				DirectEngine::spawn(
					process,
					KillOnDrop::new(|| {}),
					false,
					None,
				)
			});
		}
		self.tokens.lock().unwrap().push(
			envs.iter()
				.find(|(name, _)| name == "XDG_ACTIVATION_TOKEN")
				.map(|(_, token)| token.clone())
				.unwrap(),
		);
		if process.args().iter().any(|arg| arg == Self::ONLY)
			&& !self.only.lock().unwrap().insert(process.args().to_vec())
		{
			return Box::pin(async {
				EnvironmentProcess::new(None, None, None, async { 0.xok() })
					.xok()
			});
		}
		// it would find its socket only where its environment shares it
		let socket = envs
			.into_iter()
			.find(|(name, _)| name == "WAYLAND_DISPLAY")
			.map(|(_, path)| std::path::PathBuf::from(path.as_str()))
			.unwrap();
		spec.environment
			.shares
			.iter()
			.any(|share| {
				!share.writable && socket.parent() == Some(share.path.as_ref())
			})
			.xpect_true();
		let color = process.args()[1]
			.split(',')
			.map(|channel| channel.parse().unwrap())
			.collect::<Vec<u8>>();
		let (client, exited) = TestClient::connect(
			socket,
			&process.args()[0],
			color.try_into().unwrap(),
		);
		self.clients.lock().unwrap().push(client);
		Box::pin(async move {
			EnvironmentProcess::new(None, None, None, async move {
				exited.recv().await.ok();
				0.xok()
			})
			.xok()
		})
	}
	fn start_pty(
		&self,
		spec: &EnvironmentSpec,
		process: &ChildProcess,
		size: PtySize,
	) -> SendBoxedFuture<Result<PtyProcess>> {
		let process = process
			.clone()
			.with_envs(spec.process_envs(process))
			.with_cwd(spec.process_cwd(process));
		Box::pin(async move { PtyProcess::spawn(process, size) })
	}
}

impl Desk {
	pub const PANEL: UVec2 = UVec2::new(240, 120);

	/// The panel with its person at it, and the server serving.
	pub fn new() -> Self { Self::sized(Self::PANEL) }

	pub fn sized(panel: UVec2) -> Self {
		let mut app = App::new();
		app.add_plugins(MinimalPlugins);
		Self::of(app, panel, PixelFormat::Rgb888)
	}

	/// The desk in `app`, which has whatever runs and shows it.
	pub fn of(mut app: App, panel: UVec2, format: PixelFormat) -> Self {
		let engine = TestEngine::default();
		app.install_types::<(
			RealtimeParsePlugin,
			SurfaceInputPlugin,
			PixelPlugin,
			style::material::MaterialStylePlugin,
			BsxDefaultsPlugin,
			RouterPlugin,
			WaylandPlugin,
		)>();
		app.finish();
		app.cleanup();
		let world = app.world_mut();
		// two panes in a row, each filled by its view
		world
			.global_mut()
			.get_or_init::<RuleSet>()
			.extend_rules(vec![
				Rule::class("halves").with_value(
					style::properties::DisplayProp,
					style::Display::Flex,
				),
				Rule::class("half")
					.with_value(
						style::properties::Width,
						style::Length::Percent(50.),
					)
					.with_value(
						style::properties::Height,
						style::Length::ViewportHeight(100.),
					),
				Rule::new()
					.with_selector(Selector::state(View::ANY))
					.with_value(
						style::properties::Width,
						style::Length::Percent(100.),
					)
					.with_value(
						style::properties::Height,
						style::Length::Percent(100.),
					),
			]);
		let server = world.spawn(WaylandServer::default()).id();
		let room = world
			.spawn((
				Environment::new("room", AbsPath::new_unchecked("/tmp"))
					.with_inherit("PATH"),
				engine.clone(),
			))
			.id();
		let panel = Self::spawn_panel(world, panel, format);
		world.entity_mut(server).run_async_local(async |server| {
			server.call::<Request, Response>(Request::get("/")).await?;
			OK
		});
		let mut desk = Self {
			app,
			panel,
			room,
			engine,
		};
		desk.until("the server serves", |desk| {
			desk.world().get::<ServesWayland>(server).is_some()
		});
		desk
	}

	/// A panel with its person at it.
	fn spawn_panel(
		world: &mut World,
		size: UVec2,
		format: PixelFormat,
	) -> Entity {
		world
			.spawn((
				PixelBuffer::new(size, format),
				Pointer::default(),
				Keyboard,
				SurfaceRef::self_referential(),
				SurfaceCaller(Caller::Package),
			))
			.id()
	}

	/// Turns to a panel beside the one it was at, which is returned, of
	/// `scale` pixels to the css pixel. Whatever opens and takes what is typed
	/// from here on is on that.
	pub fn turn_to_another(&mut self, scale: f32) -> Entity {
		let another =
			Self::spawn_panel(self.world(), Self::PANEL, PixelFormat::Rgb888);
		let before = core::mem::replace(&mut self.panel, another);
		self.rescale(scale);
		before
	}

	/// Updates until `func` holds.
	#[track_caller]
	pub fn until(
		&mut self,
		what: &str,
		mut func: impl FnMut(&mut Self) -> bool,
	) {
		let started = Instant::now();
		while !func(self) {
			if started.elapsed() > Duration::from_secs(10) {
				panic!("never came to pass: {what}");
			}
			self.app.update();
			std::thread::sleep(Duration::from_millis(1));
		}
	}

	/// Launches `process` for `owner`, returning the key of its first window.
	#[track_caller]
	pub fn launch(&mut self, owner: Caller, process: ChildProcess) -> Rkey {
		let launched = Store::<Option<Rkey>>::default();
		let room = self.room;
		self.world().entity_mut(room).run_async_local(
			async move |room| -> Result {
				let client =
					WaylandClient::launch(&room, owner, process, None).await?;
				launched.set(Some(client.key));
				OK
			},
		);
		self.until("the client launches", |_| launched.get().is_some());
		launched.get().unwrap()
	}

	/// Mounts a router of `routes` where clients are launched from.
	pub fn route(&mut self, routes: &str) -> Entity {
		let room = self.room;
		self.open_in(ChildOf(room), &format!("<Router>{routes}</Router>"))
	}

	/// What `router` answers `caller` at `path`.
	#[track_caller]
	pub fn call(
		&mut self,
		router: Entity,
		caller: &Caller,
		path: &str,
	) -> (StatusCode, String) {
		let answered = Store::<Option<(StatusCode, String)>>::default();
		let mut request = Request::post(path);
		request.extensions.insert(caller.clone());
		self.world().entity_mut(router).run_async_local(
			async move |router| -> Result {
				let response = router.exchange(request).await;
				let status = response.status();
				answered.set(Some((status, response.text().await?)));
				OK
			},
		);
		self.until("the route answers", |_| answered.get().is_some());
		answered.get().unwrap()
	}

	/// Launches a scripted client whose window is `color`.
	#[track_caller]
	pub fn script(&mut self, title: &str, color: [u8; 4]) -> Scripted {
		let color = color.map(|channel| channel.to_string()).join(",");
		let key = self.launch(
			Caller::Package,
			ChildProcess::new(TestEngine::SCRIPTED)
				.with_args([title, color.as_str()]),
		);
		let window = self.window(&key);
		Scripted {
			key,
			window,
			client: self.engine.take_client().unwrap(),
		}
	}

	/// The window `key` names, once it shows something.
	#[track_caller]
	pub fn window(&mut self, key: &Rkey) -> Entity {
		self.until("the window opens", |desk| {
			desk.find_window(key)
				.is_some_and(|window| desk.frame(window).size() != UVec2::ZERO)
		});
		self.find_window(key).unwrap()
	}

	pub fn find_window(&mut self, key: &Rkey) -> Option<Entity> {
		self.world()
			.query_filtered::<(Entity, &Subject), With<WaylandWindow>>()
			.iter(self.app.world())
			.find(|(_, subject)| &subject.key == key)
			.map(|(entity, _)| entity)
	}

	pub fn frame(&mut self, window: Entity) -> PixelFrame {
		self.world().get::<PixelFrame>(window).unwrap().clone()
	}

	/// Opens a page on the panel with a pane for each of `keys`.
	pub fn open(&mut self, keys: &[&Rkey]) -> Entity {
		let panes = keys
			.iter()
			.map(|key| {
				format!(
					r#"<div class="half"><WaylandView {{View{{subject:"{key}"}}}}>closed</WaylandView></div>"#
				)
			})
			.collect::<String>();
		self.open_in(
			ChildOf(self.panel),
			&format!(r#"<div class="halves">{panes}</div>"#),
		)
	}

	/// Makes the panel a screen of `scale` pixels to the css pixel.
	pub fn rescale(&mut self, scale: f32) {
		let panel = self.panel;
		self.world()
			.entity_mut(panel)
			.insert(PixelBuffer::metrics(scale));
		self.settle();
	}

	/// The panel as a picture.
	pub fn picture(&mut self) -> Raster { self.picture_of(self.panel) }
}

impl SurfaceBench for Desk {
	fn app(&mut self) -> &mut App { &mut self.app }
}

/// A scripted client that has opened its window.
pub struct Scripted {
	pub key: Rkey,
	pub window: Entity,
	pub client: TestClient,
}

impl Scripted {
	/// Tells it to do `order`, returning all it heard until it had.
	#[track_caller]
	pub fn order(&self, desk: &mut Desk, order: Order) -> Vec<Heard> {
		self.client.order(order);
		self.hear(desk, |heard| heard == &Heard::Done)
	}

	/// Has it ask to be told of a frame, until one is shown, which it may hear
	/// of before its order is done.
	#[track_caller]
	pub fn see_frame(&self, desk: &mut Desk) {
		if !self
			.order(desk, Order::AskFrame)
			.contains(&Heard::FrameShown)
		{
			self.hear(desk, |heard| heard == &Heard::FrameShown);
		}
	}

	/// All it hears until something `is_last`.
	#[track_caller]
	pub fn hear(
		&self,
		desk: &mut Desk,
		is_last: impl Fn(&Heard) -> bool,
	) -> Vec<Heard> {
		let mut all = Vec::new();
		desk.until("the client hears", |_| {
			self.client.hear_until(&mut all, &is_last)
		});
		all
	}
}
