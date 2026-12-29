//! [`ProtocolState`], what a client's requests are answered from.
use super::*;
use crate::input_code::InputCode;
use beet::exports::bevy::math::IRect;
use beet::exports::bevy::math::IVec2;
use beet::exports::bevy::math::UVec2;
use beet::prelude::*;
use smithay::input::Seat;
use smithay::input::SeatHandler;
use smithay::input::SeatState;
use smithay::input::pointer::CursorImageStatus;
use smithay::output::Mode;
use smithay::output::Output;
use smithay::output::PhysicalProperties;
use smithay::output::Scale;
use smithay::output::Subpixel;
use smithay::reexports::wayland_protocols::xdg::decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode as DecorationMode;
use smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::State;
use smithay::reexports::wayland_protocols::xdg::shell::server::xdg_popup;
use smithay::reexports::wayland_server::Client;
use smithay::reexports::wayland_server::DataInit;
use smithay::reexports::wayland_server::Dispatch;
use smithay::reexports::wayland_server::DisplayHandle;
use smithay::reexports::wayland_server::Resource;
use smithay::reexports::wayland_server::backend::ClientData;
use smithay::reexports::wayland_server::backend::ClientId;
use smithay::reexports::wayland_server::delegate_dispatch;
use smithay::reexports::wayland_server::delegate_global_dispatch;
use smithay::reexports::wayland_server::protocol::wl_buffer::WlBuffer;
use smithay::reexports::wayland_server::protocol::wl_callback::WlCallback;
use smithay::reexports::wayland_server::protocol::wl_output::WlOutput;
use smithay::reexports::wayland_server::protocol::wl_seat::WlSeat;
use smithay::reexports::wayland_server::protocol::wl_shm;
use smithay::reexports::wayland_server::protocol::wl_shm::WlShm;
use smithay::reexports::wayland_server::protocol::wl_shm_pool;
use smithay::reexports::wayland_server::protocol::wl_shm_pool::WlShmPool;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::Logical;
use smithay::utils::Rectangle;
use smithay::utils::Serial;
use smithay::utils::Transform;
use smithay::wayland::buffer::BufferHandler;
use smithay::wayland::compositor::CompositorClientState;
use smithay::wayland::compositor::CompositorHandler;
use smithay::wayland::compositor::CompositorState;
use smithay::wayland::compositor::SubsurfaceCachedState;
use smithay::wayland::compositor::SurfaceAttributes;
use smithay::wayland::compositor::SurfaceData;
use smithay::wayland::compositor::TraversalAction;
use smithay::wayland::compositor::get_parent;
use smithay::wayland::compositor::is_sync_subsurface;
use smithay::wayland::compositor::with_states;
use smithay::wayland::compositor::with_surface_tree_upward;
use smithay::wayland::output::OutputHandler;
use smithay::wayland::selection::SelectionHandler;
use smithay::wayland::selection::SelectionTarget;
use smithay::wayland::selection::data_device::ClientDndGrabHandler;
use smithay::wayland::selection::data_device::DataDeviceHandler;
use smithay::wayland::selection::data_device::DataDeviceState;
use smithay::wayland::selection::data_device::ServerDndGrabHandler;
use smithay::wayland::selection::data_device::set_data_device_focus;
use smithay::wayland::shell::xdg::PopupSurface;
use smithay::wayland::shell::xdg::PositionerState;
use smithay::wayland::shell::xdg::SurfaceCachedState;
use smithay::wayland::shell::xdg::ToplevelSurface;
use smithay::wayland::shell::xdg::XdgPopupSurfaceData;
use smithay::wayland::shell::xdg::XdgShellHandler;
use smithay::wayland::shell::xdg::XdgShellState;
use smithay::wayland::shell::xdg::XdgToplevelSurfaceData;
use smithay::wayland::shell::xdg::decoration::XdgDecorationHandler;
use smithay::wayland::shell::xdg::decoration::XdgDecorationState;
use smithay::wayland::shm::ShmBufferUserData;
use smithay::wayland::shm::ShmHandler;
use smithay::wayland::shm::ShmPoolUserData;
use smithay::wayland::shm::ShmState;
use std::os::fd::OwnedFd;
use std::sync::Arc;

/// Everything a client is served, answering its requests as its display is
/// dispatched.
pub(super) struct ProtocolState {
	pub handle: DisplayHandle,
	compositor: CompositorState,
	shell: XdgShellState,
	shm: ShmState,
	seats: SeatState<Self>,
	data_device: DataDeviceState,
	// kept so its global is
	_decoration: XdgDecorationState,
	output: Output,
	/// The launches it says its windows are for.
	pub activations: Activations,
	pub seat: Seat<Self>,
	/// What the client may have kept here, all its connections together.
	pub allowance: PixelAllowance,
	/// How many pools and buffers of shared memory it has.
	shared: usize,
	/// Held by each paste it is yet to read.
	pastes: Arc<()>,
	/// The client's top level windows, the oldest first.
	pub windows: Vec<WindowState>,
	/// Its popups, the lowest first.
	pub popups: Vec<PopupState>,
}

/// A top level window as its client has it.
pub(super) struct WindowState {
	pub surface: ToplevelSurface,
	/// The window's entity, once it has one.
	pub entity: Option<Entity>,
	/// What it was last painted from.
	pub layers: Vec<WaylandSurfaceLayer>,
	/// How many pixels of its frame are across and down each unit its client
	/// counts in.
	pub scale: u32,
	/// The size in those units and the scale it was last painted at, and the
	/// room that takes.
	pub painted: (UVec2, u32, Option<TakenPixels>),
	/// Told once a frame is shown.
	pub callbacks: Vec<WlCallback>,
	/// When it was last told.
	pub last_frame: Option<Instant>,
}

/// A popup as its client has it.
pub(super) struct PopupState {
	pub surface: PopupSurface,
	/// The popup's entity, while it is shown.
	pub entity: Option<Entity>,
	/// The window it is in.
	window: ToplevelSurface,
	/// The popup it was opened from, `None` for one opened from the window.
	/// Each was there before it, so none is its own ancestor.
	parent: Option<PopupSurface>,
	/// Whether it takes the keyboard while it is open, as a menu does.
	pub grabs: bool,
	/// Whether its client was told it is over, so it is shown no more
	/// however long that client keeps it.
	pub is_dismissed: bool,
}

/// What is kept of a connection as long as it lasts.
pub(super) struct ConnectionState {
	compositor: CompositorClientState,
	/// Counts the client's connections by how many hold it.
	_connection: Arc<()>,
}

impl ConnectionState {
	/// One more connection of the client, counted by `connections`.
	pub fn new(connections: &Arc<()>) -> Self {
		Self {
			compositor: default(),
			_connection: connections.clone(),
		}
	}
}

impl ClientData for ConnectionState {}

impl ProtocolState {
	/// What windows are told of the screen they are on, which has no other
	/// size than the ones they are configured to.
	const OUTPUT_SIZE: (i32, i32) = (1920, 1080);
	/// The most pools and buffers of shared memory a client has at once, each
	/// keeping a file handle of this process.
	const MAX_SHARED: usize = 128;
	/// The most pastes it is yet to read, each keeping one too.
	const MAX_PASTES: usize = 8;
	/// The furthest a client places one surface from another, past any window
	/// and far from what a number holds.
	const FURTHEST: i32 = 1 << 20;

	/// The globals of a client whose keyboard is `layout`.
	pub fn new(handle: &DisplayHandle, layout: &str) -> Result<Self> {
		let mut seats = SeatState::new();
		let mut seat = seats.new_wl_seat(handle, "beet");
		seat.add_keyboard(
			KeyFinder::config(layout),
			InputCode::REPEAT_DELAY.as_millis() as i32,
			// a second
			(1000 / InputCode::REPEAT_INTERVAL.as_millis()) as i32,
		)
		.map_err(|err| bevyhow!("no keyboard of layout `{layout}`: {err}"))?;
		seat.add_pointer();
		let output = Output::new("view".into(), PhysicalProperties {
			size: (0, 0).into(),
			subpixel: Subpixel::Unknown,
			make: "Beet".into(),
			model: "view".into(),
		});
		let mode = Mode {
			size: Self::OUTPUT_SIZE.into(),
			refresh: 60_000,
		};
		output.change_current_state(
			Some(mode),
			Some(Transform::Normal),
			Some(Scale::Integer(1)),
			Some((0, 0).into()),
		);
		output.set_preferred(mode);
		output.create_global::<Self>(handle);
		Self {
			handle: handle.clone(),
			compositor: CompositorState::new::<Self>(handle),
			shell: XdgShellState::new_with_capabilities::<Self>(handle, []),
			shm: ShmState::new::<Self>(handle, []),
			data_device: DataDeviceState::new::<Self>(handle),
			_decoration: XdgDecorationState::new::<Self>(handle),
			activations: Activations::new(handle),
			seats,
			output,
			seat,
			allowance: default(),
			shared: 0,
			pastes: default(),
			windows: default(),
			popups: default(),
		}
		.xok()
	}

	/// Finds the keys of the keymap its client is given.
	pub fn key_finder(&mut self) -> KeyFinder {
		let keyboard = self.seat.get_keyboard().expect("the seat has one");
		keyboard.with_xkb_state(self, |state| {
			let xkb = state
				.xkb()
				.lock()
				.unwrap_or_else(|poisoned| poisoned.into_inner());
			// SAFETY: what is found keeps no reference to the keymap
			KeyFinder::new(unsafe { xkb.keymap() })
		})
	}

	/// The open window whose own surface is `surface`. One closed is no
	/// longer it, its surface the client's to make another of.
	pub fn window(&mut self, surface: &WlSurface) -> Option<&mut WindowState> {
		self.windows.iter_mut().find(|window| {
			window.is_alive() && window.surface.wl_surface() == surface
		})
	}

	/// The open popup whose own surface is `surface`.
	fn popup(&mut self, surface: &WlSurface) -> Option<&mut PopupState> {
		self.popups.iter_mut().find(|popup| {
			popup.is_alive() && popup.surface.wl_surface() == surface
		})
	}

	/// The open window that `surface`, a window's own or a popup's, is in.
	pub fn window_around(&self, surface: &WlSurface) -> Option<&WindowState> {
		let surface = self
			.popups
			.iter()
			.find(|popup| {
				popup.is_alive() && popup.surface.wl_surface() == surface
			})
			.map(|popup| popup.window.wl_surface())
			.unwrap_or(surface);
		self.windows.iter().find(|window| {
			window.is_alive() && window.surface.wl_surface() == surface
		})
	}

	/// Where `popup` is from its window's top left, `None` while it is not
	/// shown: before it draws, once it is dismissed, and where what it was
	/// opened from is not shown either.
	fn place(&self, popup: &PopupState) -> Option<IVec2> {
		let mut place = IVec2::ZERO;
		let mut next = Some(popup);
		while let Some(popup) = next {
			if popup.is_dismissed || !popup.is_alive() || !popup.is_mapped() {
				return None;
			}
			place = place.saturating_add(popup.position());
			next = match &popup.parent {
				Some(parent) => self
					.popups
					.iter()
					.find(|other| {
						other.surface.xdg_popup() == parent.xdg_popup()
					})?
					.xsome(),
				None => None,
			};
		}
		place.xsome()
	}

	/// The popups `window` shows, the lowest first, and where each is from
	/// the window's top left.
	pub fn popups_of(
		&self,
		window: &ToplevelSurface,
	) -> impl Iterator<Item = (&PopupState, IVec2)> {
		self.popups
			.iter()
			.filter(|popup| popup.is_in(Some(window)))
			.filter_map(|popup| (popup, self.place(popup)?).xsome())
	}

	/// The scale the screen its client is on has, for it to draw at.
	pub fn scale(&self) -> u32 {
		self.output.current_scale().integer_scale() as u32
	}

	/// Tells the client its screen has the largest scale any of its windows
	/// has, so none is drawn too coarse for the surface showing it. With none
	/// open it is the last there was.
	pub fn rescale(&mut self) {
		let scale = self.windows.iter().map(|window| window.scale).max();
		if let Some(scale) = scale.filter(|scale| *scale != self.scale()) {
			self.output.change_current_state(
				None,
				None,
				Some(Scale::Integer(scale as i32)),
				None,
			);
		}
	}

	/// Each surface `window` shows, the lowest first, and the window's size.
	pub fn layers(
		&self,
		window: &ToplevelSurface,
	) -> (UVec2, Vec<WaylandSurfaceLayer>) {
		if !window.alive() {
			return default();
		}
		let geometry = Self::geometry(window.wl_surface());
		let mut layers = Self::tree(
			window.wl_surface(),
			IVec2::ZERO.saturating_sub(geometry.min),
		);
		for (popup, place) in self.popups_of(window) {
			let surface = popup.surface.wl_surface();
			let origin = place.saturating_sub(Self::geometry(surface).min);
			layers.extend(Self::tree(surface, origin));
		}
		(geometry.size().as_uvec2(), layers)
	}

	/// The part of a tree of surfaces its client calls the window, leaving
	/// out a shadow it draws around it, from the tree's own top left. All of
	/// it where the client names a part it does not draw.
	pub fn geometry(surface: &WlSurface) -> IRect {
		let bounds = Self::tree(surface, IVec2::ZERO)
			.iter()
			.map(WaylandSurfaceLayer::rect)
			.reduce(|bounds, rect| bounds.union(rect))
			.unwrap_or_default();
		with_states(surface, |states| {
			states
				.cached_state
				.get::<SurfaceCachedState>()
				.current()
				.geometry
		})
		.map(|declared| {
			let min = IVec2::new(declared.loc.x, declared.loc.y);
			let size = IVec2::new(declared.size.w, declared.size.h);
			IRect {
				min,
				max: min.saturating_add(size),
			}
			.intersect(bounds)
		})
		.filter(|declared| !declared.is_empty())
		.unwrap_or(bounds)
	}

	/// Each surface of a tree that shows something, the lowest first,
	/// `surface`'s own top left at `origin`.
	fn tree(surface: &WlSurface, origin: IVec2) -> Vec<WaylandSurfaceLayer> {
		let place = |states: &SurfaceData, parent: &IVec2| {
			let location = states
				.cached_state
				.get::<SubsurfaceCachedState>()
				.current()
				.location;
			let far = IVec2::splat(Self::FURTHEST);
			IVec2::new(location.x, location.y)
				.clamp(-far, far)
				.xmap(|step| parent.saturating_add(step))
		};
		let is_shown = |states: &SurfaceData| {
			WaylandSurfacePixels::of(states).size() != UVec2::ZERO
		};
		let mut layers = Vec::new();
		with_surface_tree_upward(
			surface,
			origin,
			|_, states, parent| match is_shown(states) {
				true => TraversalAction::DoChildren(place(states, parent)),
				false => TraversalAction::SkipChildren,
			},
			|surface, states, parent| {
				if is_shown(states) {
					layers.push(WaylandSurfaceLayer {
						surface: surface.clone(),
						origin: place(states, parent),
						size: WaylandSurfacePixels::of(states).size(),
					});
				}
			},
			|_, _, _| true,
		);
		layers
	}

	/// Answers a commit of the own surface of a window or a popup, which
	/// draws only once it is told its size: at first, and again once it hid
	/// itself.
	fn configure(&self, surface: &WlSurface, was_mapped: bool) {
		let is_attached = with_states(surface, |states| {
			WaylandSurfacePixels::of(states).is_attached()
		});
		let hides = was_mapped && !is_attached;
		if let Some(window) = self.windows.iter().find(|window| {
			window.is_alive() && window.surface.wl_surface() == surface
		}) {
			let window = &window.surface;
			if hides {
				window.reset_initial_configure_sent();
			} else if (!is_attached || window.ensure_configured())
				&& !window.is_initial_configure_sent()
			{
				window.send_configure();
			}
		} else if let Some(popup) = self.popups.iter().find(|popup| {
			popup.is_alive() && popup.surface.wl_surface() == surface
		}) {
			let popup = &popup.surface;
			if hides {
				popup.reset_initial_configure_sent();
			} else if (!is_attached || popup.ensure_configured())
				&& !popup.is_initial_configure_sent()
				&& let Err(err) = popup.send_configure()
			{
				debug!("a Wayland popup was not configured: {err}");
			}
		}
	}

	/// Where the popup `positioner` describes goes, moved as it allows to lie
	/// in `window`, from the top left of what it is opened from, itself at
	/// `parent` there.
	fn popup_geometry(
		window: &ToplevelSurface,
		parent: IVec2,
		positioner: &PositionerState,
	) -> Rectangle<i32, Logical> {
		let size = Self::geometry(window.wl_surface()).size();
		Self::within_reach(*positioner).get_unconstrained_geometry(
			Rectangle::new(
				(parent.x.saturating_neg(), parent.y.saturating_neg()).into(),
				(size.x, size.y).into(),
			),
		)
	}

	/// `positioner` with every number one that can be added up.
	fn within_reach(mut positioner: PositionerState) -> PositionerState {
		let near = |value: i32| value.clamp(-Self::FURTHEST, Self::FURTHEST);
		let size = |value: i32| value.clamp(0, Self::FURTHEST);
		let anchor = positioner.anchor_rect;
		positioner.rect_size = positioner
			.rect_size
			.xmap(|rect| (size(rect.w), size(rect.h)).into());
		positioner.anchor_rect = Rectangle::new(
			(near(anchor.loc.x), near(anchor.loc.y)).into(),
			(size(anchor.size.w), size(anchor.size.h)).into(),
		);
		positioner.offset =
			(near(positioner.offset.x), near(positioner.offset.y)).into();
		positioner
	}

	/// Where what `popup` is opened from is, from its window's top left.
	fn parent_place(&self, parent: Option<&PopupSurface>) -> Option<IVec2> {
		match parent {
			Some(parent) => self
				.popups
				.iter()
				.find(|other| other.surface.xdg_popup() == parent.xdg_popup())
				.and_then(|parent| self.place(parent)),
			None => Some(IVec2::ZERO),
		}
	}

	/// Moves each popup of `window` that asked to be kept in it as its size
	/// changes, the lowest first.
	pub fn replace_popups(&self, window: &ToplevelSurface) {
		for popup in self.popups.iter().filter(|popup| {
			popup.is_in(Some(window))
				&& popup.is_alive()
				&& !popup.is_dismissed
				&& popup.surface.is_initial_configure_sent()
		}) {
			let Some(parent) = self.parent_place(popup.parent.as_ref()) else {
				continue;
			};
			popup.surface.with_pending_state(|state| {
				if state.positioner.reactive {
					state.geometry =
						Self::popup_geometry(window, parent, &state.positioner);
				}
			});
			// one it has yet to acknowledge as reactive is left as it is
			if let Err(err) = popup.surface.send_pending_configure() {
				debug!("a Wayland popup was not moved: {err}");
			}
		}
	}

	/// Counts one more pool or buffer, returning whether the client may have
	/// it.
	fn share(&mut self) -> bool {
		let may_share = self.shared < Self::MAX_SHARED;
		self.shared += usize::from(may_share);
		may_share
	}

	/// Counts one pool or buffer fewer.
	fn unshare(&mut self) { self.shared = self.shared.saturating_sub(1); }
}

impl CompositorHandler for ProtocolState {
	fn compositor_state(&mut self) -> &mut CompositorState {
		&mut self.compositor
	}
	fn client_compositor_state<'a>(
		&self,
		client: &'a Client,
	) -> &'a CompositorClientState {
		&client
			.get_data::<ConnectionState>()
			.expect("every client is inserted with one")
			.compositor
	}

	fn commit(&mut self, surface: &WlSurface) {
		// shown as its parent commits, whose tree it is in
		if is_sync_subsurface(surface) {
			return;
		}
		let was_mapped = with_states(surface, |states| {
			WaylandSurfacePixels::of(states).is_attached()
		});
		let mut root = surface.clone();
		while let Some(parent) = get_parent(&root) {
			root = parent;
		}
		let window = self
			.window_around(&root)
			.map(|window| window.surface.wl_surface().clone());
		let mut callbacks = Vec::new();
		with_surface_tree_upward(
			surface,
			(),
			|_, _, _| TraversalAction::DoChildren(()),
			|_, states, _| {
				WaylandSurfacePixels::commit(states, &self.allowance);
				// what is asked of a surface in no window waits until it is
				if window.is_none() {
					return;
				}
				callbacks.append(
					&mut states
						.cached_state
						.get::<SurfaceAttributes>()
						.current()
						.frame_callbacks,
				);
			},
			|_, _, _| true,
		);
		self.output.enter(surface);
		self.configure(surface, was_mapped);
		if let Some(window) = window.and_then(|window| self.window(&window)) {
			window.callbacks.append(&mut callbacks);
		}
	}
}

impl BufferHandler for ProtocolState {
	// its pixels were copied as it was committed
	fn buffer_destroyed(&mut self, _buffer: &WlBuffer) { self.unshare(); }
}

impl ShmHandler for ProtocolState {
	fn shm_state(&self) -> &ShmState { &self.shm }
}

// Smithay's own answer, but for what would panic or keep too many handles
impl Dispatch<WlShm, ()> for ProtocolState {
	fn request(
		state: &mut Self,
		client: &Client,
		shm: &WlShm,
		request: wl_shm::Request,
		data: &(),
		handle: &DisplayHandle,
		data_init: &mut DataInit<'_, Self>,
	) {
		if let wl_shm::Request::CreatePool { .. } = &request
			&& !state.share()
		{
			shm.post_error(wl_shm::Error::InvalidFd, "too much shared memory");
			return;
		}
		<ShmState as Dispatch<WlShm, (), Self>>::request(
			state, client, shm, request, data, handle, data_init,
		)
	}
}

impl Dispatch<WlShmPool, ShmPoolUserData> for ProtocolState {
	fn request(
		state: &mut Self,
		client: &Client,
		pool: &WlShmPool,
		request: wl_shm_pool::Request,
		data: &ShmPoolUserData,
		handle: &DisplayHandle,
		data_init: &mut DataInit<'_, Self>,
	) {
		let refusal = match &request {
			wl_shm_pool::Request::Resize { size } if *size <= 0 => {
				Some("a pool of no size")
			}
			wl_shm_pool::Request::CreateBuffer { .. } if !state.share() => {
				Some("too much shared memory")
			}
			_ => None,
		};
		if let Some(refusal) = refusal {
			pool.post_error(wl_shm::Error::InvalidFd, refusal);
			return;
		}
		<ShmState as Dispatch<WlShmPool, ShmPoolUserData, Self>>::request(
			state, client, pool, request, data, handle, data_init,
		)
	}

	fn destroyed(
		state: &mut Self,
		_client: ClientId,
		_pool: &WlShmPool,
		_data: &ShmPoolUserData,
	) {
		state.unshare();
	}
}

impl XdgShellHandler for ProtocolState {
	fn xdg_shell_state(&mut self) -> &mut XdgShellState { &mut self.shell }

	fn new_toplevel(&mut self, surface: ToplevelSurface) {
		surface.with_pending_state(|state| {
			// a view sizes its window, so nobody drags its edge
			for edge in [
				State::TiledLeft,
				State::TiledRight,
				State::TiledTop,
				State::TiledBottom,
			] {
				state.states.set(edge);
			}
			state.decoration_mode = Some(DecorationMode::ServerSide);
		});
		self.windows.push(WindowState {
			surface,
			scale: self.scale(),
			entity: None,
			layers: default(),
			painted: default(),
			callbacks: default(),
			last_frame: None,
		});
	}

	fn new_popup(
		&mut self,
		surface: PopupSurface,
		positioner: PositionerState,
	) {
		// one with no parent is refused as it commits
		let Some(opener) = surface.get_parent_surface() else {
			return;
		};
		let parent = self.popup(&opener).map(|popup| popup.surface.clone());
		let place = self.parent_place(parent.as_ref());
		let window = self
			.window_around(&opener)
			.map(|window| window.surface.clone());
		// itself, or something neither open nor shown
		let (Some(window), Some(place)) = (window, place) else {
			surface.send_popup_done();
			return;
		};
		surface.with_pending_state(|state| {
			state.geometry = Self::popup_geometry(&window, place, &positioner)
		});
		self.popups.push(PopupState {
			surface,
			entity: None,
			window,
			parent,
			grabs: false,
			is_dismissed: false,
		});
	}

	fn reposition_request(
		&mut self,
		surface: PopupSurface,
		positioner: PositionerState,
		token: u32,
	) {
		let Some((window, parent)) = self
			.popup(surface.wl_surface())
			.map(|popup| (popup.window.clone(), popup.parent.clone()))
		else {
			return;
		};
		let place = self.parent_place(parent.as_ref()).unwrap_or_default();
		surface.with_pending_state(|state| {
			state.geometry = Self::popup_geometry(&window, place, &positioner);
			state.positioner = positioner;
		});
		surface.send_repositioned(token);
	}

	fn grab(&mut self, surface: PopupSurface, _seat: WlSeat, _serial: Serial) {
		let Some(popup) = self.popup(surface.wl_surface()) else {
			return;
		};
		if popup.is_mapped() {
			surface.xdg_popup().post_error(
				xdg_popup::Error::InvalidGrab,
				"a popup grabs before it is shown",
			);
		} else {
			popup.grabs = true;
		}
	}

	// neither is ever done, a window's view being its size, yet each is
	// answered as the protocol asks
	fn unmaximize_request(&mut self, surface: ToplevelSurface) {
		self.maximize_request(surface);
	}
	fn unfullscreen_request(&mut self, surface: ToplevelSurface) {
		self.maximize_request(surface);
	}
	fn fullscreen_request(
		&mut self,
		surface: ToplevelSurface,
		_output: Option<WlOutput>,
	) {
		self.maximize_request(surface);
	}
	fn maximize_request(&mut self, surface: ToplevelSurface) {
		// one yet to be told its size is once it asks
		if surface.is_initial_configure_sent() {
			surface.send_configure();
		}
	}
}

impl XdgDecorationHandler for ProtocolState {
	// whatever shows the view draws what is around it, if anything
	fn new_decoration(&mut self, toplevel: ToplevelSurface) {
		toplevel.with_pending_state(|state| {
			state.decoration_mode = Some(DecorationMode::ServerSide)
		});
		if toplevel.is_initial_configure_sent() {
			toplevel.send_configure();
		}
	}
	fn request_mode(
		&mut self,
		toplevel: ToplevelSurface,
		_mode: DecorationMode,
	) {
		self.new_decoration(toplevel);
	}
	fn unset_mode(&mut self, toplevel: ToplevelSurface) {
		self.new_decoration(toplevel);
	}
}

impl SeatHandler for ProtocolState {
	type KeyboardFocus = WlSurface;
	type PointerFocus = WlSurface;
	type TouchFocus = WlSurface;

	fn seat_state(&mut self) -> &mut SeatState<Self> { &mut self.seats }

	fn focus_changed(
		&mut self,
		seat: &Seat<Self>,
		focused: Option<&WlSurface>,
	) {
		let client = focused
			.and_then(|surface| self.handle.get_client(surface.id()).ok());
		set_data_device_focus(&self.handle, seat, client);
	}

	fn cursor_image(&mut self, _seat: &Seat<Self>, _image: CursorImageStatus) {}
}

impl SelectionHandler for ProtocolState {
	/// What a user pasted.
	type SelectionUserData = Arc<str>;

	fn send_selection(
		&mut self,
		_target: SelectionTarget,
		_mime_type: String,
		file: OwnedFd,
		_seat: Seat<Self>,
		pasted: &Arc<str>,
	) {
		if Arc::strong_count(&self.pastes) > Self::MAX_PASTES {
			debug!("a Wayland client reads none of what it is given to paste");
			return;
		}
		let pasted = pasted.clone();
		let pending = self.pastes.clone();
		// a client reads it when it likes, or never
		async_ext::spawn(async move {
			use beet::exports::futures_lite::AsyncWriteExt;
			async_io::Async::new(std::fs::File::from(file))?
				.write_all(pasted.as_bytes())
				.await?;
			drop(pending);
			OK
		})
		.detach();
	}
}

impl DataDeviceHandler for ProtocolState {
	fn data_device_state(&self) -> &DataDeviceState { &self.data_device }
}
impl ClientDndGrabHandler for ProtocolState {}
impl ServerDndGrabHandler for ProtocolState {}
impl OutputHandler for ProtocolState {}

impl WindowState {
	/// Whether its client still has it.
	pub fn is_alive(&self) -> bool { self.surface.alive() }

	/// What its client calls the window and the program it is of, each empty
	/// where it says nothing.
	pub fn names(&self) -> [SmolStr; 2] {
		with_states(self.surface.wl_surface(), |states| {
			let attributes = states
				.data_map
				.get::<XdgToplevelSurfaceData>()
				.expect("a top level surface has them")
				.lock()
				.unwrap_or_else(|poisoned| poisoned.into_inner());
			[&attributes.title, &attributes.app_id]
				.map(|name| name.as_deref().unwrap_or_default().into())
		})
	}
}

impl PopupState {
	/// Whether its client still has it.
	pub fn is_alive(&self) -> bool { self.surface.alive() }

	/// Whether its client has drawn it and not hidden it since.
	fn is_mapped(&self) -> bool {
		with_states(self.surface.wl_surface(), |states| {
			WaylandSurfacePixels::of(states).is_attached()
		})
	}

	/// Whether it is in `window`.
	pub fn is_in(&self, window: Option<&ToplevelSurface>) -> bool {
		window.is_some_and(|window| {
			self.window.xdg_toplevel() == window.xdg_toplevel()
		})
	}

	/// Its size as its client was told it and has drawn it since.
	pub fn size(&self) -> UVec2 {
		let size = self.geometry().size;
		IVec2::new(size.w, size.h).max(IVec2::ZERO).as_uvec2()
	}

	/// Where its client was told it is and has drawn it since, from the top
	/// left of what it was opened from.
	fn position(&self) -> IVec2 {
		let position = self.geometry().loc;
		IVec2::new(position.x, position.y)
	}

	fn geometry(&self) -> Rectangle<i32, Logical> {
		with_states(self.surface.wl_surface(), |states| {
			states
				.data_map
				.get::<XdgPopupSurfaceData>()
				.expect("a popup's surface has them")
				.lock()
				.unwrap_or_else(|poisoned| poisoned.into_inner())
				.current
				.geometry
		})
	}
}

delegate_global_dispatch!(ProtocolState: [WlShm: ()] => ShmState);
delegate_dispatch!(ProtocolState: [WlBuffer: ShmBufferUserData] => ShmState);
smithay::delegate_compositor!(ProtocolState);
smithay::delegate_seat!(ProtocolState);
smithay::delegate_output!(ProtocolState);
smithay::delegate_xdg_shell!(ProtocolState);
smithay::delegate_xdg_decoration!(ProtocolState);
smithay::delegate_data_device!(ProtocolState);
