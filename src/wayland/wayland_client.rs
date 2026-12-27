//! [`WaylandClient`], a program this runtime launched to draw its own
//! windows, and [`WaylandClientQuery`], who may do what to one.
use super::*;
use async_io::Async;
use beet::exports::futures_lite::AsyncBufReadExt;
use beet::exports::futures_lite::AsyncReadExt;
use beet::exports::futures_lite::StreamExt;
use beet::exports::futures_lite::future;
use beet::exports::futures_lite::io::BufReader;
use beet::prelude::*;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixListener;

/// A program drawing windows for a [`WaylandServer`], on an entity of its own
/// whose children are its [`WaylandWindow`]s.
///
/// It is ended by its owner ([`WaylandClientQuery::kill_client`]), by its program
/// exiting and as its server stops. Despawning it kills its program with all
/// that started, and its windows go with it. That is not closing a window,
/// which asks ([`EndSubject`]), nor closing a view, which ends nothing.
#[derive(Debug, Component)]
pub struct WaylandClient {
	/// What names it, and the first window it opens, so whoever launched it
	/// shows that window by a key known before it opens.
	key: Rkey,
	/// Who launched it, the owner of each of its windows.
	owner: Caller,
	/// The program, as it may be shown.
	command: SmolStr,
	/// What it was given.
	args: Vec<SmolStr>,
	/// The page showing a window of it by its key, where whoever launched it
	/// is sent to one.
	page: Option<KeyedPage>,
	/// When it was launched.
	launched: Instant,
	/// When it last opened a window, and that window's key.
	last_opened: Option<(Instant, Rkey)>,
	/// Who waits for the next window it opens, told its key
	/// ([`WaylandClient::until_open`]).
	waiting: Vec<OnceValue<Rkey>>,
	/// The keys of those that handed it what they were launched for, for a
	/// while.
	handed: Vec<Rkey>,
	/// The key of each window a launch waited for, which whoever launched it is
	/// sent to.
	awaited: HashSet<Rkey>,
}

/// A [`WaylandClient`] as its owner is told of it.
#[derive(Debug, Clone, PartialEq, Eq, Reflect, Serialize, Deserialize)]
pub struct WaylandClientInfo {
	/// What names it.
	pub key: Rkey,
	/// Its program.
	pub command: SmolStr,
	/// Its windows, the oldest first.
	pub windows: Vec<WaylandWindowInfo>,
}

/// A [`WaylandWindow`] as its owner is told of it.
#[derive(Debug, Clone, PartialEq, Eq, Reflect, Serialize, Deserialize)]
pub struct WaylandWindowInfo {
	/// The key a view shows it by.
	pub key: Rkey,
	/// What it calls itself.
	pub title: SmolStr,
	/// The program it says it is of.
	pub app_id: SmolStr,
}

/// Holds the program of a [`WaylandClient`], killing it as it drops.
#[derive(Component)]
struct ClientProgram(#[allow(dead_code)] AsyncTask);

/// Holds the task serving a [`WaylandClient`]'s connections and the directory
/// its socket is in, both gone with it.
#[derive(Component)]
struct ClientConnections {
	_serving: AsyncTask,
	_directory: TempDir,
}

impl WaylandClient {
	/// Its socket's name in the directory shared with it.
	const SOCKET: &'static str = "wayland-0";
	/// How long a program has to open its first window, by when a slow one
	/// has.
	pub const OPENS_WITHIN: Duration = Duration::from_secs(60);
	/// How long a program already running has to open the window another
	/// launch of it asked of it, by when the one it has is shown instead.
	const HANDED_WITHIN: Duration = Duration::from_secs(2);

	/// Launches `process` for `owner` in the environment `place` is beneath,
	/// on the runtime's [`WaylandServer`]. It is given its socket and nothing
	/// of this launch's own configuration, nor any other display of the
	/// machine. Each window is shown by `page`, where it has one.
	///
	/// # Errors
	/// Errors where `place` is in no environment, no server is serving or the
	/// program does not start.
	pub async fn launch(
		place: &AsyncEntity,
		owner: Caller,
		process: ChildProcess,
		page: Option<KeyedPage>,
	) -> Result<WaylandClientInfo> {
		let (mut spec, engine) = place
			.with_state::<EnvironmentQuery, _>(|entity, environments| {
				environments.resolve(entity)
			})
			.await??;
		let info = WaylandClientInfo {
			key: Tid::now().into(),
			command: process.command().clone(),
			windows: default(),
		};
		let client = Self {
			key: info.key.clone(),
			owner,
			command: info.command.clone(),
			args: process.args().to_vec(),
			page,
			launched: Instant::now(),
			last_opened: None,
			waiting: default(),
			handed: default(),
			awaited: default(),
		};
		let (client, directory) = place
			.world()
			.with(move |world: &mut World| client.spawn(world))
			.await?;
		let client = place.world().entity(client);
		// one that cannot be shared read only is the machine itself, where the
		// program could write it whatever is declared
		let is_writable = engine.limits().no_read_only_share;
		spec.environment =
			spec.environment.with_share(directory.clone(), is_writable);
		let process = process
			.without_launch_env()
			.without_env("DISPLAY")
			.without_env("WAYLAND_SOCKET")
			.with_env(
				"WAYLAND_DISPLAY",
				directory.join(Self::SOCKET).to_string(),
			);
		match engine.start(&spec, &process).await {
			Ok(process) => {
				client
					.with(move |mut client| {
						let program = client.run_task(move |client| {
							Self::hold(client, process)
						});
						client.insert(ClientProgram(program));
					})
					.await?;
				info.xok()
			}
			Err(err) => {
				client.despawn().await.ok();
				Err(err)
			}
		}
	}

	/// Spawns the client on the world's server, its socket open, returning
	/// the directory the socket is in.
	fn spawn(self, world: &mut World) -> Result<(Entity, AbsPath)> {
		let (server, layout) = world
			.query_filtered::<(Entity, &WaylandServer), With<ServesWayland>>()
			.iter(world)
			.next()
			.map(|(entity, server)| (entity, server.keyboard_layout.clone()))
			.ok_or_else(|| {
				bevyhow!(
					"no Wayland server is serving, run with `--server={}`",
					WaylandServer::NAME
				)
			})?;
		let directory = Self::socket_directory()?;
		let path = AbsPath::clone(&directory);
		let listener = Async::<UnixListener>::bind(path.join(Self::SOCKET))?;
		let display = ClientDisplay::new(&layout)?;
		let said = Async::new_nonblocking(display.readable()?)?;
		let mut client = world.spawn((self, display, WaylandClientOf(server)));
		let connections = client.run_task(move |client| {
			Self::hold_connections(client, listener, said)
		});
		let client = client
			.insert(ClientConnections {
				_serving: connections,
				_directory: directory,
			})
			.id();
		(client, path).xok()
	}

	/// A directory of its own for its socket, which only this process's user
	/// enters: in the runtime directory a login session gives them, else among
	/// the machine's temporary ones.
	fn socket_directory() -> Result<TempDir> {
		let directory = match env_ext::var("XDG_RUNTIME_DIR") {
			Ok(runtime) if fs_ext::is_dir(runtime.as_str()) => {
				TempDir::new_in(AbsPath::new(runtime.as_str())?.join("beet"))?
			}
			_ => TempDir::new()?,
		};
		fs_ext::create_dir_private(directory.path())?;
		directory.xok()
	}

	/// Serves the client as long as it can be, ending it once it cannot.
	async fn hold_connections(
		client: AsyncEntity,
		listener: Async<UnixListener>,
		said: Async<OwnedFd>,
	) -> Result {
		if let Err(err) = Self::serve(client.clone(), listener, said).await {
			warn!("a Wayland client is served no longer: {err}");
			client.despawn().await.ok();
		}
		OK
	}

	/// Takes each connection of the client and answers what it says as it
	/// says it.
	async fn serve(
		client: AsyncEntity,
		listener: Async<UnixListener>,
		said: Async<OwnedFd>,
	) -> Result {
		loop {
			AsyncSpawner::idle(future::or(
				listener.readable(),
				said.readable(),
			))
			.await?;
			// either may be ready, and neither waits where it is not
			while let Ok((stream, _)) = listener.get_ref().accept() {
				stream.set_nonblocking(true)?;
				client
					.get_mut::<ClientDisplay, _>(move |mut display| {
						if let Err(err) = display.connect(stream) {
							debug!("a Wayland connection was refused: {err}");
						}
					})
					.await?;
			}
			client
				.with_world(|world, client| {
					world.run_system_cached_with::<_, Result, _, _>(
						wayland_window::serve_client,
						client,
					)
				})
				.await???;
			// a client that never stops talking is always readable
			async_ext::yield_now().await;
		}
	}

	/// Holds the program until it exits, then despawns the client.
	async fn hold(
		client: AsyncEntity,
		mut process: EnvironmentProcess,
	) -> Result {
		process.stdin.take();
		// read, else a program that prints stops once the pipe is full
		let print = async |output: Option<Box<_>>| {
			let Some(output) = output else {
				return;
			};
			Self::log_lines(output).await
		};
		let printed = future::zip(
			print(process.stdout.take()),
			print(process.stderr.take()),
		);
		let exit = AsyncSpawner::idle(future::or(process.wait(), async {
			printed.await;
			future::pending().await
		}))
		.await;
		match exit {
			Ok(0) => {
				debug!("a Wayland client exited");
				Self::hand_on(&client).await?;
			}
			Ok(code) => info!("a Wayland client exited {code}"),
			Err(err) => warn!("a Wayland client was lost: {err}"),
		}
		client.despawn().await.ok();
		OK
	}

	/// Has whoever waits for a window of `client` wait for one of the same
	/// program already running, which it may have asked to open one before it
	/// exited, as a browser does.
	async fn hand_on(client: &AsyncEntity) -> Result {
		let running = client
			.with_state::<Query<(Entity, &mut Self)>, _>(
				|entity, mut clients| {
					let (_, mut client) = clients.get_mut(entity).ok()?;
					if client.last_opened.is_some() {
						return None;
					}
					let waiting = core::mem::take(&mut client.waiting);
					let key = client.key.clone();
					let owner = client.owner.clone();
					let program = (client.command.clone(), client.args.clone());
					let launched = client.launched;
					let (running, mut other) =
						clients.iter_mut().find(|(other, client)| {
							*other != entity
								&& client.last_opened.is_some()
								&& client.owner == owner && (
								&client.command,
								&client.args,
							) == (
								&program.0, &program.1,
							)
						})?;
					other.waiting.extend(waiting);
					other.handed.push(key);
					// it may have opened one by now
					if other
						.last_opened
						.as_ref()
						.is_some_and(|(opened, _)| *opened > launched)
					{
						other.answer_waiting();
					}
					Some(running)
				},
			)
			.await?;
		if let Some(running) = running {
			time_ext::sleep(Self::HANDED_WITHIN).await;
			client
				.world()
				.entity(running)
				.get_mut::<Self, _>(|mut client| {
					client.handed.clear();
					client.answer_waiting()
				})
				.await
				.ok();
		}
		OK
	}

	/// Tells whoever waits for a window of the last it opened.
	fn answer_waiting(&mut self) {
		if let Some((_, key)) = &self.last_opened {
			for waiting in self.waiting.drain(..) {
				waiting.signal(key.clone());
			}
		}
	}

	/// Logs each line `output` has.
	async fn log_lines(output: impl AsyncReadExt + Unpin) {
		let mut lines = BufReader::new(output).lines();
		while let Some(Ok(line)) = lines.next().await {
			debug!("a Wayland client printed: {line}");
		}
	}

	/// Waits for the client `key` names to open its first window, returning
	/// the key of that: its own, or where it handed what it was launched for to
	/// the same program already running, that of the window that one shows it
	/// in.
	///
	/// # Errors
	/// Errors where it goes before it opens one, and where it opens none
	/// `within` that long, which ends it, since nothing shows it to end it by.
	pub async fn until_open(
		world: &AsyncWorld,
		key: &Rkey,
		within: Duration,
	) -> Result<Rkey> {
		let (opened, until_open) = OnceValue::oneshot();
		let client = key.clone();
		world
			.with(move |world: &mut World| {
				let running =
					world.query::<&mut Self>().iter_mut(world).find(|other| {
						other.key == client || other.handed.contains(&client)
					});
				match running {
					Some(other)
						if other.key == client
							&& other.last_opened.is_some() =>
					{
						opened.signal(client)
					}
					Some(mut other) => other.waiting.push(opened),
					// dropped, which answers with nothing
					None => {}
				}
			})
			.await;
		match async_ext::timeout(within, until_open.answer()).await {
			Ok(opened) => opened.ok_or_else(|| {
				bevyhow!("the program exited before it opened a window")
			}),
			Err(_) => {
				let client = key.clone();
				world
					.with(move |world: &mut World| {
						let client = world
							.query::<(Entity, &Self)>()
							.iter(world)
							.find(|(_, other)| other.key == client)
							.map(|(entity, _)| entity);
						if let Some(client) = client {
							world.entity_mut(client).despawn();
						}
					})
					.await;
				bevybail!("the program opened no window within {within:?}")
			}
		}
	}

	/// What names it.
	pub fn key(&self) -> &Rkey { &self.key }

	/// Who launched it.
	pub fn owner(&self) -> &Caller { &self.owner }

	/// Its program.
	pub fn command(&self) -> &SmolStr { &self.command }

	/// The page showing a window of it by its key.
	pub fn page(&self) -> Option<&KeyedPage> { self.page.as_ref() }

	/// The key of the next window it opens, its own for the first alone.
	pub(super) fn window_key(&mut self) -> Rkey {
		let key = match self.last_opened {
			None => self.key.clone(),
			Some(_) => Tid::now().into(),
		};
		if !self.waiting.is_empty() {
			self.awaited.insert(key.clone());
		}
		self.last_opened = Some((Instant::now(), key.clone()));
		self.answer_waiting();
		key
	}

	/// Whether a launch waited for the window `key` names, and shows it.
	pub(crate) fn is_awaited(&self, key: &Rkey) -> bool {
		self.awaited.contains(key)
	}
}

/// Finds the clients and windows a caller owns, any other's being the same as
/// one that never was.
#[derive(SystemParam)]
pub struct WaylandClientQuery<'w, 's> {
	clients: Query<
		'w,
		's,
		(Entity, &'static WaylandClient, Option<&'static Children>),
	>,
	windows: Query<'w, 's, (Entity, &'static WaylandWindow, &'static Subject)>,
	leases: LeaseQuery<'w, 's>,
	commands: Commands<'w, 's>,
}

impl WaylandClientQuery<'_, '_> {
	/// Each client `caller` launched, the oldest first.
	pub fn list(&self, caller: &Caller) -> Vec<WaylandClientInfo> {
		let mut clients = self
			.clients
			.iter()
			.filter(|(_, client, _)| caller.is_owner(&client.owner))
			.map(|(_, client, children)| WaylandClientInfo {
				key: client.key.clone(),
				command: client.command.clone(),
				windows: children
					.into_iter()
					.flatten()
					.filter_map(|window| self.windows.get(*window).ok())
					.map(|(_, window, subject)| WaylandWindowInfo {
						key: subject.key.clone(),
						title: window.title.clone(),
						app_id: window.app_id.clone(),
					})
					.collect(),
			})
			.collect::<Vec<_>>();
		clients.sort_by(|first, second| first.key.cmp(&second.key));
		clients
	}

	/// Kills the program of the client `key` names, whatever its windows
	/// hold unsaved.
	///
	/// # Errors
	/// Errors where `caller` launched no such client.
	pub fn kill_client(&mut self, caller: &Caller, key: &Rkey) -> Result {
		let client = self
			.clients
			.iter()
			.find(|(_, client, _)| {
				&client.key == key && caller.is_owner(&client.owner)
			})
			.map(|(entity, ..)| entity)
			.ok_or_else(|| Self::unknown("client", key))?;
		self.commands.entity(client).try_despawn();
		OK
	}

	/// Asks the window `key` names to close, which its client may answer with
	/// a question of its own.
	///
	/// # Errors
	/// Errors where `caller` owns no such window.
	pub fn close_window(&mut self, caller: &Caller, key: &Rkey) -> Result {
		self.windows
			.iter()
			.find(|(_, _, subject)| &subject.key == key)
			.and_then(|(window, ..)| {
				self.leases.end_subject(window, caller).ok()
			})
			.ok_or_else(|| Self::unknown("window", key))
	}

	/// The error of a key naming nothing of its caller's.
	fn unknown(kind: &str, key: &Rkey) -> BevyError {
		HttpError::new(
			StatusCode::NOT_FOUND,
			format!("you have no Wayland {kind} `{key}`"),
		)
		.into()
	}
}
