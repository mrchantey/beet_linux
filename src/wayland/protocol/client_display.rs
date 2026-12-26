//! [`ClientDisplay`], the display one client is served, and
//! [`ClientDisplays`], every one of a world.
use super::*;
use beet::exports::bevy::input::ButtonState;
use beet::exports::bevy::input::keyboard::KeyCode;
use beet::exports::bevy::input::mouse::MouseButton;
use beet::exports::bevy::input::mouse::MouseScrollUnit;
use beet::exports::bevy::math::IRect;
use beet::exports::bevy::math::IVec2;
use beet::exports::bevy::math::UVec2;
use beet::exports::bevy::math::Vec2;
use beet::prelude::*;
use core::ops::DerefMut;
use smithay::backend::input::Axis;
use smithay::backend::input::AxisSource;
use smithay::backend::input::ButtonState as WaylandButtonState;
use smithay::backend::input::KeyState;
use smithay::input::keyboard::FilterResult;
use smithay::input::keyboard::KeyboardHandle;
use smithay::input::keyboard::Keycode;
use smithay::input::pointer::AxisFrame;
use smithay::input::pointer::ButtonEvent;
use smithay::input::pointer::MotionEvent;
use smithay::input::pointer::PointerHandle;
use smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::State;
use smithay::reexports::wayland_server::Display;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::Logical;
use smithay::utils::Point;
use smithay::utils::SERIAL_COUNTER;
use smithay::wayland::compositor::SurfaceAttributes;
use smithay::wayland::compositor::with_states;
use smithay::wayland::selection::data_device::set_data_device_selection;
use std::os::fd::AsFd;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::sync::Arc;

/// The display of each client a world serves, by the client's entity.
#[derive(Default, Deref, DerefMut)]
pub(in crate::wayland) struct ClientDisplays(HashMap<Entity, ClientDisplay>);

/// One client's display, shared by no other client, so none is told of
/// another's windows, focus, input or selection.
pub(in crate::wayland) struct ClientDisplay {
	display: Display<ProtocolState>,
	state: ProtocolState,
	keys: KeyFinder,
	/// Each key held down and what it was pressed as.
	held: HashMap<KeyCode, HeldKey>,
	/// What the protocol's times count from.
	started: Instant,
	/// What the client may have kept here.
	allowance: PixelAllowance,
	/// Held by each open connection beside this.
	open: Arc<()>,
}

/// A key pressed and yet to be released.
struct HeldKey {
	code: Keycode,
	/// The modifiers pressed for it alone, released after it.
	modifiers: Vec<Keycode>,
}

impl ClientDisplay {
	/// The least time between two frames of a window.
	pub const FRAME: Duration = Duration::from_millis(16);
	/// How far a line of a wheel scrolls, in pixels.
	const LINE: f64 = 15.;
	/// What the protocol counts a line of a wheel as.
	const LINE_STEPS: f32 = 120.;
	/// The most connections one client has at once, each taking a file handle
	/// of this process.
	const MAX_CONNECTIONS: usize = 32;

	/// A display no client is connected to, its keyboard `layout`.
	pub fn new(layout: &str) -> Result<Self> {
		let display = Display::new()?;
		Self {
			state: ProtocolState::new(&display.handle(), layout)?,
			keys: KeyFinder::new(layout)?,
			held: default(),
			started: Instant::now(),
			allowance: default(),
			open: default(),
			display,
		}
		.xok()
	}

	/// What is readable once a client has said something.
	pub fn readable(&self) -> Result<OwnedFd> {
		self.display.as_fd().try_clone_to_owned()?.xok()
	}

	/// Serves the connection of a client or of a program it started.
	///
	/// # Errors
	/// Errors where it has as many as one client may.
	pub fn connect(&mut self, stream: UnixStream) -> Result {
		if Arc::strong_count(&self.open) > Self::MAX_CONNECTIONS {
			bevybail!(
				"a client has at most {} connections",
				Self::MAX_CONNECTIONS
			);
		}
		self.display.handle().insert_client(
			stream,
			Arc::new(ConnectionState::new(&self.allowance, &self.open)),
		)?;
		OK
	}

	/// Answers all the client has said, without waiting.
	pub fn dispatch(&mut self) -> Result {
		self.display.dispatch_clients(&mut self.state)?;
		OK
	}

	/// Sends all the client is to be told. What it is not reading yet waits.
	pub fn flush(&mut self) {
		if let Err(err) = self.display.flush_clients() {
			debug!("a Wayland client was told nothing: {err}");
		}
	}

	/// Forgets each window and popup its client closed, the entity of each
	/// returned.
	pub fn take_closed(&mut self) -> Vec<Entity> {
		let is_dead_window = |window: &mut WindowState| !window.is_alive();
		let is_dead_popup = |popup: &mut PopupState| !popup.is_alive();
		self.state
			.popups
			.extract_if(.., is_dead_popup)
			.filter_map(|popup| popup.entity)
			.chain(
				self.state
					.windows
					.extract_if(.., is_dead_window)
					.filter_map(|window| window.entity),
			)
			.collect()
	}

	/// How many windows its client has open.
	pub fn window_count(&self) -> usize { self.state.windows.len() }

	/// The entity of the window at `index`, the oldest first.
	pub fn window_entity(&mut self, index: usize) -> &mut Option<Entity> {
		&mut self.state.windows[index].entity
	}

	/// What the client calls the window at `index` and the program it says
	/// it is of, each empty where it says nothing.
	pub fn window_names(&self, index: usize) -> [SmolStr; 2] {
		self.state.windows[index].names()
	}

	/// Every popup of a window that has an entity, by its index, the lowest
	/// first: that entity, and the popup's rectangle from the window's top
	/// left.
	pub fn popups(&mut self) -> Vec<(usize, Entity, IRect)> {
		self.state
			.popups
			.iter()
			.enumerate()
			.filter_map(|(index, popup)| {
				let (window, place) =
					self.state.place(popup.surface.wl_surface())?;
				let window = self
					.state
					.windows
					.iter()
					.find(|other| other.surface.wl_surface() == &window)?;
				let size = popup.geometry.size;
				let rect = IRect {
					min: place,
					max: place + IVec2::new(size.w, size.h),
				};
				(index, window.entity?, rect).xsome()
			})
			.collect()
	}

	/// The entity of the popup at `index` of [`Self::popups`].
	pub fn popup_entity(&mut self, index: usize) -> &mut Option<Entity> {
		&mut self.state.popups[index].entity
	}

	/// Paints what changed in the window at `index` onto `frame`, which it was last painted onto.
	pub fn paint(
		&mut self,
		index: usize,
		mut frame: impl DerefMut<Target = PixelFrame>,
	) -> Result {
		if !core::mem::take(&mut self.state.windows[index].is_dirty) {
			return OK;
		}
		let surface = self.state.windows[index].surface.wl_surface().clone();
		let (size, layers) = self.state.layers(&surface);
		let before = core::mem::replace(
			&mut self.state.windows[index].layers,
			layers.clone(),
		);
		// taken however much is painted, else it is painted again later
		let changed = layers.iter().flat_map(SurfaceLayer::take_damage);
		if frame.size() != size {
			changed.count();
			let whole = beet::exports::bevy::math::URect::from_corners(
				UVec2::ZERO,
				size,
			);
			*frame =
				PixelFrame::new(size, SurfaceLayer::paint(&layers, whole))?;
			return OK;
		}
		let bounds = IRect::from_corners(IVec2::ZERO, size.as_ivec2());
		let damage = changed
			.chain(Self::moved(&before, &layers))
			.map(|rect| rect.intersect(bounds))
			.filter(|rect| !rect.is_empty())
			.collect::<Vec<_>>();
		for rect in SurfacePixels::bounded(damage)
			.into_iter()
			.map(|rect| rect.as_urect())
		{
			frame.copy_from(rect, &SurfaceLayer::paint(&layers, rect))?;
		}
		OK
	}

	/// What of a window shows another surface than it did, or the same ones
	/// in another order.
	fn moved(before: &[SurfaceLayer], after: &[SurfaceLayer]) -> Vec<IRect> {
		if before == after {
			return default();
		}
		let is_same_set = before.len() == after.len()
			&& before.iter().all(|layer| after.contains(layer));
		before
			.iter()
			.chain(after)
			.filter(|layer| {
				is_same_set || !before.contains(layer) || !after.contains(layer)
			})
			.map(SurfaceLayer::rect)
			.collect()
	}

	/// Tells the window at `entity` to be `size`, never none of either way,
	/// which would leave it to the client.
	pub fn resize(&mut self, entity: Entity, size: UVec2) {
		let size = size.max(UVec2::ONE).as_ivec2();
		if let Some(window) = self.window_at(entity) {
			let surface = &window.surface;
			surface.with_pending_state(|state| {
				state.size = Some((size.x, size.y).into())
			});
			if surface.is_initial_configure_sent() {
				surface.send_pending_configure();
			}
		}
	}

	/// Asks the client to close the window at `entity`, which it may not.
	pub fn close(&mut self, entity: Entity) {
		if let Some(window) = self.window_at(entity) {
			window.surface.send_close();
		}
	}

	/// The window with the keyboard, `None` where no window has it.
	pub fn focused(&self) -> Option<Entity> {
		let surface = self.keyboard().current_focus()?;
		let (window, _) = self.state.place(&surface)?;
		self.state
			.windows
			.iter()
			.find(|other| other.surface.wl_surface() == &window)?
			.entity
	}

	/// Gives the keyboard to the window at `entity`, or to the menu open on
	/// it, closing the menus open on any other and taking the pointer from
	/// where nobody points now.
	pub fn focus(&mut self, entity: Option<Entity>) {
		let window = entity
			.and_then(|entity| self.window_at(entity))
			.map(|window| window.surface.wl_surface().clone());
		let menu = window.as_ref().and_then(|window| {
			self.state
				.popups_of(window)
				.filter(|(popup, _)| popup.grabs)
				.last()
				.map(|(popup, _)| popup.surface.wl_surface().clone())
		});
		let focus = menu.or_else(|| window.clone());
		let keyboard = self.keyboard();
		if keyboard.current_focus() == focus {
			return;
		}
		let was = self.focused();
		keyboard.set_focus(
			&mut self.state,
			focus,
			SERIAL_COUNTER.next_serial(),
		);
		if was == entity {
			return;
		}
		for other in self.state.windows.iter() {
			let is_focused =
				Some(other.surface.wl_surface()) == window.as_ref();
			other.surface.with_pending_state(|state| match is_focused {
				true => state.states.set(State::Activated),
				false => state.states.unset(State::Activated),
			});
			if other.surface.is_initial_configure_sent() {
				other.surface.send_pending_configure();
			}
			if !is_focused {
				let menus = self
					.state
					.popups_of(other.surface.wl_surface())
					.filter(|(popup, _)| popup.grabs)
					.collect::<Vec<_>>();
				// the topmost first, as the protocol asks
				for (menu, _) in menus.into_iter().rev() {
					menu.surface.send_popup_done();
				}
			}
		}
		self.point(None, Vec2::ZERO);
	}

	/// Hands the client what a user did in the window at `entity`.
	pub fn input(&mut self, entity: Entity, input: &SubjectInputKind) {
		// what goes up as a view is left went down here, and takes nothing back
		let is_release = match input {
			SubjectInputKind::Key(key) => key.state == ButtonState::Released,
			SubjectInputKind::Pointer(pointer) => {
				matches!(pointer.kind, PointerInputKind::Released(_))
			}
			SubjectInputKind::Paste(_) => false,
		};
		if !is_release {
			self.focus(Some(entity));
		}
		match input {
			SubjectInputKind::Key(key) => self.key(key),
			SubjectInputKind::Paste(text) => self.paste(text),
			SubjectInputKind::Pointer(pointer) => {
				self.point(Some(entity), pointer.position);
				match pointer.kind {
					PointerInputKind::Moved => {}
					PointerInputKind::Pressed(button) => {
						self.press(button, WaylandButtonState::Pressed)
					}
					PointerInputKind::Released(button) => {
						self.press(button, WaylandButtonState::Released)
					}
					PointerInputKind::Scrolled { unit, delta } => {
						self.scroll(unit, delta)
					}
				}
			}
		}
	}

	/// Tells the client a frame of the window at `entity` was shown, unless
	/// it was told less than a [`FRAME`](Self::FRAME) ago. Returns whether it
	/// is yet to be told.
	pub fn frame_shown(&mut self, entity: Entity) -> bool {
		let time = self.time();
		let Some(window) = self
			.window_at(entity)
			.filter(|window| !window.callbacks.is_empty())
		else {
			return false;
		};
		if window
			.last_frame
			.is_some_and(|last| last.elapsed() < Self::FRAME)
		{
			return true;
		}
		window.last_frame = Some(Instant::now());
		for callback in window.callbacks.drain(..) {
			callback.done(time);
		}
		false
	}

	/// The window at `entity`.
	fn window_at(&mut self, entity: Entity) -> Option<&mut WindowState> {
		self.state
			.windows
			.iter_mut()
			.find(|window| window.entity == Some(entity))
	}

	/// The time the protocol is told.
	fn time(&self) -> u32 { self.started.elapsed().as_millis() as u32 }

	fn keyboard(&self) -> KeyboardHandle<ProtocolState> {
		self.state.seat.get_keyboard().expect("the seat has one")
	}

	fn pointer(&self) -> PointerHandle<ProtocolState> {
		self.state.seat.get_pointer().expect("the seat has one")
	}

	/// Presses or releases a key, a client repeating a held one itself.
	fn key(&mut self, input: &KeyInput) {
		match input.state {
			ButtonState::Pressed if input.repeat => {}
			ButtonState::Pressed => {
				let Some(found) = self.keys.find(input) else {
					debug!(
						"no key of the client's layout types {:?}",
						input.logical_key
					);
					return;
				};
				// a modifier the user holds and the client was never told of
				let held = self.keyboard().modifier_state();
				let wants = |modifier, is_held: bool| {
					(input.modifiers.contains(modifier) && !is_held)
						.then(|| KeyFinder::modifier(modifier))
						.flatten()
				};
				let shift = (found.shifted && !held.shift)
					.then(|| KeyFinder::modifier(Modifiers::SHIFT))
					.flatten()
					.or_else(|| wants(Modifiers::SHIFT, held.shift));
				let modifiers = [
					wants(Modifiers::CTRL, held.ctrl),
					wants(Modifiers::ALT, held.alt),
					shift,
				]
				.into_iter()
				.flatten()
				.filter(|modifier| *modifier != found.code)
				.collect::<Vec<_>>();
				for modifier in modifiers.iter() {
					self.send_key(*modifier, KeyState::Pressed);
				}
				self.send_key(found.code, KeyState::Pressed);
				self.held.insert(input.key_code, HeldKey {
					code: found.code,
					modifiers,
				});
			}
			ButtonState::Released => {
				if let Some(held) = self.held.remove(&input.key_code) {
					self.send_key(held.code, KeyState::Released);
					for modifier in held.modifiers.into_iter().rev() {
						self.send_key(modifier, KeyState::Released);
					}
				}
			}
		}
	}

	fn send_key(&mut self, code: Keycode, state: KeyState) {
		let time = self.time();
		self.keyboard().input::<(), _>(
			&mut self.state,
			code,
			state,
			SERIAL_COUNTER.next_serial(),
			time,
			|_, _, _| FilterResult::Forward,
		);
	}

	/// Offers `text` as the selection and presses the keyboard's own paste
	/// key, whatever the client's shortcut for it is.
	fn paste(&mut self, text: &str) {
		set_data_device_selection(
			&self.state.handle,
			&self.state.seat,
			["text/plain;charset=utf-8", "text/plain", "UTF8_STRING"]
				.map(String::from)
				.into(),
			text.into(),
		);
		if let Some(paste) = KeyFinder::physical(KeyCode::Paste) {
			self.send_key(paste, KeyState::Pressed);
			self.send_key(paste, KeyState::Released);
		}
	}

	/// Points at `position` of the window at `entity`, or nowhere.
	fn point(&mut self, entity: Option<Entity>, position: Vec2) {
		let focus =
			entity.and_then(|entity| self.surface_under(entity, position));
		let event = MotionEvent {
			location: (f64::from(position.x), f64::from(position.y)).into(),
			serial: SERIAL_COUNTER.next_serial(),
			time: self.time(),
		};
		let pointer = self.pointer();
		pointer.motion(&mut self.state, focus, &event);
		pointer.frame(&mut self.state);
	}

	/// The topmost surface taking the pointer at `position` of the window at
	/// `entity`, and its own top left there.
	fn surface_under(
		&mut self,
		entity: Entity,
		position: Vec2,
	) -> Option<(WlSurface, Point<f64, Logical>)> {
		let window = self.window_at(entity)?.surface.wl_surface().clone();
		let (_, layers) = self.state.layers(&window);
		let pointed = position.floor().as_ivec2();
		layers
			.into_iter()
			.rev()
			.find(|layer| {
				let place = pointed - layer.origin;
				layer.rect().contains(pointed)
					&& pointed.cmplt(layer.rect().max).all()
					&& with_states(&layer.surface, |states| {
						states
							.cached_state
							.get::<SurfaceAttributes>()
							.current()
							.input_region
							.as_ref()
							.is_none_or(|region| {
								region.contains((place.x, place.y))
							})
					})
			})
			.map(|layer| {
				let origin =
					(f64::from(layer.origin.x), f64::from(layer.origin.y));
				(layer.surface, origin.into())
			})
	}

	fn press(&mut self, button: MouseButton, state: WaylandButtonState) {
		// `linux/input-event-codes.h`
		let button = match button {
			MouseButton::Left => 0x110,
			MouseButton::Right => 0x111,
			MouseButton::Middle => 0x112,
			MouseButton::Back => 0x113,
			MouseButton::Forward => 0x114,
			MouseButton::Other(_) => return,
		};
		let event = ButtonEvent {
			serial: SERIAL_COUNTER.next_serial(),
			time: self.time(),
			button,
			state,
		};
		let pointer = self.pointer();
		pointer.button(&mut self.state, &event);
		pointer.frame(&mut self.state);
	}

	/// Turns the wheel, which the protocol counts toward the bottom and the
	/// right.
	fn scroll(&mut self, unit: MouseScrollUnit, delta: Vec2) {
		let (source, scale) = match unit {
			MouseScrollUnit::Line => (AxisSource::Wheel, Self::LINE),
			MouseScrollUnit::Pixel => (AxisSource::Continuous, 1.),
		};
		let frame = [(Axis::Horizontal, delta.x), (Axis::Vertical, delta.y)]
			.into_iter()
			.filter(|(_, delta)| *delta != 0.)
			.fold(
				AxisFrame::new(self.time()).source(source),
				|frame, (axis, delta)| {
					let frame = frame.value(axis, -f64::from(delta) * scale);
					match unit {
						MouseScrollUnit::Line => {
							frame.v120(axis, (-delta * Self::LINE_STEPS) as i32)
						}
						MouseScrollUnit::Pixel => frame,
					}
				},
			);
		let pointer = self.pointer();
		pointer.axis(&mut self.state, frame);
		pointer.frame(&mut self.state);
	}
}
