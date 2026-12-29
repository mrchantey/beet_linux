//! [`ClientDisplay`], the display one client is served.
use super::*;
use crate::input_code::InputCode;
use beet::exports::bevy::input::ButtonState;
use beet::exports::bevy::input::keyboard::KeyCode;
use beet::exports::bevy::input::mouse::MouseButton;
use beet::exports::bevy::input::mouse::MouseScrollUnit;
use beet::exports::bevy::math::IRect;
use beet::exports::bevy::math::IVec2;
use beet::exports::bevy::math::URect;
use beet::exports::bevy::math::UVec2;
use beet::exports::bevy::math::Vec2;
use beet::prelude::*;
use core::ops::DerefMut;
use core::panic::AssertUnwindSafe;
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
use smithay::wayland::shell::xdg::ToplevelSurface;
use std::os::fd::AsFd;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::sync::Arc;

/// One client's display, on the client and shared by no other, so none is
/// told of another's windows, focus, input or selection.
#[derive(Component)]
pub(in crate::wayland) struct ClientDisplay {
	display: Display<ProtocolState>,
	state: ProtocolState,
	keys: KeyFinder,
	/// Each key the user holds down and what it was pressed as.
	held: HashMap<KeyCode, Keycode>,
	/// How the modifiers were changed for the last key pressed, put back
	/// before the next goes down or up.
	adjusted: AdjustedModifiers,
	/// What the protocol's times count from.
	started: Instant,
	/// Held by each open connection beside this.
	connections: Arc<()>,
}

/// Modifiers changed so a key types what the user's own keyboard did.
#[derive(Default)]
struct AdjustedModifiers {
	/// Pressed though the user does not hold them.
	pressed: Vec<Keycode>,
	/// Released though the user does.
	lifted: Vec<Keycode>,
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
		let mut state = ProtocolState::new(&display.handle(), layout)?;
		Self {
			keys: state.key_finder(),
			state,
			held: default(),
			adjusted: default(),
			started: Instant::now(),
			connections: default(),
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
		if Arc::strong_count(&self.connections) > Self::MAX_CONNECTIONS {
			bevybail!(
				"a client has at most {} connections",
				Self::MAX_CONNECTIONS
			);
		}
		self.display.handle().insert_client(
			stream,
			Arc::new(ConnectionState::new(&self.connections)),
		)?;
		OK
	}

	/// Answers all the client has said, without waiting.
	///
	/// # Errors
	/// Errors where it said something the protocol's own code panics on,
	/// after which this may be used no more.
	pub fn dispatch(&mut self) -> Result {
		// the runtime and every other client outlive what one makes panic
		std::panic::catch_unwind(AssertUnwindSafe(|| {
			self.display.dispatch_clients(&mut self.state)
		}))
		.map_err(|_| bevyhow!("a Wayland client made its server panic"))??;
		OK
	}

	/// Sends all the client is to be told. What it has no room to read is
	/// kept until the next update.
	pub fn flush(&mut self) {
		// fails for no client, each gone one being let go of as it is found
		self.display.flush_clients().ok();
	}

	/// Forgets each window and popup its client closed, the entity of each
	/// returned with that of each popup shown no longer.
	pub fn take_closed(&mut self) -> Vec<Entity> {
		let shown = self
			.state
			.windows
			.iter()
			.flat_map(|window| self.state.popups_of(&window.surface))
			.filter_map(|(popup, _)| popup.entity)
			.collect::<HashSet<_>>();
		let hidden = self
			.state
			.popups
			.iter_mut()
			.filter_map(|popup| {
				popup.entity.take_if(|entity| !shown.contains(entity))
			})
			.collect::<Vec<_>>();
		self.state.popups.retain(PopupState::is_alive);
		let closed = self
			.state
			.windows
			.extract_if(.., |window| !window.is_alive())
			.filter_map(|window| window.entity)
			.chain(hidden)
			.collect();
		// one gone may have been the only one of its scale
		self.state.rescale();
		closed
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

	/// Whether its client may say which launch a window is for
	/// ([`take_activated`](Self::take_activated)).
	pub fn activates(&self) -> bool { self.state.activations.is_bound }

	/// Each window its client has said a launch's token of since, by its
	/// index.
	pub fn take_activated(&mut self) -> Vec<(SmolStr, usize)> {
		core::mem::take(&mut self.state.activations.said)
			.into_iter()
			.filter_map(|(token, surface)| {
				let index = self.state.windows.iter().position(|window| {
					window.surface.wl_surface() == &surface
				})?;
				(token, index).xsome()
			})
			.collect()
	}

	/// Every popup shown by a window that has an entity, by its index, the
	/// lowest first: that entity, and the popup's rectangle in the pixels of
	/// the window's frame.
	pub fn popups(&self) -> Vec<(usize, Entity, IRect)> {
		let windows = self.state.windows.iter();
		windows
			.filter_map(|window| (window, window.entity?).xsome())
			.flat_map(|(window, entity)| {
				self.state
					.popups_of(&window.surface)
					.map(move |popup| (entity, window.scale as i32, popup))
			})
			.filter_map(|(entity, scale, (popup, place))| {
				let index = self
					.state
					.popups
					.iter()
					.position(|other| core::ptr::eq(other, popup))?;
				let max = place.saturating_add(popup.size().as_ivec2());
				let scale = IVec2::splat(scale);
				let rect = IRect {
					min: place.saturating_mul(scale),
					max: max.saturating_mul(scale),
				};
				(index, entity, rect).xsome()
			})
			.collect()
	}

	/// The entity of the popup at `index` of [`Self::popups`].
	pub fn popup_entity(&mut self, index: usize) -> &mut Option<Entity> {
		&mut self.state.popups[index].entity
	}

	/// Paints what changed in the window at `index` onto `frame`, which it
	/// was last painted onto. A window larger than its client has room for
	/// shows nothing.
	pub fn paint(
		&mut self,
		index: usize,
		mut frame: impl DerefMut<Target = PixelFrame>,
	) -> Result {
		let surface = self.state.windows[index].surface.clone();
		let (size, layers) = self.state.layers(&surface);
		let window = &mut self.state.windows[index];
		let scale = window.scale;
		let before = core::mem::replace(&mut window.layers, layers.clone());
		// taken however much is painted, else it is painted again later
		let changed = layers.iter().flat_map(WaylandSurfaceLayer::take_damage);
		let is_resized = window.painted.0 != size;
		// one shown nothing for want of room may have it by now
		if is_resized || window.painted.1 != scale || window.painted.2.is_none()
		{
			changed.count();
			// what it took is given back before more is taken
			window.painted = (size, scale, None);
			let pixels = size.saturating_mul(UVec2::splat(scale));
			window.painted.2 = self.state.allowance.take(pixels);
			let (size, layers) = match window.painted.2 {
				Some(_) => (size, layers),
				None => {
					debug!("a {size} Wayland window is more than is shown");
					default()
				}
			};
			let whole = IRect::from_corners(IVec2::ZERO, size.as_ivec2());
			let size_px = size * scale;
			let mut pixels = vec![
				0;
				size_px.x as usize
					* size_px.y as usize
					* PixelFrame::BYTES_PER_PIXEL
			];
			WaylandSurfaceLayer::paint(
				&layers,
				whole,
				size,
				scale,
				&mut pixels,
			);
			*frame = PixelFrame::new(size_px, pixels)?;
			if is_resized {
				self.state.replace_popups(&surface);
			}
			return OK;
		}
		let bounds = IRect::from_corners(IVec2::ZERO, size.as_ivec2());
		let damage = changed
			.chain(Self::moved(&before, &layers))
			.map(|rect| rect.intersect(bounds))
			.filter(|rect| !rect.is_empty())
			.collect::<Vec<_>>()
			.xmap(WaylandSurfacePixels::bounded);
		if !damage.is_empty() {
			let changed = damage.iter().map(IRect::as_urect).map(|rect| {
				URect::from_corners(rect.min * scale, rect.max * scale)
			});
			frame.write(changed, |pixels| {
				for rect in damage.iter() {
					WaylandSurfaceLayer::paint(
						&layers, *rect, size, scale, pixels,
					);
				}
			});
		}
		OK
	}

	/// What of a window shows another surface than it did, or the same ones
	/// in another order.
	fn moved(
		before: &[WaylandSurfaceLayer],
		after: &[WaylandSurfaceLayer],
	) -> Vec<IRect> {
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
			.map(WaylandSurfaceLayer::rect)
			.collect()
	}

	/// Gives the window at `entity` a frame of `scale` pixels to each unit its
	/// client counts in, painted afresh onto `frame` as its client may draw
	/// nothing for it, the scale the client is told of following
	/// ([`ProtocolState::rescale`]). Returns whether the window had another.
	pub fn rescale(
		&mut self,
		entity: Entity,
		scale: u32,
		frame: impl DerefMut<Target = PixelFrame>,
	) -> Result<bool> {
		let Some(index) = self.state.windows.iter().position(|window| {
			window.entity == Some(entity) && window.scale != scale
		}) else {
			return false.xok();
		};
		self.state.windows[index].scale = scale;
		self.state.rescale();
		self.paint(index, frame)?;
		true.xok()
	}

	/// Tells the window at `entity` to fill `size` pixels, never none of
	/// either way, which would leave it to the client.
	pub fn resize(&mut self, entity: Entity, size: UVec2) {
		if let Some(window) = self.window_at(entity) {
			// a part of a unit is cut off rather than left bare
			let size = UVec2::new(
				size.x.div_ceil(window.scale),
				size.y.div_ceil(window.scale),
			)
			.max(UVec2::ONE)
			.as_ivec2();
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
		self.keyboard()
			.current_focus()
			.and_then(|surface| self.state.window_around(&surface))?
			.entity
	}

	/// The window the pointer is on, `None` where it is on none.
	fn pointed_at(&self) -> Option<Entity> {
		self.pointer()
			.current_focus()
			.and_then(|surface| self.state.window_around(&surface))?
			.entity
	}

	/// Gives the keyboard to the window at `entity`, or to the menu open on
	/// it, closing the menus open on any other.
	pub fn focus(&mut self, entity: Option<Entity>) {
		let window = entity
			.and_then(|entity| self.window_at(entity))
			.map(|window| window.surface.clone());
		let menu = window.as_ref().and_then(|window| {
			self.state
				.popups_of(window)
				.filter(|(popup, _)| popup.grabs)
				.last()
				.map(|(popup, _)| popup.surface.wl_surface().clone())
		});
		let focus =
			menu.or_else(|| window.as_ref()?.wl_surface().clone().xsome());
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
		if was != entity {
			self.activate(window.as_ref());
		}
	}

	/// Tells each window whether it is `active`, dismissing the menus of
	/// those that are not.
	fn activate(&mut self, active: Option<&ToplevelSurface>) {
		for window in self.state.windows.iter().map(|window| &window.surface) {
			let is_active = active.is_some_and(|active| {
				active.xdg_toplevel() == window.xdg_toplevel()
			});
			window.with_pending_state(|state| match is_active {
				true => state.states.set(State::Activated),
				false => state.states.unset(State::Activated),
			});
			if window.is_initial_configure_sent() {
				window.send_pending_configure();
			}
		}
		// the topmost first, as the protocol asks
		for menu in self.state.popups.iter_mut().rev().filter(|popup| {
			popup.grabs && !popup.is_dismissed && !popup.is_in(active)
		}) {
			menu.is_dismissed = true;
			menu.surface.send_popup_done();
		}
	}

	/// Hands the client what a user did in the window at `entity`.
	pub fn input(&mut self, entity: Entity, input: &SubjectInputKind) {
		// what goes up as a view is left went down here, and takes nothing back
		let is_release = match input {
			SubjectInputKind::Key(key) => key.state == ButtonState::Released,
			SubjectInputKind::Pointer(pointer) => {
				matches!(
					pointer.kind,
					PointerInputKind::Released(_) | PointerInputKind::Left
				)
			}
			SubjectInputKind::Paste(_) => false,
		};
		if !is_release {
			self.focus(Some(entity));
		}
		match input {
			SubjectInputKind::Key(key) => self.key(key),
			SubjectInputKind::Paste(text) => self.paste(text),
			SubjectInputKind::Pointer(PointerInput {
				kind: PointerInputKind::Left,
				..
			}) => {
				// it may be on another window by now
				if self.pointed_at() == Some(entity) {
					self.point(None, Vec2::ZERO);
				}
			}
			SubjectInputKind::Pointer(pointer) => {
				self.point(Some(entity), pointer.position);
				match pointer.kind {
					PointerInputKind::Moved | PointerInputKind::Left => {}
					PointerInputKind::Pressed(button) => {
						self.press(button, WaylandButtonState::Pressed)
					}
					PointerInputKind::Released(button) => {
						self.press(button, WaylandButtonState::Released)
					}
					PointerInputKind::Scrolled { unit, delta } => {
						self.scroll(entity, unit, delta)
					}
				}
			}
		}
	}

	/// Tells the client a frame of the window at `entity` was shown, or
	/// returns true where it was told less than a [`FRAME`](Self::FRAME) ago,
	/// for this to be asked again.
	pub fn defers_frame(&mut self, entity: Entity) -> bool {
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
		if input.state == ButtonState::Pressed && input.repeat {
			return;
		}
		self.restore_modifiers();
		match input.state {
			ButtonState::Pressed => {
				let held = HeldLevels::from(self.keyboard().modifier_state());
				let Some(found) = self.keys.find(input, held) else {
					debug!(
						"no key of the client's layout types {:?}",
						input.logical_key
					);
					return;
				};
				self.adjust_modifiers(input, &found);
				self.send_key(found.code, KeyState::Pressed);
				self.held.insert(input.key_code, found.code);
			}
			ButtonState::Released => {
				if let Some(code) = self.held.remove(&input.key_code) {
					self.send_key(code, KeyState::Released);
				}
			}
		}
	}

	/// Changes the modifiers to those `found` types what the user did with,
	/// and presses any they hold that the client was never told of.
	fn adjust_modifiers(&mut self, input: &KeyInput, found: &FoundKey) {
		if KeyFinder::is_modifier(input.key_code) {
			return;
		}
		let now = self.keyboard().modifier_state();
		let holds_alt_gr = self.held.contains_key(&KeyCode::AltRight);
		let holds = |modifier| input.modifiers.contains(modifier);
		// alt is what the right one is where it picks no level
		let is_alt =
			holds(Modifiers::ALT) && !holds_alt_gr && !found.levels.alt_gr;
		let is_shortcut = holds(Modifiers::CTRL) || is_alt;
		let levels = match found.is_typed {
			true => found.levels,
			false => HeldLevels {
				shift: holds(Modifiers::SHIFT),
				alt_gr: now.iso_level3_shift,
				..found.levels
			},
		};
		// a shortcut is what is held, so nothing of it is lifted
		let lifted = [
			(
				now.shift && !levels.shift,
				[KeyCode::ShiftLeft, KeyCode::ShiftRight].as_slice(),
			),
			// where it is on another key, the user's right alt picked a level
			// the client's keyboard may take for a shortcut
			(
				!levels.alt_gr
					&& (now.iso_level3_shift
						|| KeyFinder::physical(input.key_code)
							!= Some(found.code)),
				&[KeyCode::AltRight],
			),
		]
		.into_iter()
		.filter(|(is_lifted, _)| *is_lifted && found.is_typed && !is_shortcut)
		.flat_map(|(_, keys)| keys)
		.filter_map(|key| self.held.get(key).copied())
		.collect::<Vec<_>>();
		let pressed = [
			(holds(Modifiers::CTRL) && !now.ctrl, KeyCode::ControlLeft),
			(is_alt && !now.alt, KeyCode::AltLeft),
			(levels.alt_gr && !now.iso_level3_shift, KeyCode::AltRight),
			(levels.shift && !now.shift, KeyCode::ShiftLeft),
		]
		.into_iter()
		.filter(|(is_pressed, _)| *is_pressed)
		.filter_map(|(_, key)| KeyFinder::physical(key))
		.collect::<Vec<_>>();
		for code in lifted.iter() {
			self.send_key(*code, KeyState::Released);
		}
		for code in pressed.iter() {
			self.send_key(*code, KeyState::Pressed);
		}
		self.adjusted = AdjustedModifiers { pressed, lifted };
	}

	/// Puts the modifiers back to what the user holds.
	fn restore_modifiers(&mut self) {
		let AdjustedModifiers { pressed, lifted } =
			core::mem::take(&mut self.adjusted);
		for code in pressed.into_iter().rev() {
			self.send_key(code, KeyState::Released);
		}
		for code in lifted {
			self.send_key(code, KeyState::Pressed);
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

	/// How many pixels of its frame are in each unit of the window at
	/// `entity`.
	fn scale_of(&mut self, entity: Entity) -> f32 {
		self.window_at(entity)
			.map_or(1., |window| window.scale as f32)
	}

	/// Points at `position` of the frame of the window at `entity`, or
	/// nowhere.
	fn point(&mut self, entity: Option<Entity>, position: Vec2) {
		let position = match entity {
			Some(entity) => position / self.scale_of(entity),
			None => position,
		};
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
		let window = self.window_at(entity)?.surface.clone();
		let (_, layers) = self.state.layers(&window);
		let pointed = position.floor().as_ivec2();
		layers
			.into_iter()
			.rev()
			.find(|layer| {
				let place = pointed.saturating_sub(layer.origin);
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
		let Some(button) = InputCode::of_button(button) else {
			return;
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

	/// Turns the wheel over the window at `entity`, which the protocol counts
	/// toward the bottom and the right.
	fn scroll(&mut self, entity: Entity, unit: MouseScrollUnit, delta: Vec2) {
		let (source, scale) = match unit {
			MouseScrollUnit::Line => (AxisSource::Wheel, Self::LINE),
			MouseScrollUnit::Pixel => (
				AxisSource::Continuous,
				1. / f64::from(self.scale_of(entity)),
			),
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

#[cfg(test)]
mod test {
	use super::*;
	use crate::wayland::test::test_client::TestClient;
	use std::os::unix::net::UnixListener;

	/// The protocol's code panicking on what a client says is an error of
	/// that client's display, which is let go of as any is.
	#[beet::test]
	fn outlives_a_panic() {
		let directory = TempDir::new().unwrap();
		let path = std::path::PathBuf::from(directory.join("wayland-0"));
		let listener = UnixListener::bind(&path).unwrap();
		let (_client, _exited) = TestClient::connect(path, "red", [255; 4]);
		let mut display = ClientDisplay::new("us").unwrap();
		// it holds none of what its first commit looks for
		display
			.display
			.handle()
			.insert_client(listener.accept().unwrap().0, Arc::new(()))
			.unwrap();
		let started = Instant::now();
		let err = loop {
			display.flush();
			if let Err(err) = display.dispatch() {
				break err;
			}
			(started.elapsed() < Duration::from_secs(10)).xpect_true();
			std::thread::sleep(Duration::from_millis(1));
		};
		err.to_string().xpect_contains("panic");
		drop(display);
	}
}
