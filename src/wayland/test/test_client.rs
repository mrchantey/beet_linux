//! [`TestClient`], a Wayland client told what to do by a test and telling it
//! what it hears, on a thread of its own as another process would be.
use beet::exports::async_channel;
use beet::exports::bevy::math::IVec2;
use beet::exports::bevy::math::URect;
use beet::exports::bevy::math::UVec2;
use beet::prelude::*;
use std::fs::File;
use std::os::fd::AsFd;
use std::os::unix::fs::FileExt;
use std::path::PathBuf;
use std::sync::mpsc;
use wayland_client::Connection;
use wayland_client::Dispatch;
use wayland_client::EventQueue;
use wayland_client::QueueHandle;
use wayland_client::WEnum;
use wayland_client::delegate_noop;
use wayland_client::globals::GlobalList;
use wayland_client::globals::GlobalListContents;
use wayland_client::globals::registry_queue_init;
use wayland_client::protocol::wl_buffer;
use wayland_client::protocol::wl_buffer::WlBuffer;
use wayland_client::protocol::wl_callback;
use wayland_client::protocol::wl_callback::WlCallback;
use wayland_client::protocol::wl_compositor::WlCompositor;
use wayland_client::protocol::wl_keyboard;
use wayland_client::protocol::wl_keyboard::WlKeyboard;
use wayland_client::protocol::wl_output;
use wayland_client::protocol::wl_output::WlOutput;
use wayland_client::protocol::wl_pointer;
use wayland_client::protocol::wl_pointer::WlPointer;
use wayland_client::protocol::wl_registry;
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::protocol::wl_shm;
use wayland_client::protocol::wl_shm::WlShm;
use wayland_client::protocol::wl_shm_pool::WlShmPool;
use wayland_client::protocol::wl_subcompositor::WlSubcompositor;
use wayland_client::protocol::wl_subsurface::WlSubsurface;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_protocols::xdg::activation::v1::client::xdg_activation_v1::XdgActivationV1;
use wayland_protocols::xdg::shell::client::xdg_popup;
use wayland_protocols::xdg::shell::client::xdg_popup::XdgPopup;
use wayland_protocols::xdg::shell::client::xdg_positioner::Anchor;
use wayland_protocols::xdg::shell::client::xdg_positioner::ConstraintAdjustment;
use wayland_protocols::xdg::shell::client::xdg_positioner::Gravity;
use wayland_protocols::xdg::shell::client::xdg_positioner::XdgPositioner;
use wayland_protocols::xdg::shell::client::xdg_surface;
use wayland_protocols::xdg::shell::client::xdg_surface::XdgSurface;
use wayland_protocols::xdg::shell::client::xdg_toplevel;
use wayland_protocols::xdg::shell::client::xdg_toplevel::XdgToplevel;
use wayland_protocols::xdg::shell::client::xdg_wm_base;
use wayland_protocols::xdg::shell::client::xdg_wm_base::XdgWmBase;

/// A client's end held by the test. Dropping it is the client crashing.
#[derive(Debug)]
pub struct TestClient {
	orders: mpsc::Sender<Order>,
	heard: mpsc::Receiver<Heard>,
}

/// What a test tells the client to do.
#[derive(Debug)]
pub enum Order {
	/// Write a color, rgba, over the window and commit it, in the one buffer
	/// it has once that is given back.
	Fill([u8; 4]),
	/// [`Order::Fill`], drawing from here on with `scale` pixels to each
	/// unit, across and down. Past one, whatever is written is in columns of
	/// its color and of white, so a pixel lost or blurred shows.
	Redraw { scale: u32, color: [u8; 4] },
	/// Write a color over the window's buffer once it is given back, and
	/// commit nothing.
	Scribble([u8; 4]),
	/// Commit the window's buffer as it is, once it is given back, saying
	/// that a rectangle of it alone changed.
	Touch(URect),
	/// Open a menu beneath a rectangle of the window, or of the last menu
	/// open, filled with a color, to be kept in the window as it changes size.
	OpenMenu {
		under: URect,
		size: UVec2,
		color: [u8; 4],
	},
	/// Move the last menu beneath another rectangle.
	MoveMenu { under: URect, size: UVec2 },
	/// Keep each menu open whatever it is told from here on.
	KeepMenu,
	/// Hide the window by taking its buffer away.
	Hide,
	/// Ask to show the window hidden.
	Show,
	/// Close the window and open another on the same surface, in one breath.
	Reopen,
	/// Open another window, filled with a color.
	OpenAnother([u8; 4]),
	/// Close it.
	CloseAnother,
	/// Say that the window it opened beside its first, or its first where there
	/// is no other, is for the launch given this token.
	Activate(SmolStr),
	/// Show a part of its own at a place of the window, filled with a color,
	/// committed ahead of the window. It asks to be told of a frame before it
	/// is the window's.
	AddPart {
		position: IVec2,
		size: UVec2,
		color: [u8; 4],
	},
	/// Destroy the last part, committing nothing.
	DropPart,
	/// Say what no client should.
	Misuse(Misuse),
	/// Ask to be told when a frame is shown.
	AskFrame,
	/// Close the window, and exit.
	Exit,
	/// Be gone in the middle of filling the window with a color, once that is
	/// sent and before anything is heard of it.
	#[cfg_attr(not(feature = "desktop"), allow(dead_code))]
	Vanish([u8; 4]),
}

/// What a client may say to harm whoever serves it.
#[derive(Debug, Clone, Copy)]
pub enum Misuse {
	/// Open a popup from itself.
	OwnParent,
	/// Make a pool of shared memory no size.
	EmptyPool,
	/// Damage a rectangle less than empty.
	NegativeDamage,
	/// Make pools of shared memory without end.
	ManyPools,
}

/// What the client hears.
#[derive(Debug, Clone, PartialEq)]
pub enum Heard {
	/// The window was told its size and whether it is active, and drew it.
	Configured {
		size: UVec2,
		is_active: bool,
	},
	/// Its screen has this scale.
	Scaled(u32),
	/// The menu was told where it is, and drew it.
	MenuPlaced {
		position: IVec2,
		size: UVec2,
	},
	/// The menu was told it is over.
	MenuDone,
	/// The window was asked to close.
	AskedToClose,
	/// The keyboard came to it, to its menu where `menu`, or left.
	KeyboardEntered {
		menu: bool,
	},
	KeyboardLeft,
	/// A key was pressed or released, by its kernel code.
	Key {
		code: u32,
		is_pressed: bool,
	},
	/// The pointer moved, over the menu where `menu`.
	Pointed {
		menu: bool,
		position: IVec2,
	},
	PointerLeft,
	/// A button was pressed.
	Pressed(u32),
	/// A frame was shown.
	FrameShown,
	/// An order was carried out.
	Done,
}

impl TestClient {
	/// A client called `title` on the socket at `path`, its window filled
	/// with `color` at each size it is told.
	///
	/// The receiver closes as the client exits.
	pub fn connect(
		path: PathBuf,
		title: &str,
		color: [u8; 4],
	) -> (Self, async_channel::Receiver<()>) {
		let (exiting, exited) = async_channel::bounded(1);
		let (orders, ordered) = mpsc::channel();
		let (hears, heard) = mpsc::channel();
		let title = title.to_string();
		std::thread::spawn(move || {
			let stream = std::os::unix::net::UnixStream::connect(path).unwrap();
			let connection = Connection::from_socket(stream).unwrap();
			ClientState::run(&connection, &title, color, ordered, hears);
			drop(exiting);
		});
		(Self { orders, heard }, exited)
	}

	/// Tells the client to do `order`, answered [`Heard::Done`].
	pub fn order(&self, order: Order) { self.orders.send(order).unwrap(); }

	/// Adds what the client heard since to `all`, as far as something
	/// `is_last`, answering whether there was.
	pub fn hear_until(
		&self,
		all: &mut Vec<Heard>,
		is_last: impl Fn(&Heard) -> bool,
	) -> bool {
		while let Ok(heard) = self.heard.try_recv() {
			let is_done = is_last(&heard);
			all.push(heard);
			if is_done {
				return true;
			}
		}
		false
	}
}

struct ClientState {
	globals: Globals,
	/// All its server offers.
	offered: GlobalList,
	hears: mpsc::Sender<Heard>,
	queue: QueueHandle<Self>,
	color: [u8; 4],
	window: Drawn,
	toplevel: XdgToplevel,
	/// The window opened beside it.
	another: Option<(Drawn, XdgToplevel, [u8; 4])>,
	/// The menus open, each from the one before it.
	menus: Vec<(Drawn, XdgPopup, [u8; 4])>,
	/// Whether a menu stays open once it is told it is over.
	keeps_menu: bool,
	parts: Vec<(Drawn, WlSubsurface)>,
	/// The size last told of, before it is acknowledged.
	told: (UVec2, bool),
	told_menu: (IVec2, UVec2),
	/// Whether the pointer is on a menu.
	pointer_on_menu: bool,
}

struct Globals {
	compositor: WlCompositor,
	subcompositor: WlSubcompositor,
	shm: WlShm,
	shell: XdgWmBase,
	seat: WlSeat,
	/// Bound by the first that says what a window is for, so one that never
	/// does is a program with no way to.
	activation: Option<XdgActivationV1>,
}

/// A surface with the one buffer it draws in.
struct Drawn {
	surface: WlSurface,
	/// What makes it a window or a menu, `None` for a part of one.
	shell_surface: Option<XdgSurface>,
	size: UVec2,
	/// How many pixels of its buffer are across and down each unit of that.
	scale: u32,
	buffer: Option<(File, WlBuffer)>,
	/// Whether the server may be reading the buffer.
	is_lent: bool,
}

impl Drawn {
	fn new(globals: &Globals, queue: &QueueHandle<ClientState>) -> Self {
		let mut drawn = Self::part(globals, queue);
		drawn.shell(globals, queue);
		drawn
	}

	/// Makes it what a window or a menu is made of.
	fn shell(
		&mut self,
		globals: &Globals,
		queue: &QueueHandle<ClientState>,
	) -> &XdgSurface {
		self.shell_surface.insert(globals.shell.get_xdg_surface(
			&self.surface,
			queue,
			(),
		))
	}

	fn part(globals: &Globals, queue: &QueueHandle<ClientState>) -> Self {
		Self {
			surface: globals.compositor.create_surface(queue, ()),
			shell_surface: None,
			size: UVec2::ZERO,
			scale: 1,
			buffer: None,
			is_lent: false,
		}
	}

	/// Writes `color` over the buffer, a new one where the size changed.
	fn write(
		&mut self,
		globals: &Globals,
		queue: &QueueHandle<ClientState>,
		size: UVec2,
		[red, green, blue, alpha]: [u8; 4],
	) {
		let pixels = size * self.scale;
		let bytes = (0..pixels.x * pixels.y)
			.flat_map(|index| match index % self.scale {
				0 => [blue, green, red, alpha],
				_ => [255; 4],
			})
			.collect::<Vec<_>>();
		if self.size != size || self.buffer.is_none() {
			self.size = size;
			let (file, pool) = globals.pool(queue, bytes.len());
			let buffer = pool.create_buffer(
				0,
				pixels.x as i32,
				pixels.y as i32,
				pixels.x as i32 * 4,
				wl_shm::Format::Argb8888,
				queue,
				(),
			);
			pool.destroy();
			if let Some((_, old)) = self.buffer.take() {
				old.destroy();
			}
			self.buffer = Some((file, buffer));
			self.is_lent = false;
		}
		let (file, _) = self.buffer.as_ref().unwrap();
		file.write_all_at(&bytes, 0).unwrap();
	}

	fn commit(&mut self) {
		let size = self.size * self.scale;
		self.commit_changed(URect::from_corners(UVec2::ZERO, size));
	}

	/// Commits the buffer, saying that `changed` of its pixels alone did.
	fn commit_changed(&mut self, changed: URect) {
		let (_, buffer) = self.buffer.as_ref().unwrap();
		self.surface.set_buffer_scale(self.scale as i32);
		self.surface.attach(Some(buffer), 0, 0);
		let [min, size] =
			[changed.min, changed.size()].map(|corner| corner.as_ivec2());
		self.surface.damage_buffer(min.x, min.y, size.x, size.y);
		self.surface.commit();
		self.is_lent = true;
	}

	/// Shows nothing, its buffer forgotten.
	fn hide(&mut self) {
		self.surface.attach(None, 0, 0);
		self.surface.commit();
		if let Some((_, buffer)) = self.buffer.take() {
			buffer.destroy();
		}
	}
}

impl Globals {
	/// A pool of `len` bytes, and the file it shares.
	fn pool(
		&self,
		queue: &QueueHandle<ClientState>,
		len: usize,
	) -> (File, WlShmPool) {
		let path =
			std::env::temp_dir().join(format!("beet_shm_{}", Tid::now()));
		let file = File::options()
			.read(true)
			.write(true)
			.create_new(true)
			.open(&path)
			.unwrap();
		std::fs::remove_file(path).unwrap();
		file.set_len(len as u64).unwrap();
		let pool = self.shm.create_pool(file.as_fd(), len as i32, queue, ());
		(file, pool)
	}

	/// What puts a menu of `size` beneath a rectangle of its window.
	fn positioner(
		&self,
		queue: &QueueHandle<ClientState>,
		under: URect,
		size: UVec2,
	) -> XdgPositioner {
		let positioner = self.shell.create_positioner(queue, ());
		positioner.set_size(size.x as i32, size.y as i32);
		let [min, size] = [under.min, under.size()].map(|size| size.as_ivec2());
		positioner.set_anchor_rect(min.x, min.y, size.x, size.y);
		positioner.set_anchor(Anchor::BottomLeft);
		positioner.set_gravity(Gravity::BottomRight);
		positioner.set_constraint_adjustment(
			ConstraintAdjustment::SlideX | ConstraintAdjustment::SlideY,
		);
		positioner.set_reactive();
		positioner
	}

	/// Makes `window` one called `title`.
	fn toplevel(
		&self,
		queue: &QueueHandle<ClientState>,
		window: &mut Drawn,
		title: &str,
	) -> XdgToplevel {
		let toplevel = window.shell(self, queue).get_toplevel(queue, ());
		toplevel.set_title(title.into());
		toplevel.set_app_id("test.client".into());
		window.surface.commit();
		toplevel
	}
}

impl ClientState {
	/// The size of a window told to choose its own.
	const SIZE: UVec2 = UVec2::new(30, 20);

	fn run(
		connection: &Connection,
		title: &str,
		color: [u8; 4],
		ordered: mpsc::Receiver<Order>,
		hears: mpsc::Sender<Heard>,
	) {
		let (globals, mut events): (GlobalList, EventQueue<Self>) =
			registry_queue_init(connection).unwrap();
		let queue = events.handle();
		globals.bind::<WlOutput, _, _>(&queue, 2..=4, ()).unwrap();
		let offered = globals;
		let globals = Globals {
			compositor: offered.bind(&queue, 4..=6, ()).unwrap(),
			subcompositor: offered.bind(&queue, 1..=1, ()).unwrap(),
			shm: offered.bind(&queue, 1..=1, ()).unwrap(),
			shell: offered.bind(&queue, 1..=6, ()).unwrap(),
			seat: offered.bind(&queue, 1..=5, ()).unwrap(),
			activation: None,
		};
		globals.seat.get_keyboard(&queue, ());
		globals.seat.get_pointer(&queue, ());
		let mut window = Drawn::part(&globals, &queue);
		let toplevel = globals.toplevel(&queue, &mut window, title);
		let mut client = Self {
			globals,
			offered,
			hears,
			queue,
			color,
			window,
			toplevel,
			another: None,
			menus: default(),
			keeps_menu: false,
			parts: default(),
			told: default(),
			told_menu: default(),
			pointer_on_menu: false,
		};
		// a roundtrip answers every event ahead of it, and one hanging is the
		// server's fault, which the test sees as hearing nothing
		loop {
			let is_ordered = match ordered
				.recv_timeout(Duration::from_millis(2))
			{
				Ok(Order::Exit) | Err(mpsc::RecvTimeoutError::Disconnected) => {
					return;
				}
				Ok(Order::Vanish(color)) => {
					client.obey(Order::Fill(color), &mut events);
					connection.flush().unwrap();
					return;
				}
				Ok(order) => {
					client.obey(order, &mut events);
					true
				}
				Err(mpsc::RecvTimeoutError::Timeout) => false,
			};
			if events.roundtrip(&mut client).is_err() {
				return;
			}
			// once the server has it
			if is_ordered {
				client.hear(Heard::Done);
			}
		}
	}

	fn obey(&mut self, order: Order, events: &mut EventQueue<Self>) {
		match order {
			Order::Fill(color) => {
				self.color = color;
				self.await_buffer(events);
				let size = self.window.size;
				self.window.write(&self.globals, &self.queue, size, color);
				self.window.commit();
			}
			Order::Redraw { scale, color } => {
				self.color = color;
				self.await_buffer(events);
				self.window.scale = scale;
				let size = core::mem::take(&mut self.window.size);
				self.window.write(&self.globals, &self.queue, size, color);
				self.window.commit();
			}
			Order::Scribble(color) => {
				self.await_buffer(events);
				let size = self.window.size;
				self.window.write(&self.globals, &self.queue, size, color);
			}
			Order::Touch(changed) => {
				self.await_buffer(events);
				self.window.commit_changed(changed);
			}
			Order::OpenMenu { under, size, color } => {
				let positioner =
					self.globals.positioner(&self.queue, under, size);
				let menu = Drawn::new(&self.globals, &self.queue);
				let parent = self
					.menus
					.last()
					.map_or(&self.window, |(parent, ..)| parent);
				let popup = menu.shell_surface.as_ref().unwrap().get_popup(
					parent.shell_surface.as_ref(),
					&positioner,
					&self.queue,
					(),
				);
				popup.grab(&self.globals.seat, 0);
				menu.surface.commit();
				self.menus.push((menu, popup, color));
			}
			Order::MoveMenu { under, size } => {
				let positioner =
					self.globals.positioner(&self.queue, under, size);
				let (_, popup, _) = self.menus.last().unwrap();
				popup.reposition(&positioner, 1);
			}
			Order::KeepMenu => self.keeps_menu = true,
			Order::Hide => self.window.hide(),
			Order::Show => self.window.surface.commit(),
			Order::Reopen => {
				self.toplevel.destroy();
				if let Some(shell_surface) = self.window.shell_surface.take() {
					shell_surface.destroy();
				}
				self.window.hide();
				self.toplevel = self.globals.toplevel(
					&self.queue,
					&mut self.window,
					"reopened",
				);
			}
			Order::OpenAnother(color) => {
				let mut window = Drawn::part(&self.globals, &self.queue);
				let toplevel =
					self.globals.toplevel(&self.queue, &mut window, "another");
				self.another = Some((window, toplevel, color));
			}
			Order::Activate(token) => {
				let surface = self
					.another
					.as_ref()
					.map_or(&self.window.surface, |(window, ..)| {
						&window.surface
					});
				self.globals
					.activation
					.get_or_insert_with(|| {
						self.offered.bind(&self.queue, 1..=1, ()).unwrap()
					})
					.activate(token.into(), surface);
			}
			Order::CloseAnother => {
				let (window, toplevel, _) = self.another.take().unwrap();
				toplevel.destroy();
				window.shell_surface.unwrap().destroy();
				window.surface.destroy();
			}
			Order::AddPart {
				position,
				size,
				color,
			} => {
				let mut part = Drawn::part(&self.globals, &self.queue);
				part.surface.frame(&self.queue, ());
				part.surface.commit();
				let subsurface = self.globals.subcompositor.get_subsurface(
					&part.surface,
					&self.window.surface,
					&self.queue,
					(),
				);
				subsurface.set_position(position.x, position.y);
				subsurface.set_desync();
				part.write(&self.globals, &self.queue, size, color);
				part.commit();
				self.window.surface.commit();
				self.parts.push((part, subsurface));
			}
			Order::DropPart => {
				let (part, subsurface) = self.parts.pop().unwrap();
				subsurface.destroy();
				part.surface.destroy();
			}
			Order::Misuse(misuse) => self.misuse(misuse),
			Order::AskFrame => {
				self.window.surface.frame(&self.queue, ());
				self.window.surface.commit();
			}
			Order::Exit | Order::Vanish(_) => {}
		}
	}

	fn misuse(&mut self, misuse: Misuse) {
		match misuse {
			Misuse::OwnParent => {
				let size = UVec2::splat(10);
				let positioner = self.globals.positioner(
					&self.queue,
					URect::from_corners(UVec2::ZERO, size),
					size,
				);
				let popup = Drawn::new(&self.globals, &self.queue);
				let shell_surface = popup.shell_surface.as_ref().unwrap();
				shell_surface.get_popup(
					Some(shell_surface),
					&positioner,
					&self.queue,
					(),
				);
				popup.surface.commit();
			}
			Misuse::EmptyPool => {
				let (_file, pool) = self.globals.pool(&self.queue, 4);
				pool.resize(0);
			}
			Misuse::NegativeDamage => {
				self.window.surface.damage_buffer(0, 0, -1, -1);
				self.window.surface.commit();
			}
			Misuse::ManyPools => {
				for _ in 0..1000 {
					self.globals.pool(&self.queue, 4);
				}
			}
		}
	}

	/// Waits for the server to give the window's buffer back.
	fn await_buffer(&mut self, events: &mut EventQueue<Self>) {
		while self.window.is_lent {
			events.blocking_dispatch(self).unwrap();
		}
	}

	fn hear(&self, heard: Heard) { self.hears.send(heard).ok(); }

	fn is_menu(&self, surface: &WlSurface) -> bool {
		self.menus.iter().any(|(menu, ..)| &menu.surface == surface)
	}
}

impl Dispatch<XdgSurface, ()> for ClientState {
	fn event(
		client: &mut Self,
		shell_surface: &XdgSurface,
		event: xdg_surface::Event,
		_: &(),
		_: &Connection,
		queue: &QueueHandle<Self>,
	) {
		let xdg_surface::Event::Configure { serial } = event else {
			return;
		};
		shell_surface.ack_configure(serial);
		let is_own =
			|drawn: &Drawn| drawn.shell_surface.as_ref() == Some(shell_surface);
		let (told, is_active) = client.told;
		let size = if told == UVec2::ZERO {
			Self::SIZE
		} else {
			told
		};
		if is_own(&client.window) {
			if client.window.size != size || client.window.buffer.is_none() {
				client
					.window
					.write(&client.globals, queue, size, client.color);
				client.window.commit();
			} else {
				client.window.surface.commit();
			}
			client.hear(Heard::Configured { size, is_active });
		} else if let Some((another, _, color)) = &mut client.another
			&& is_own(another)
		{
			another.write(&client.globals, queue, size, *color);
			another.commit();
		} else if let Some((menu, _, color)) =
			client.menus.iter_mut().find(|(menu, ..)| is_own(menu))
		{
			let (position, size) = client.told_menu;
			menu.write(&client.globals, queue, size, *color);
			menu.commit();
			client.hear(Heard::MenuPlaced { position, size });
		}
	}
}

impl Dispatch<XdgToplevel, ()> for ClientState {
	fn event(
		client: &mut Self,
		_: &XdgToplevel,
		event: xdg_toplevel::Event,
		_: &(),
		_: &Connection,
		_: &QueueHandle<Self>,
	) {
		match event {
			xdg_toplevel::Event::Configure {
				width,
				height,
				states,
			} => {
				let is_active = states
					.chunks_exact(4)
					.filter_map(|state| state.try_into().ok())
					.map(u32::from_ne_bytes)
					.any(|state| {
						state == xdg_toplevel::State::Activated as u32
					});
				client.told =
					(UVec2::new(width as u32, height as u32), is_active);
			}
			xdg_toplevel::Event::Close => client.hear(Heard::AskedToClose),
			_ => {}
		}
	}
}

impl Dispatch<XdgPopup, ()> for ClientState {
	fn event(
		client: &mut Self,
		told: &XdgPopup,
		event: xdg_popup::Event,
		_: &(),
		_: &Connection,
		_: &QueueHandle<Self>,
	) {
		match event {
			xdg_popup::Event::Configure {
				x,
				y,
				width,
				height,
			} => {
				client.told_menu =
					(IVec2::new(x, y), UVec2::new(width as u32, height as u32));
			}
			xdg_popup::Event::PopupDone => {
				if !client.keeps_menu
					&& let Some((menu, popup, _)) =
						client.menus.pop_if(|(_, popup, _)| popup == told)
				{
					popup.destroy();
					menu.shell_surface.unwrap().destroy();
					menu.surface.destroy();
				}
				client.hear(Heard::MenuDone);
			}
			_ => {}
		}
	}
}

impl Dispatch<XdgWmBase, ()> for ClientState {
	fn event(
		_: &mut Self,
		shell: &XdgWmBase,
		event: xdg_wm_base::Event,
		_: &(),
		_: &Connection,
		_: &QueueHandle<Self>,
	) {
		if let xdg_wm_base::Event::Ping { serial } = event {
			shell.pong(serial);
		}
	}
}

impl Dispatch<WlBuffer, ()> for ClientState {
	fn event(
		client: &mut Self,
		buffer: &WlBuffer,
		event: wl_buffer::Event,
		_: &(),
		_: &Connection,
		_: &QueueHandle<Self>,
	) {
		if let wl_buffer::Event::Release = event
			&& let Some((_, own)) = &client.window.buffer
			&& own == buffer
		{
			client.window.is_lent = false;
		}
	}
}

impl Dispatch<WlOutput, ()> for ClientState {
	fn event(
		client: &mut Self,
		_: &WlOutput,
		event: wl_output::Event,
		_: &(),
		_: &Connection,
		_: &QueueHandle<Self>,
	) {
		if let wl_output::Event::Scale { factor } = event {
			client.hear(Heard::Scaled(factor as u32));
		}
	}
}

impl Dispatch<WlCallback, ()> for ClientState {
	fn event(
		client: &mut Self,
		_: &WlCallback,
		_: wl_callback::Event,
		_: &(),
		_: &Connection,
		_: &QueueHandle<Self>,
	) {
		client.hear(Heard::FrameShown);
	}
}

impl Dispatch<WlKeyboard, ()> for ClientState {
	fn event(
		client: &mut Self,
		_: &WlKeyboard,
		event: wl_keyboard::Event,
		_: &(),
		_: &Connection,
		_: &QueueHandle<Self>,
	) {
		match event {
			wl_keyboard::Event::Enter { surface, .. } => {
				client.hear(Heard::KeyboardEntered {
					menu: client.is_menu(&surface),
				});
			}
			wl_keyboard::Event::Leave { .. } => {
				client.hear(Heard::KeyboardLeft)
			}
			wl_keyboard::Event::Key { key, state, .. } => {
				client.hear(Heard::Key {
					code: key,
					is_pressed: state
						== WEnum::Value(wl_keyboard::KeyState::Pressed),
				});
			}
			_ => {}
		}
	}
}

impl Dispatch<WlPointer, ()> for ClientState {
	fn event(
		client: &mut Self,
		_: &WlPointer,
		event: wl_pointer::Event,
		_: &(),
		_: &Connection,
		_: &QueueHandle<Self>,
	) {
		let pointed = |client: &Self, x: f64, y: f64| {
			client.hear(Heard::Pointed {
				menu: client.pointer_on_menu,
				position: IVec2::new(x as i32, y as i32),
			});
		};
		match event {
			wl_pointer::Event::Enter {
				surface,
				surface_x,
				surface_y,
				..
			} => {
				client.pointer_on_menu = client.is_menu(&surface);
				pointed(client, surface_x, surface_y);
			}
			wl_pointer::Event::Motion {
				surface_x,
				surface_y,
				..
			} => pointed(client, surface_x, surface_y),
			wl_pointer::Event::Button {
				button,
				state: WEnum::Value(wl_pointer::ButtonState::Pressed),
				..
			} => client.hear(Heard::Pressed(button)),
			wl_pointer::Event::Leave { .. } => client.hear(Heard::PointerLeft),
			_ => {}
		}
	}
}

impl Dispatch<WlRegistry, GlobalListContents> for ClientState {
	fn event(
		_: &mut Self,
		_: &WlRegistry,
		_: wl_registry::Event,
		_: &GlobalListContents,
		_: &Connection,
		_: &QueueHandle<Self>,
	) {
	}
}

delegate_noop!(ClientState: ignore WlCompositor);
delegate_noop!(ClientState: XdgActivationV1);
delegate_noop!(ClientState: ignore WlSubcompositor);
delegate_noop!(ClientState: ignore WlSubsurface);
delegate_noop!(ClientState: ignore WlShm);
delegate_noop!(ClientState: ignore WlShmPool);
delegate_noop!(ClientState: ignore WlSurface);
delegate_noop!(ClientState: ignore WlSeat);
delegate_noop!(ClientState: ignore XdgPositioner);
