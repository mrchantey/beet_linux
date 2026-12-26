//! [`ProtocolState`], what a client's requests are answered from.
use super::*;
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
use smithay::reexports::wayland_server::Client;
use smithay::reexports::wayland_server::DisplayHandle;
use smithay::reexports::wayland_server::Resource;
use smithay::reexports::wayland_server::backend::ClientData;
use smithay::reexports::wayland_server::protocol::wl_buffer::WlBuffer;
use smithay::reexports::wayland_server::protocol::wl_callback::WlCallback;
use smithay::reexports::wayland_server::protocol::wl_seat::WlSeat;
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
use smithay::wayland::shell::xdg::XdgShellHandler;
use smithay::wayland::shell::xdg::XdgShellState;
use smithay::wayland::shell::xdg::XdgToplevelSurfaceData;
use smithay::wayland::shell::xdg::decoration::XdgDecorationHandler;
use smithay::wayland::shell::xdg::decoration::XdgDecorationState;
use smithay::wayland::shm::ShmHandler;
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
	pub seat: Seat<Self>,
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
	/// Whether it may show something new since it was last painted.
	pub is_dirty: bool,
	/// What it was last painted from.
	pub layers: Vec<SurfaceLayer>,
	/// Told once a frame is shown.
	pub callbacks: Vec<WlCallback>,
	/// When it was last told.
	pub last_frame: Option<Instant>,
}

/// A popup as its client has it.
pub(super) struct PopupState {
	pub surface: PopupSurface,
	/// The popup's entity, once it has one.
	pub entity: Option<Entity>,
	/// Where the client was told it is, from its parent's top left.
	pub geometry: Rectangle<i32, Logical>,
	/// Whether it takes the keyboard while it is open, as a menu does.
	pub grabs: bool,
}

/// What is kept of a connection as long as it lasts.
pub(super) struct ConnectionState {
	compositor: CompositorClientState,
	/// What its client may have kept here, all its connections together.
	allowance: PixelAllowance,
	/// Counts the client's connections by how many hold it.
	_open: Arc<()>,
}

impl ConnectionState {
	/// One more connection of the client given `allowance`, counted by `open`.
	pub fn new(allowance: &PixelAllowance, open: &Arc<()>) -> Self {
		Self {
			compositor: default(),
			allowance: allowance.clone(),
			_open: open.clone(),
		}
	}
}

impl ClientData for ConnectionState {}

impl ProtocolState {
	/// How long a held key waits to repeat, and how often it then does.
	const REPEAT_DELAY_MS: i32 = 400;
	const REPEATS_PER_SECOND: i32 = 25;
	/// What windows are told of the screen they are on, which has no other
	/// size than the ones they are configured to.
	const OUTPUT_SIZE: (i32, i32) = (1920, 1080);

	/// The globals of a client whose keyboard is `layout`.
	pub fn new(handle: &DisplayHandle, layout: &str) -> Result<Self> {
		let mut seats = SeatState::new();
		let mut seat = seats.new_wl_seat(handle, "beet");
		seat.add_keyboard(
			KeyFinder::config(layout),
			Self::REPEAT_DELAY_MS,
			Self::REPEATS_PER_SECOND,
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
			shell: XdgShellState::new::<Self>(handle),
			shm: ShmState::new::<Self>(handle, []),
			data_device: DataDeviceState::new::<Self>(handle),
			_decoration: XdgDecorationState::new::<Self>(handle),
			seats,
			output,
			seat,
			windows: default(),
			popups: default(),
		}
		.xok()
	}

	/// The window whose own surface is `surface`.
	pub fn window(&mut self, surface: &WlSurface) -> Option<&mut WindowState> {
		self.windows
			.iter_mut()
			.find(|window| window.surface.wl_surface() == surface)
	}

	/// The popup whose own surface is `surface`.
	fn popup(&self, surface: &WlSurface) -> Option<&PopupState> {
		self.popups
			.iter()
			.find(|popup| popup.surface.wl_surface() == surface)
	}

	/// The surface of the window that `surface`, a window's or a popup's, is
	/// in, and where from its top left. `None` for a popup with no parent.
	pub fn place(&self, surface: &WlSurface) -> Option<(WlSurface, IVec2)> {
		let mut surface = surface.clone();
		let mut place = IVec2::ZERO;
		while let Some(popup) = self.popup(&surface) {
			place += IVec2::new(popup.geometry.loc.x, popup.geometry.loc.y);
			surface = popup.surface.get_parent_surface()?;
		}
		(surface, place).xsome()
	}

	/// The popups in the window of `surface`, the lowest first, and where
	/// each is from the window's top left.
	pub fn popups_of(
		&self,
		surface: &WlSurface,
	) -> impl Iterator<Item = (&PopupState, IVec2)> {
		self.popups.iter().filter_map(move |popup| {
			let (root, place) = self.place(popup.surface.wl_surface())?;
			(&root == surface).then_some((popup, place))
		})
	}

	/// Each surface the window of `surface` shows, the lowest first, and the
	/// window's size.
	pub fn layers(&self, surface: &WlSurface) -> (UVec2, Vec<SurfaceLayer>) {
		let geometry = Self::geometry(surface);
		let mut layers = Self::tree(surface, -geometry.min);
		for (popup, place) in self.popups_of(surface) {
			let surface = popup.surface.wl_surface();
			let origin = place - Self::geometry(surface).min;
			layers.extend(Self::tree(surface, origin));
		}
		(geometry.size().as_uvec2(), layers)
	}

	/// The part of a tree of surfaces its client calls the window, leaving
	/// out a shadow it draws around it, from the tree's own top left.
	pub fn geometry(surface: &WlSurface) -> IRect {
		let bounds = Self::tree(surface, IVec2::ZERO)
			.iter()
			.map(SurfaceLayer::rect)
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
		.unwrap_or(bounds)
	}

	/// Each surface of a tree that shows something, the lowest first,
	/// `surface`'s own top left at `origin`.
	fn tree(surface: &WlSurface, origin: IVec2) -> Vec<SurfaceLayer> {
		let place = |states: &SurfaceData, parent: &IVec2| {
			let location = states
				.cached_state
				.get::<SubsurfaceCachedState>()
				.current()
				.location;
			*parent + IVec2::new(location.x, location.y)
		};
		let is_shown = |states: &SurfaceData| {
			SurfacePixels::of(states).size() != UVec2::ZERO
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
					layers.push(SurfaceLayer {
						surface: surface.clone(),
						origin: place(states, parent),
						size: SurfacePixels::of(states).size(),
					});
				}
			},
			|_, _, _| true,
		);
		layers
	}

	/// Tells a window or a popup its size before it first draws, as it may
	/// not until then.
	fn configure_first(&self, surface: &WlSurface) {
		if let Some(window) = self
			.windows
			.iter()
			.find(|window| window.surface.wl_surface() == surface)
		{
			if window.surface.is_initial_configure_sent() {
				window.surface.ensure_configured();
			} else {
				window.surface.send_configure();
			}
		} else if let Some(popup) = self.popup(surface) {
			if popup.surface.is_initial_configure_sent() {
				popup.surface.ensure_configured();
			} else if let Err(err) = popup.surface.send_configure() {
				debug!("a Wayland popup was not configured: {err}");
			}
		}
	}

	/// Where the popup `positioner` describes goes, moved as it allows to
	/// lie in the window its `parent` is in, from its parent's top left.
	fn popup_geometry(
		&self,
		parent: Option<WlSurface>,
		positioner: PositionerState,
	) -> Rectangle<i32, Logical> {
		parent
			.and_then(|parent| self.place(&parent))
			.map(|(window, place)| {
				let size = Self::geometry(&window).size();
				positioner.get_unconstrained_geometry(Rectangle::new(
					(-place.x, -place.y).into(),
					(size.x, size.y).into(),
				))
			})
			.unwrap_or_else(|| positioner.get_geometry())
	}

	/// Marks the window `surface` is in to be painted again.
	fn mark_dirty(&mut self, surface: &WlSurface) {
		if let Some((window, _)) = self.place(surface)
			&& let Some(window) = self.window(&window)
		{
			window.is_dirty = true;
		}
	}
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
		let allowance = surface
			.client()
			.and_then(|client| {
				client
					.get_data::<ConnectionState>()
					.map(|connection| connection.allowance.clone())
			})
			.unwrap_or_default();
		let mut callbacks = Vec::new();
		with_surface_tree_upward(
			surface,
			(),
			|_, _, _| TraversalAction::DoChildren(()),
			|_, states, _| {
				SurfacePixels::commit(states, &allowance);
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
		let mut root = surface.clone();
		while let Some(parent) = get_parent(&root) {
			root = parent;
		}
		self.output.enter(surface);
		self.configure_first(&root);
		if let Some((window, _)) = self.place(&root)
			&& let Some(window) = self.window(&window)
		{
			window.callbacks.append(&mut callbacks);
			window.is_dirty = true;
		}
	}
}

impl BufferHandler for ProtocolState {
	// its pixels were copied as it was committed
	fn buffer_destroyed(&mut self, _buffer: &WlBuffer) {}
}

impl ShmHandler for ProtocolState {
	fn shm_state(&self) -> &ShmState { &self.shm }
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
			entity: None,
			is_dirty: true,
			layers: default(),
			callbacks: default(),
			last_frame: None,
		});
	}

	fn new_popup(
		&mut self,
		surface: PopupSurface,
		positioner: PositionerState,
	) {
		let geometry =
			self.popup_geometry(surface.get_parent_surface(), positioner);
		surface.with_pending_state(|state| state.geometry = geometry);
		self.popups.push(PopupState {
			surface,
			entity: None,
			geometry,
			grabs: false,
		});
	}

	fn reposition_request(
		&mut self,
		surface: PopupSurface,
		positioner: PositionerState,
		token: u32,
	) {
		let geometry =
			self.popup_geometry(surface.get_parent_surface(), positioner);
		surface.with_pending_state(|state| {
			state.geometry = geometry;
			state.positioner = positioner;
		});
		surface.send_repositioned(token);
		if let Some(popup) = self
			.popups
			.iter_mut()
			.find(|popup| popup.surface == surface)
		{
			popup.geometry = geometry;
		}
		self.mark_dirty(surface.wl_surface());
	}

	fn grab(&mut self, surface: PopupSurface, _seat: WlSeat, _serial: Serial) {
		if let Some(popup) = self
			.popups
			.iter_mut()
			.find(|popup| popup.surface == surface)
		{
			popup.grabs = true;
		}
	}

	fn toplevel_destroyed(&mut self, surface: ToplevelSurface) {
		// kept until its entity is despawned
		if let Some(window) = self.window(surface.wl_surface()) {
			window.is_dirty = true;
		}
	}

	fn popup_destroyed(&mut self, surface: PopupSurface) {
		self.mark_dirty(surface.wl_surface());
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
		let pasted = pasted.clone();
		// a client reads it when it likes, or never
		async_ext::spawn(async move {
			use beet::exports::futures_lite::AsyncWriteExt;
			async_io::Async::new(std::fs::File::from(file))?
				.write_all(pasted.as_bytes())
				.await?;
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
}

smithay::delegate_compositor!(ProtocolState);
smithay::delegate_shm!(ProtocolState);
smithay::delegate_seat!(ProtocolState);
smithay::delegate_output!(ProtocolState);
smithay::delegate_xdg_shell!(ProtocolState);
smithay::delegate_xdg_decoration!(ProtocolState);
smithay::delegate_data_device!(ProtocolState);
