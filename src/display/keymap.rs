//! What a key means: the kernel's number for it as a [`KeyCode`], and under its
//! seat's layout and modifiers the [`Key`] it is and the text it types.
use beet::exports::bevy::input::keyboard::Key;
use beet::exports::bevy::input::keyboard::KeyCode;
use beet::exports::bevy::input::keyboard::NativeKey;
use beet::exports::bevy::input::keyboard::NativeKeyCode;
use beet::prelude::*;
use xkbcommon::xkb;
use xkbcommon::xkb::Keysym;

/// A keyboard's layout and the modifiers now held on it.
pub(super) struct Keymap(xkb::State);

/// What a key pressed or released is.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct MappedKey {
	/// Where the key is, whatever its layout.
	pub key_code: KeyCode,
	/// What it is under the layout and modifiers.
	pub logical_key: Key,
	/// What a press of it types.
	pub text: Option<SmolStr>,
	/// Whether it repeats while held, as a modifier does not.
	pub repeats: bool,
	/// The virtual terminal it asks for, ie `2` for ctrl+alt+F2.
	pub terminal: Option<i32>,
}

impl Keymap {
	/// What xkb adds to the kernel's number for a key.
	const XKB_OFFSET: u32 = 8;

	/// The keymap of `layouts`, ie `de,us`, or of the environment and then `us`
	/// where empty.
	///
	/// ## Errors
	/// Errors where the machine holds no such layout.
	pub fn new(layouts: &str) -> Result<Self> {
		let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
		let keymap = xkb::Keymap::new_from_names(
			&context,
			"",
			"",
			layouts,
			"",
			None,
			xkb::KEYMAP_COMPILE_NO_FLAGS,
		)
		.ok_or_else(|| {
			bevyhow!(
				"no keyboard layout `{layouts}`: its rules are \
				 xkeyboard-config's, under `/usr/share/X11/xkb`"
			)
		})?;
		Self(xkb::State::new(&keymap)).xok()
	}

	/// The key numbered `code` going down or up, which any modifier it is then
	/// changes for the keys after it.
	pub fn key(&mut self, code: u32, pressed: bool) -> MappedKey {
		let key = xkb::Keycode::new(code + Self::XKB_OFFSET);
		let symbol = self.0.key_get_one_sym(key);
		let typed = self.0.key_get_utf8(key);
		let mapped = MappedKey {
			key_code: Self::key_code(code),
			logical_key: Self::logical_key(symbol, code),
			// a control combination gives a control character, which types nothing
			text: (!typed.is_empty() && !typed.contains(char::is_control))
				.then(|| typed.into()),
			repeats: self.0.get_keymap().key_repeats(key),
			terminal: Self::terminal(symbol),
		};
		self.0.update_key(key, match pressed {
			true => xkb::KeyDirection::Down,
			false => xkb::KeyDirection::Up,
		});
		mapped
	}

	fn terminal(symbol: Keysym) -> Option<i32> {
		let first = Keysym::XF86_Switch_VT_1.raw();
		(first..first + 12)
			.contains(&symbol.raw())
			.then(|| (symbol.raw() - first) as i32 + 1)
	}

	/// The key `symbol` names, else the text it types with no modifier but the
	/// layout's own.
	fn logical_key(symbol: Keysym, code: u32) -> Key {
		match symbol {
			Keysym::Return | Keysym::KP_Enter => Key::Enter,
			Keysym::Tab | Keysym::KP_Tab | Keysym::ISO_Left_Tab => Key::Tab,
			Keysym::space | Keysym::KP_Space => Key::Space,
			Keysym::BackSpace => Key::Backspace,
			Keysym::Delete | Keysym::KP_Delete => Key::Delete,
			Keysym::Insert | Keysym::KP_Insert => Key::Insert,
			Keysym::Escape => Key::Escape,
			Keysym::Home | Keysym::KP_Home => Key::Home,
			Keysym::End | Keysym::KP_End => Key::End,
			Keysym::Prior | Keysym::KP_Prior => Key::PageUp,
			Keysym::Next | Keysym::KP_Next => Key::PageDown,
			Keysym::Up | Keysym::KP_Up => Key::ArrowUp,
			Keysym::Down | Keysym::KP_Down => Key::ArrowDown,
			Keysym::Left | Keysym::KP_Left => Key::ArrowLeft,
			Keysym::Right | Keysym::KP_Right => Key::ArrowRight,
			Keysym::Shift_L | Keysym::Shift_R => Key::Shift,
			Keysym::Control_L | Keysym::Control_R => Key::Control,
			Keysym::Alt_L | Keysym::Alt_R => Key::Alt,
			Keysym::Meta_L | Keysym::Meta_R => Key::Meta,
			Keysym::Super_L | Keysym::Super_R => Key::Super,
			Keysym::Hyper_L | Keysym::Hyper_R => Key::Hyper,
			Keysym::ISO_Level3_Shift | Keysym::Mode_switch => Key::AltGraph,
			Keysym::Caps_Lock => Key::CapsLock,
			Keysym::Num_Lock => Key::NumLock,
			Keysym::Scroll_Lock => Key::ScrollLock,
			Keysym::Multi_key => Key::Compose,
			Keysym::Menu => Key::ContextMenu,
			Keysym::Print => Key::PrintScreen,
			Keysym::Pause => Key::Pause,
			Keysym::Help => Key::Help,
			Keysym::F1 => Key::F1,
			Keysym::F2 => Key::F2,
			Keysym::F3 => Key::F3,
			Keysym::F4 => Key::F4,
			Keysym::F5 => Key::F5,
			Keysym::F6 => Key::F6,
			Keysym::F7 => Key::F7,
			Keysym::F8 => Key::F8,
			Keysym::F9 => Key::F9,
			Keysym::F10 => Key::F10,
			Keysym::F11 => Key::F11,
			Keysym::F12 => Key::F12,
			Keysym::XF86_AudioRaiseVolume => Key::AudioVolumeUp,
			Keysym::XF86_AudioLowerVolume => Key::AudioVolumeDown,
			Keysym::XF86_AudioMute => Key::AudioVolumeMute,
			Keysym::XF86_AudioPlay => Key::MediaPlayPause,
			Keysym::XF86_AudioStop => Key::MediaStop,
			Keysym::XF86_AudioNext => Key::MediaTrackNext,
			Keysym::XF86_AudioPrev => Key::MediaTrackPrevious,
			Keysym::XF86_MonBrightnessUp => Key::BrightnessUp,
			Keysym::XF86_MonBrightnessDown => Key::BrightnessDown,
			Keysym::XF86_Back => Key::BrowserBack,
			Keysym::XF86_Forward => Key::BrowserForward,
			_ => match xkb::keysym_to_utf8(symbol).trim_end_matches('\0') {
				typed
					if typed.is_empty() || typed.contains(char::is_control) =>
				{
					Key::Unidentified(NativeKey::Xkb(code))
				}
				typed => Key::Character(typed.into()),
			},
		}
	}

	/// The key the kernel numbers `code` in `input-event-codes.h`.
	fn key_code(code: u32) -> KeyCode {
		match code {
			1 => KeyCode::Escape,
			2 => KeyCode::Digit1,
			3 => KeyCode::Digit2,
			4 => KeyCode::Digit3,
			5 => KeyCode::Digit4,
			6 => KeyCode::Digit5,
			7 => KeyCode::Digit6,
			8 => KeyCode::Digit7,
			9 => KeyCode::Digit8,
			10 => KeyCode::Digit9,
			11 => KeyCode::Digit0,
			12 => KeyCode::Minus,
			13 => KeyCode::Equal,
			14 => KeyCode::Backspace,
			15 => KeyCode::Tab,
			16 => KeyCode::KeyQ,
			17 => KeyCode::KeyW,
			18 => KeyCode::KeyE,
			19 => KeyCode::KeyR,
			20 => KeyCode::KeyT,
			21 => KeyCode::KeyY,
			22 => KeyCode::KeyU,
			23 => KeyCode::KeyI,
			24 => KeyCode::KeyO,
			25 => KeyCode::KeyP,
			26 => KeyCode::BracketLeft,
			27 => KeyCode::BracketRight,
			28 => KeyCode::Enter,
			29 => KeyCode::ControlLeft,
			30 => KeyCode::KeyA,
			31 => KeyCode::KeyS,
			32 => KeyCode::KeyD,
			33 => KeyCode::KeyF,
			34 => KeyCode::KeyG,
			35 => KeyCode::KeyH,
			36 => KeyCode::KeyJ,
			37 => KeyCode::KeyK,
			38 => KeyCode::KeyL,
			39 => KeyCode::Semicolon,
			40 => KeyCode::Quote,
			41 => KeyCode::Backquote,
			42 => KeyCode::ShiftLeft,
			43 => KeyCode::Backslash,
			44 => KeyCode::KeyZ,
			45 => KeyCode::KeyX,
			46 => KeyCode::KeyC,
			47 => KeyCode::KeyV,
			48 => KeyCode::KeyB,
			49 => KeyCode::KeyN,
			50 => KeyCode::KeyM,
			51 => KeyCode::Comma,
			52 => KeyCode::Period,
			53 => KeyCode::Slash,
			54 => KeyCode::ShiftRight,
			55 => KeyCode::NumpadMultiply,
			56 => KeyCode::AltLeft,
			57 => KeyCode::Space,
			58 => KeyCode::CapsLock,
			59 => KeyCode::F1,
			60 => KeyCode::F2,
			61 => KeyCode::F3,
			62 => KeyCode::F4,
			63 => KeyCode::F5,
			64 => KeyCode::F6,
			65 => KeyCode::F7,
			66 => KeyCode::F8,
			67 => KeyCode::F9,
			68 => KeyCode::F10,
			69 => KeyCode::NumLock,
			70 => KeyCode::ScrollLock,
			71 => KeyCode::Numpad7,
			72 => KeyCode::Numpad8,
			73 => KeyCode::Numpad9,
			74 => KeyCode::NumpadSubtract,
			75 => KeyCode::Numpad4,
			76 => KeyCode::Numpad5,
			77 => KeyCode::Numpad6,
			78 => KeyCode::NumpadAdd,
			79 => KeyCode::Numpad1,
			80 => KeyCode::Numpad2,
			81 => KeyCode::Numpad3,
			82 => KeyCode::Numpad0,
			83 => KeyCode::NumpadDecimal,
			86 => KeyCode::IntlBackslash,
			87 => KeyCode::F11,
			88 => KeyCode::F12,
			89 => KeyCode::IntlRo,
			92 => KeyCode::Convert,
			93 => KeyCode::KanaMode,
			94 => KeyCode::NonConvert,
			96 => KeyCode::NumpadEnter,
			97 => KeyCode::ControlRight,
			98 => KeyCode::NumpadDivide,
			99 => KeyCode::PrintScreen,
			100 => KeyCode::AltRight,
			102 => KeyCode::Home,
			103 => KeyCode::ArrowUp,
			104 => KeyCode::PageUp,
			105 => KeyCode::ArrowLeft,
			106 => KeyCode::ArrowRight,
			107 => KeyCode::End,
			108 => KeyCode::ArrowDown,
			109 => KeyCode::PageDown,
			110 => KeyCode::Insert,
			111 => KeyCode::Delete,
			113 => KeyCode::AudioVolumeMute,
			114 => KeyCode::AudioVolumeDown,
			115 => KeyCode::AudioVolumeUp,
			116 => KeyCode::Power,
			117 => KeyCode::NumpadEqual,
			119 => KeyCode::Pause,
			121 => KeyCode::NumpadComma,
			122 => KeyCode::Lang1,
			123 => KeyCode::Lang2,
			124 => KeyCode::IntlYen,
			125 => KeyCode::SuperLeft,
			126 => KeyCode::SuperRight,
			127 => KeyCode::ContextMenu,
			142 => KeyCode::Sleep,
			158 => KeyCode::BrowserBack,
			159 => KeyCode::BrowserForward,
			163 => KeyCode::MediaTrackNext,
			164 => KeyCode::MediaPlayPause,
			165 => KeyCode::MediaTrackPrevious,
			166 => KeyCode::MediaStop,
			183..=194 => [
				KeyCode::F13,
				KeyCode::F14,
				KeyCode::F15,
				KeyCode::F16,
				KeyCode::F17,
				KeyCode::F18,
				KeyCode::F19,
				KeyCode::F20,
				KeyCode::F21,
				KeyCode::F22,
				KeyCode::F23,
				KeyCode::F24,
			][code as usize - 183],
			_ => KeyCode::Unidentified(NativeKeyCode::Xkb(code)),
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// The kernel's numbers for a few keys.
	const LEFT_CTRL: u32 = 29;
	const LEFT_SHIFT: u32 = 42;
	const LEFT_ALT: u32 = 56;
	const KEY_Y: u32 = 21;

	#[beet::test]
	fn a_layout_says_what_a_key_is() {
		let mut english = Keymap::new("us").unwrap();
		let mut german = Keymap::new("de").unwrap();
		let key = english.key(KEY_Y, true);
		key.text.xpect_eq(Some("y".into()));
		key.repeats.xpect_true();
		// the same key by its place, another by its layout
		let key = german.key(KEY_Y, true);
		key.key_code.xpect_eq(KeyCode::KeyY);
		key.logical_key.xpect_eq(Key::Character("z".into()));
		Keymap::new("atlantis")
			.err()
			.unwrap()
			.to_string()
			.xpect_contains("no keyboard layout `atlantis`");
	}

	#[beet::test]
	fn modifiers_change_the_keys_after_them() {
		let mut keymap = Keymap::new("us").unwrap();
		let shift = keymap.key(LEFT_SHIFT, true);
		shift.logical_key.xpect_eq(Key::Shift);
		shift.repeats.xpect_false();
		keymap.key(KEY_Y, true).text.xpect_eq(Some("Y".into()));
		keymap.key(KEY_Y, false);
		keymap.key(LEFT_SHIFT, false);
		// a control combination is a key, and types nothing
		keymap.key(LEFT_CTRL, true);
		let key = keymap.key(KEY_Y, true);
		key.logical_key.xpect_eq(Key::Character("y".into()));
		key.text.xpect_none();
	}

	#[beet::test]
	fn asks_for_another_terminal() {
		let mut keymap = Keymap::new("us").unwrap();
		let f2 = 60;
		keymap.key(f2, true).terminal.xpect_none();
		keymap.key(LEFT_CTRL, true);
		keymap.key(LEFT_ALT, true);
		keymap.key(f2, true).terminal.xpect_eq(Some(2));
	}
}
