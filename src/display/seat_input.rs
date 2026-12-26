use super::keymap::*;
use crate::prelude::*;
use beet::exports::bevy::input::ButtonState;
use beet::exports::bevy::input::keyboard::KeyboardInput;
use beet::exports::bevy::input::mouse::MouseButton;
use beet::exports::bevy::input::mouse::MouseButtonInput;
use beet::exports::bevy::input::mouse::MouseScrollUnit;
use beet::exports::bevy::input::mouse::MouseWheel;
use beet::exports::bevy::input::touch::TouchPhase;
use beet::exports::bevy::math::Vec2;
use beet::prelude::*;

/// Bevy's input messages, written for the surface a seat works.
#[derive(SystemParam)]
pub(super) struct InputMessages<'w> {
	keyboard: MessageWriter<'w, KeyboardInput>,
	button: MessageWriter<'w, MouseButtonInput>,
	cursor: MessageWriter<'w, CursorMoved>,
	wheel: MessageWriter<'w, MouseWheel>,
}

/// A seat's keyboards and pointers as one of each: which keys are held, on
/// however many keyboards, the one repeating, and where the pointer is.
pub(super) struct SeatInput {
	keymap: Keymap,
	/// How many keyboards hold each key, by its number.
	held: HashMap<u32, u32>,
	/// The pointer's buttons held.
	buttons: Vec<MouseButton>,
	repeating: Option<RepeatingKey>,
	/// Where the pointer is, in the screen's pixels, `None` until it moves.
	pointer: Option<Vec2>,
}

/// The last key pressed of those that repeat, still held.
struct RepeatingKey {
	code: u32,
	/// When it is next pressed again.
	due: Instant,
}

/// The surface a seat works: what its messages name, and its extent.
#[derive(Debug, Clone, Copy)]
pub(super) struct WorkedSurface {
	pub entity: Entity,
	/// The surface's pixels.
	pub size: Vec2,
	/// Its pixels to the css px, which a mouse's motion is counted in.
	pub scale: f32,
}

impl SeatInput {
	/// How long a key is held before it repeats, and then between repeats.
	const REPEAT_DELAY: Duration = Duration::from_millis(400);
	const REPEAT_INTERVAL: Duration = Duration::from_millis(40);

	/// ## Errors
	/// Errors where the seat's keyboard names no layout this machine holds.
	pub fn new(seat: &Seat) -> Result<Self> {
		Self {
			keymap: Keymap::new(&seat.keyboard)?,
			held: default(),
			buttons: default(),
			repeating: None,
			pointer: None,
		}
		.xok()
	}

	/// Whether a key is held that repeats, so another update is wanted soon.
	pub fn is_repeating(&self) -> bool { self.repeating.is_some() }

	/// Writes `event` as the messages it is to `surface`, answering the virtual
	/// terminal it asks for.
	pub fn write(
		&mut self,
		event: SeatEvent,
		surface: WorkedSurface,
		now: Instant,
		messages: &mut InputMessages,
	) -> Option<i32> {
		match event {
			SeatEvent::Key { code, pressed } => {
				return self.key(code, pressed, surface.entity, now, messages);
			}
			SeatEvent::PointerMoved(delta) => {
				let from = self.pointer.unwrap_or(surface.size / 2.);
				self.point(from + delta * surface.scale, surface, messages);
			}
			SeatEvent::PointerAt(part) => {
				self.point(part * surface.size, surface, messages);
			}
			SeatEvent::Button { code, pressed } => {
				let button = Self::button(code);
				match pressed {
					true => self.buttons.push(button),
					false => self.buttons.retain(|held| *held != button),
				}
				messages.button.write(MouseButtonInput {
					button,
					state: Self::state(pressed),
					window: surface.entity,
				});
			}
			SeatEvent::Wheel(unit, delta) => {
				let delta = match unit {
					MouseScrollUnit::Line => delta,
					MouseScrollUnit::Pixel => delta * surface.scale,
				};
				messages.wheel.write(MouseWheel {
					unit,
					x: delta.x,
					y: delta.y,
					window: surface.entity,
					phase: TouchPhase::Moved,
				});
			}
			SeatEvent::Held | SeatEvent::Away | SeatEvent::ScreensChanged => {}
		}
		None
	}

	/// Presses the key held again where it is due.
	pub fn repeat(
		&mut self,
		window: Entity,
		now: Instant,
		messages: &mut InputMessages,
	) {
		let Some(repeating) =
			self.repeating.as_mut().filter(|key| key.due <= now)
		else {
			return;
		};
		repeating.due = now + Self::REPEAT_INTERVAL;
		// already down, so pressing it again changes no modifier
		let mapped = self.keymap.key(repeating.code, true);
		messages.keyboard.write(KeyboardInput {
			key_code: mapped.key_code,
			logical_key: mapped.logical_key,
			state: ButtonState::Pressed,
			text: mapped.text.map(Into::into),
			repeat: true,
			window,
		});
	}

	/// Lets go of everything held, as a seat given to another session does.
	pub fn release(
		&mut self,
		surface: WorkedSurface,
		now: Instant,
		messages: &mut InputMessages,
	) {
		for (code, _) in core::mem::take(&mut self.held) {
			self.held.insert(code, 1);
			self.key(code, false, surface.entity, now, messages);
		}
		for button in core::mem::take(&mut self.buttons) {
			messages.button.write(MouseButtonInput {
				button,
				state: ButtonState::Released,
				window: surface.entity,
			});
		}
	}

	fn key(
		&mut self,
		code: u32,
		pressed: bool,
		window: Entity,
		now: Instant,
		messages: &mut InputMessages,
	) -> Option<i32> {
		// two keyboards holding one key press it once and release it once
		let holders = self.held.entry(code).or_default();
		let is_change = match pressed {
			true => {
				*holders += 1;
				*holders == 1
			}
			false => {
				let was_last = *holders == 1;
				*holders = holders.saturating_sub(1);
				was_last
			}
		};
		if *holders == 0 {
			self.held.remove(&code);
		}
		if !is_change {
			return None;
		}
		let mapped = self.keymap.key(code, pressed);
		if pressed && mapped.repeats && mapped.terminal.is_none() {
			self.repeating = Some(RepeatingKey {
				code,
				due: now + Self::REPEAT_DELAY,
			});
		} else if self.repeating.as_ref().is_some_and(|key| key.code == code) {
			self.repeating = None;
		}
		messages.keyboard.write(KeyboardInput {
			key_code: mapped.key_code,
			logical_key: mapped.logical_key,
			state: Self::state(pressed),
			text: mapped.text.filter(|_| pressed).map(Into::into),
			repeat: false,
			window,
		});
		mapped.terminal.filter(|_| pressed)
	}

	/// Moves the pointer to `position` in the screen's pixels, kept on it.
	fn point(
		&mut self,
		position: Vec2,
		surface: WorkedSurface,
		messages: &mut InputMessages,
	) {
		let position = position.clamp(Vec2::ZERO, surface.size - Vec2::ONE);
		let from = self.pointer.replace(position);
		messages.cursor.write(CursorMoved {
			window: surface.entity,
			// a surface's messages are in its logical pixels
			position: position / surface.scale,
			delta: from.map(|from| (position - from) / surface.scale),
		});
	}

	fn state(pressed: bool) -> ButtonState {
		match pressed {
			true => ButtonState::Pressed,
			false => ButtonState::Released,
		}
	}

	/// The button the kernel numbers `code` in `input-event-codes.h`.
	fn button(code: u32) -> MouseButton {
		match code {
			0x110 => MouseButton::Left,
			0x111 => MouseButton::Right,
			0x112 => MouseButton::Middle,
			0x113 | 0x116 => MouseButton::Back,
			0x114 | 0x115 => MouseButton::Forward,
			_ => MouseButton::Other(code as u16),
		}
	}
}
