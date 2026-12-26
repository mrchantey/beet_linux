//! [`KeyFinder`], which key of a client's keymap types what a user typed.
use beet::exports::bevy::input::keyboard::Key;
use beet::exports::bevy::input::keyboard::KeyCode;
use beet::prelude::*;
use smithay::input::keyboard::Keycode;
use smithay::input::keyboard::XkbConfig;
use smithay::input::keyboard::xkb;

/// Finds the key of a keymap a user's key is, by the character it means to
/// them where it means one and by where it sits where it does not, so a user
/// whose layout is another still types what they mean or nothing.
#[derive(Debug)]
pub(super) struct KeyFinder {
	/// The key each character is on, the plain level before the shifted.
	characters: HashMap<char, FoundKey>,
}

/// A key of a client's keymap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct FoundKey {
	/// Its code in the keymap.
	pub code: Keycode,
	/// Whether shift is held to type it.
	pub shifted: bool,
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

	/// The keys of `layout`, ie `us` or `de`.
	///
	/// # Errors
	/// Errors where the machine has no such layout.
	pub fn new(layout: &str) -> Result<Self> {
		let config = Self::config(layout);
		let keymap = xkb::Keymap::new_from_names(
			&xkb::Context::new(xkb::CONTEXT_NO_FLAGS),
			config.rules,
			config.model,
			config.layout,
			config.variant,
			config.options,
			xkb::KEYMAP_COMPILE_NO_FLAGS,
		)
		.ok_or_else(|| bevyhow!("no keyboard layout `{layout}`"))?;
		let mut characters = HashMap::default();
		for shifted in [false, true] {
			keymap.key_for_each(|keymap, code| {
				if let [symbol] =
					keymap.key_get_syms_by_level(code, 0, u32::from(shifted))
					&& let Some(character) = symbol
						.key_char()
						.filter(|character| !character.is_control())
				{
					characters
						.entry(character)
						.or_insert(FoundKey { code, shifted });
				}
			});
		}
		Self { characters }.xok()
	}

	/// The key `input` is. `None` where the keymap has none, ie for a
	/// character its layout lacks, whose key would type some other.
	pub fn find(&self, input: &KeyInput) -> Option<FoundKey> {
		let typed = input.text.as_deref().filter(|text| {
			text.chars().count() == 1 && !text.contains(char::is_control)
		});
		let meant = match &input.logical_key {
			Key::Character(character) => typed.or(Some(character.as_str())),
			_ => typed,
		}
		.and_then(|text| text.chars().next());
		match meant {
			Some(character) => self.characters.get(&character).copied(),
			None => Self::physical(input.key_code).map(|code| FoundKey {
				code,
				shifted: false,
			}),
		}
	}

	/// The key that types nothing but the modifier `modifier`.
	pub fn modifier(modifier: Modifiers) -> Option<Keycode> {
		match modifier {
			Modifiers::CTRL => KeyCode::ControlLeft,
			Modifiers::SHIFT => KeyCode::ShiftLeft,
			Modifiers::ALT => KeyCode::AltLeft,
			_ => return None,
		}
		.xmap(Self::physical)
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

	/// The key is the one that types what the user's own layout did.
	#[beet::test]
	fn finds_what_a_user_means() {
		let keys = KeyFinder::new("us").unwrap();
		let key = |key_code| KeyFinder::physical(key_code).unwrap();
		keys.find(&typed(KeyCode::KeyA, "a"))
			.unwrap()
			.xpect_eq(FoundKey {
				code: key(KeyCode::KeyA),
				shifted: false,
			});
		// `a` on a french keyboard, where a us one has `q`
		keys.find(&typed(KeyCode::KeyQ, "a"))
			.unwrap()
			.code
			.xpect_eq(key(KeyCode::KeyA));
		keys.find(&typed(KeyCode::Digit1, "!"))
			.unwrap()
			.xpect_eq(FoundKey {
				code: key(KeyCode::Digit1),
				shifted: true,
			});
		keys.find(&KeyInput {
			logical_key: Key::Enter,
			text: Some("\r".into()),
			..typed(KeyCode::Enter, "")
		})
		.unwrap()
		.code
		.xpect_eq(key(KeyCode::Enter));
	}

	/// A character the layout lacks is no key, rather than whatever its key
	/// types there, and a shortcut's control code is the letter pressed.
	#[beet::test]
	fn types_no_other_character() {
		let keys = KeyFinder::new("us").unwrap();
		keys.find(&typed(KeyCode::Digit2, "é")).xpect_none();
		KeyFinder::new("fr")
			.unwrap()
			.find(&typed(KeyCode::Digit2, "é"))
			.unwrap()
			.code
			.xpect_eq(KeyFinder::physical(KeyCode::Digit2).unwrap());
		keys.find(&KeyInput {
			text: Some("\u{3}".into()),
			..typed(KeyCode::KeyC, "c")
		})
		.unwrap()
		.code
		.xpect_eq(KeyFinder::physical(KeyCode::KeyC).unwrap());
	}

	/// A layout the machine lacks is an error, never another layout.
	#[beet::test]
	fn refuses_an_unknown_layout() { KeyFinder::new("nowhere").xpect_err(); }
}
