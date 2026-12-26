//! [`KeyFinder`], which key of a client's keymap types what a user typed.
use beet::exports::bevy::input::keyboard::Key;
use beet::exports::bevy::input::keyboard::KeyCode;
use beet::prelude::*;
use smithay::input::keyboard::Keycode;
use smithay::input::keyboard::ModifiersState;
use smithay::input::keyboard::XkbConfig;
use smithay::input::keyboard::xkb;

/// Finds the key of a keymap a user's key is, by the character it means to
/// them where it means one and by where it sits where it does not, so a user
/// whose layout is another still types what they mean or nothing.
#[derive(Debug)]
pub(super) struct KeyFinder {
	/// Every key each character is on, and what is held to type it.
	characters: HashMap<char, Vec<FoundKey>>,
}

/// A key of a client's keymap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct FoundKey {
	/// Its code in the keymap.
	pub code: Keycode,
	/// What is held as it types what is meant.
	pub levels: HeldLevels,
	/// Whether it is found by the character it types.
	pub is_typed: bool,
}

/// What picks which of its characters a key types.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct HeldLevels {
	pub shift: bool,
	/// The right alt, where the layout has a third level.
	pub alt_gr: bool,
	/// Caps lock, which is on rather than held.
	pub caps_lock: bool,
}

impl From<ModifiersState> for HeldLevels {
	fn from(state: ModifiersState) -> Self {
		Self {
			shift: state.shift,
			alt_gr: state.iso_level3_shift,
			caps_lock: state.caps_lock,
		}
	}
}

impl HeldLevels {
	/// Every way of holding them, the fewest first.
	fn all() -> impl Iterator<Item = Self> {
		(0..8).map(|bits| Self {
			shift: bits & 1 != 0,
			alt_gr: bits & 2 != 0,
			caps_lock: bits & 4 != 0,
		})
	}

	/// How many keys go up or down between holding these and `other`.
	fn changes(&self, other: &Self) -> usize {
		usize::from(self.shift != other.shift)
			+ usize::from(self.alt_gr != other.alt_gr)
	}

	/// The state of `keymap` as these are held.
	fn state(&self, keymap: &xkb::Keymap) -> xkb::State {
		let mut state = xkb::State::new(keymap);
		for (key_code, is_held, stays_down) in [
			(KeyCode::CapsLock, self.caps_lock, false),
			(KeyCode::AltRight, self.alt_gr, true),
			(KeyCode::ShiftLeft, self.shift, true),
		] {
			let Some(code) = KeyFinder::physical(key_code).filter(|_| is_held)
			else {
				continue;
			};
			state.update_key(code, xkb::KeyDirection::Down);
			if !stays_down {
				state.update_key(code, xkb::KeyDirection::Up);
			}
		}
		state
	}
}

impl KeyFinder {
	/// What the codes of a keymap add to the kernel's.
	const EVDEV_OFFSET: u32 = 8;

	/// The keymap a client of `layout` is given.
	pub fn config(layout: &str) -> XkbConfig<'_> {
		XkbConfig {
			layout,
			..default()
		}
	}

	/// The keys of `keymap`, by pressing each.
	pub fn new(keymap: &xkb::Keymap) -> Self {
		let mut characters = HashMap::<char, Vec<FoundKey>>::default();
		for levels in HeldLevels::all() {
			let state = levels.state(keymap);
			keymap.key_for_each(|_, code| {
				if let Some(character) = state
					.key_get_one_sym(code)
					.key_char()
					.filter(|character| !character.is_control())
				{
					characters.entry(character).or_default().push(FoundKey {
						code,
						levels,
						is_typed: true,
					});
				}
			});
		}
		Self { characters }
	}

	/// The key `input` is as `held` are, the one asking least to be changed
	/// where several type what it means, then the one where the user's sits.
	/// `None` where the keymap has none, ie for a character its layout lacks,
	/// whose key would type some other.
	pub fn find(&self, input: &KeyInput, held: HeldLevels) -> Option<FoundKey> {
		let typed = input.text.as_deref().filter(|text| {
			text.chars().count() == 1 && !text.contains(char::is_control)
		});
		let meant = match &input.logical_key {
			Key::Character(character) => typed.or(Some(character.as_str())),
			_ => typed,
		}
		.and_then(|text| text.chars().next());
		let physical = Self::physical(input.key_code);
		match meant {
			Some(character) => self
				.characters
				.get(&character)?
				.iter()
				.filter(|found| found.levels.caps_lock == held.caps_lock)
				.min_by_key(|found| {
					(
						Self::is_on_keypad(found.code)
							!= physical.is_some_and(Self::is_on_keypad),
						found.levels.changes(&held),
						Some(found.code) != physical,
						found.code.raw(),
					)
				})
				.copied(),
			None => physical.map(|code| FoundKey {
				code,
				levels: held,
				is_typed: false,
			}),
		}
	}

	/// Whether `code` is of the keypad, whose keys a program may tell from
	/// those typing the same.
	fn is_on_keypad(code: Keycode) -> bool {
		matches!(
			code.raw().saturating_sub(Self::EVDEV_OFFSET),
			55 | 71..=83 | 96 | 98 | 117 | 121
		)
	}

	/// Whether `key_code` types nothing, only changing what others do.
	pub fn is_modifier(key_code: KeyCode) -> bool {
		matches!(
			key_code,
			KeyCode::ShiftLeft
				| KeyCode::ShiftRight
				| KeyCode::ControlLeft
				| KeyCode::ControlRight
				| KeyCode::AltLeft
				| KeyCode::AltRight
				| KeyCode::SuperLeft
				| KeyCode::SuperRight
				| KeyCode::CapsLock
		)
	}

	/// The key where `key_code` sits on a keyboard, numbered as the kernel
	/// does (`linux/input-event-codes.h`).
	pub fn physical(key_code: KeyCode) -> Option<Keycode> {
		let code: u32 = match key_code {
			KeyCode::Escape => 1,
			KeyCode::Digit1 => 2,
			KeyCode::Digit2 => 3,
			KeyCode::Digit3 => 4,
			KeyCode::Digit4 => 5,
			KeyCode::Digit5 => 6,
			KeyCode::Digit6 => 7,
			KeyCode::Digit7 => 8,
			KeyCode::Digit8 => 9,
			KeyCode::Digit9 => 10,
			KeyCode::Digit0 => 11,
			KeyCode::Minus => 12,
			KeyCode::Equal => 13,
			KeyCode::Backspace => 14,
			KeyCode::Tab => 15,
			KeyCode::KeyQ => 16,
			KeyCode::KeyW => 17,
			KeyCode::KeyE => 18,
			KeyCode::KeyR => 19,
			KeyCode::KeyT => 20,
			KeyCode::KeyY => 21,
			KeyCode::KeyU => 22,
			KeyCode::KeyI => 23,
			KeyCode::KeyO => 24,
			KeyCode::KeyP => 25,
			KeyCode::BracketLeft => 26,
			KeyCode::BracketRight => 27,
			KeyCode::Enter => 28,
			KeyCode::ControlLeft => 29,
			KeyCode::KeyA => 30,
			KeyCode::KeyS => 31,
			KeyCode::KeyD => 32,
			KeyCode::KeyF => 33,
			KeyCode::KeyG => 34,
			KeyCode::KeyH => 35,
			KeyCode::KeyJ => 36,
			KeyCode::KeyK => 37,
			KeyCode::KeyL => 38,
			KeyCode::Semicolon => 39,
			KeyCode::Quote => 40,
			KeyCode::Backquote => 41,
			KeyCode::ShiftLeft => 42,
			KeyCode::Backslash => 43,
			KeyCode::KeyZ => 44,
			KeyCode::KeyX => 45,
			KeyCode::KeyC => 46,
			KeyCode::KeyV => 47,
			KeyCode::KeyB => 48,
			KeyCode::KeyN => 49,
			KeyCode::KeyM => 50,
			KeyCode::Comma => 51,
			KeyCode::Period => 52,
			KeyCode::Slash => 53,
			KeyCode::ShiftRight => 54,
			KeyCode::NumpadMultiply => 55,
			KeyCode::AltLeft => 56,
			KeyCode::Space => 57,
			KeyCode::CapsLock => 58,
			KeyCode::F1 => 59,
			KeyCode::F2 => 60,
			KeyCode::F3 => 61,
			KeyCode::F4 => 62,
			KeyCode::F5 => 63,
			KeyCode::F6 => 64,
			KeyCode::F7 => 65,
			KeyCode::F8 => 66,
			KeyCode::F9 => 67,
			KeyCode::F10 => 68,
			KeyCode::NumLock => 69,
			KeyCode::ScrollLock => 70,
			KeyCode::Numpad7 => 71,
			KeyCode::Numpad8 => 72,
			KeyCode::Numpad9 => 73,
			KeyCode::NumpadSubtract => 74,
			KeyCode::Numpad4 => 75,
			KeyCode::Numpad5 => 76,
			KeyCode::Numpad6 => 77,
			KeyCode::NumpadAdd => 78,
			KeyCode::Numpad1 => 79,
			KeyCode::Numpad2 => 80,
			KeyCode::Numpad3 => 81,
			KeyCode::Numpad0 => 82,
			KeyCode::NumpadDecimal => 83,
			KeyCode::IntlBackslash => 86,
			KeyCode::F11 => 87,
			KeyCode::F12 => 88,
			KeyCode::IntlRo => 89,
			KeyCode::Convert => 92,
			KeyCode::KanaMode => 93,
			KeyCode::NonConvert => 94,
			KeyCode::NumpadEnter => 96,
			KeyCode::ControlRight => 97,
			KeyCode::NumpadDivide => 98,
			KeyCode::PrintScreen => 99,
			KeyCode::AltRight => 100,
			KeyCode::Home => 102,
			KeyCode::ArrowUp => 103,
			KeyCode::PageUp => 104,
			KeyCode::ArrowLeft => 105,
			KeyCode::ArrowRight => 106,
			KeyCode::End => 107,
			KeyCode::ArrowDown => 108,
			KeyCode::PageDown => 109,
			KeyCode::Insert => 110,
			KeyCode::Delete => 111,
			KeyCode::NumpadEqual => 117,
			KeyCode::Pause => 119,
			KeyCode::NumpadComma => 121,
			KeyCode::IntlYen => 124,
			KeyCode::SuperLeft => 125,
			KeyCode::SuperRight => 126,
			KeyCode::ContextMenu => 127,
			KeyCode::Undo => 131,
			KeyCode::Copy => 133,
			KeyCode::Paste => 135,
			KeyCode::Find => 136,
			KeyCode::Cut => 137,
			_ => return None,
		};
		Keycode::new(code + Self::EVDEV_OFFSET).xsome()
	}
}

#[cfg(test)]
mod test {
	use super::super::ClientDisplay;
	use super::*;
	use beet::exports::bevy::input::ButtonState;

	fn typed(key_code: KeyCode, text: &str) -> KeyInput {
		KeyInput {
			key_code,
			logical_key: Key::Character(text.into()),
			text: Some(text.into()),
			state: ButtonState::Pressed,
			repeat: false,
			modifiers: Modifiers::empty(),
		}
	}

	/// The keys of `layout`.
	fn finder(layout: &str) -> KeyFinder {
		let config = KeyFinder::config(layout);
		xkb::Keymap::new_from_names(
			&xkb::Context::new(xkb::CONTEXT_NO_FLAGS),
			config.rules,
			config.model,
			config.layout,
			config.variant,
			config.options,
			xkb::KEYMAP_COMPILE_NO_FLAGS,
		)
		.unwrap()
		.xmap(|keymap| KeyFinder::new(&keymap))
	}

	const NONE: HeldLevels = HeldLevels {
		shift: false,
		alt_gr: false,
		caps_lock: false,
	};
	const SHIFT: HeldLevels = HeldLevels {
		shift: true,
		..NONE
	};
	const ALT_GR: HeldLevels = HeldLevels {
		alt_gr: true,
		..NONE
	};
	const CAPS_LOCK: HeldLevels = HeldLevels {
		caps_lock: true,
		..NONE
	};

	/// The key typing `text` pressed as `key_code` while `held` are.
	fn find(
		keys: &KeyFinder,
		key_code: KeyCode,
		text: &str,
		held: HeldLevels,
	) -> (KeyCode, HeldLevels) {
		let found = keys.find(&typed(key_code, text), held).unwrap();
		[
			KeyCode::KeyA,
			KeyCode::KeyC,
			KeyCode::KeyQ,
			KeyCode::Digit1,
			KeyCode::Digit2,
			KeyCode::Digit7,
			KeyCode::NumpadDivide,
			KeyCode::Space,
			KeyCode::Enter,
		]
		.into_iter()
		.find(|key_code| KeyFinder::physical(*key_code) == Some(found.code))
		.unwrap()
		.xmap(|key_code| (key_code, found.levels))
	}

	/// The key is the one that types what the user's own layout did, with
	/// what is held as it does.
	#[beet::test]
	fn finds_what_a_user_means() {
		let us = finder("us");
		find(&us, KeyCode::KeyA, "a", NONE).xpect_eq((KeyCode::KeyA, NONE));
		// `a` on a french keyboard, where a us one has `q`
		find(&us, KeyCode::KeyQ, "a", NONE).xpect_eq((KeyCode::KeyA, NONE));
		find(&us, KeyCode::Digit1, "!", SHIFT)
			.xpect_eq((KeyCode::Digit1, SHIFT));
		// `1` on that french keyboard is shifted, and here is not
		find(&us, KeyCode::Digit1, "1", SHIFT)
			.xpect_eq((KeyCode::Digit1, NONE));
		// `/` on a german one is its shifted `7`, and the other way about
		find(&finder("de"), KeyCode::Slash, "/", NONE)
			.xpect_eq((KeyCode::Digit7, SHIFT));
		find(&us, KeyCode::NumpadDivide, "/", NONE)
			.xpect_eq((KeyCode::NumpadDivide, NONE));
		// what is held is kept where the key types the same with it
		find(&us, KeyCode::Space, " ", SHIFT).xpect_eq((KeyCode::Space, SHIFT));
	}

	/// The third level of a layout is typed by its right alt.
	#[beet::test]
	fn finds_the_third_level() {
		let german = finder("de");
		find(&german, KeyCode::KeyQ, "@", ALT_GR)
			.xpect_eq((KeyCode::KeyQ, ALT_GR));
		find(&german, KeyCode::Digit2, "@", SHIFT)
			.xpect_eq((KeyCode::KeyQ, ALT_GR));
		// a us layout has none, so its right alt is never told of as one
		find(&finder("us"), KeyCode::KeyQ, "@", NONE)
			.xpect_eq((KeyCode::Digit2, SHIFT));
	}

	/// Caps lock types a capital by itself.
	#[beet::test]
	fn types_through_caps_lock() {
		let us = finder("us");
		find(&us, KeyCode::KeyA, "A", CAPS_LOCK)
			.xpect_eq((KeyCode::KeyA, CAPS_LOCK));
		find(&us, KeyCode::KeyA, "a", CAPS_LOCK).xpect_eq((
			KeyCode::KeyA,
			HeldLevels {
				shift: true,
				..CAPS_LOCK
			},
		));
	}

	/// A character the layout lacks is no key, rather than whatever its key
	/// types there, and a shortcut's control code is the letter pressed.
	#[beet::test]
	fn types_no_other_character() {
		let us = finder("us");
		us.find(&typed(KeyCode::Digit2, "é"), NONE).xpect_none();
		find(&finder("fr"), KeyCode::Digit2, "é", NONE)
			.xpect_eq((KeyCode::Digit2, NONE));
		us.find(
			&KeyInput {
				text: Some("\u{3}".into()),
				..typed(KeyCode::KeyC, "c")
			},
			NONE,
		)
		.unwrap()
		.code
		.xpect_eq(KeyFinder::physical(KeyCode::KeyC).unwrap());
		// and enter is where it sits, held or not
		us.find(
			&KeyInput {
				logical_key: Key::Enter,
				text: Some("\r".into()),
				..typed(KeyCode::Enter, "")
			},
			SHIFT,
		)
		.unwrap()
		.xpect_eq(FoundKey {
			code: KeyFinder::physical(KeyCode::Enter).unwrap(),
			levels: SHIFT,
			is_typed: false,
		});
	}

	/// A layout the machine lacks is an error, never another layout.
	#[beet::test]
	fn refuses_an_unknown_layout() {
		ClientDisplay::new("nowhere").is_err().xpect_true();
	}
}
