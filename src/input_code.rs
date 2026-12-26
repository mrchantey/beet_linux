//! The kernel's numbers for a keyboard's keys and a pointer's buttons, as
//! `linux/input-event-codes.h` gives them, and bevy's names for each: what a
//! seat's devices say, and what a wayland client is told.
use beet::exports::bevy::input::keyboard::KeyCode;
#[cfg(feature = "display")]
use beet::exports::bevy::input::keyboard::NativeKeyCode;
use beet::exports::bevy::input::mouse::MouseButton;
use beet::prelude::*;

/// The number the kernel gives a key or a button.
pub(crate) struct InputCode;

impl InputCode {
	/// What xkb adds to the kernel's number for a key.
	pub const XKB_OFFSET: u32 = 8;
	/// How long a key is held before it repeats, and then between repeats.
	pub const REPEAT_DELAY: Duration = Duration::from_millis(400);
	pub const REPEAT_INTERVAL: Duration = Duration::from_millis(40);

	/// The key numbered `code`.
	#[cfg(feature = "display")]
	pub fn key_code(code: u32) -> KeyCode {
		Self::KEYS
			.iter()
			.find(|(number, _)| *number == code)
			.map(|(_, key_code)| *key_code)
			.unwrap_or(KeyCode::Unidentified(NativeKeyCode::Xkb(code)))
	}

	/// The number of the key `key_code`, where it has one.
	#[cfg(feature = "wayland")]
	pub fn of_key(key_code: KeyCode) -> Option<u32> {
		Self::KEYS
			.iter()
			.find(|(_, known)| *known == key_code)
			.map(|(number, _)| *number)
	}

	/// The pointer's button numbered `code`.
	#[cfg(feature = "display")]
	pub fn button(code: u32) -> MouseButton {
		Self::BUTTONS
			.iter()
			.find(|(number, _)| *number == code)
			.map(|(_, button)| *button)
			.unwrap_or(MouseButton::Other(code as u16))
	}

	/// The number of `button`, where it has one.
	#[cfg(feature = "wayland")]
	pub fn of_button(button: MouseButton) -> Option<u32> {
		Self::BUTTONS
			.iter()
			.find(|(_, known)| *known == button)
			.map(|(number, _)| *number)
	}

	/// A button of two numbers has the one most pointers send first.
	const BUTTONS: &'static [(u32, MouseButton)] = &[
		(0x110, MouseButton::Left),
		(0x111, MouseButton::Right),
		(0x112, MouseButton::Middle),
		(0x113, MouseButton::Back),
		(0x114, MouseButton::Forward),
		(0x115, MouseButton::Forward),
		(0x116, MouseButton::Back),
	];

	const KEYS: &'static [(u32, KeyCode)] = &[
		(1, KeyCode::Escape),
		(2, KeyCode::Digit1),
		(3, KeyCode::Digit2),
		(4, KeyCode::Digit3),
		(5, KeyCode::Digit4),
		(6, KeyCode::Digit5),
		(7, KeyCode::Digit6),
		(8, KeyCode::Digit7),
		(9, KeyCode::Digit8),
		(10, KeyCode::Digit9),
		(11, KeyCode::Digit0),
		(12, KeyCode::Minus),
		(13, KeyCode::Equal),
		(14, KeyCode::Backspace),
		(15, KeyCode::Tab),
		(16, KeyCode::KeyQ),
		(17, KeyCode::KeyW),
		(18, KeyCode::KeyE),
		(19, KeyCode::KeyR),
		(20, KeyCode::KeyT),
		(21, KeyCode::KeyY),
		(22, KeyCode::KeyU),
		(23, KeyCode::KeyI),
		(24, KeyCode::KeyO),
		(25, KeyCode::KeyP),
		(26, KeyCode::BracketLeft),
		(27, KeyCode::BracketRight),
		(28, KeyCode::Enter),
		(29, KeyCode::ControlLeft),
		(30, KeyCode::KeyA),
		(31, KeyCode::KeyS),
		(32, KeyCode::KeyD),
		(33, KeyCode::KeyF),
		(34, KeyCode::KeyG),
		(35, KeyCode::KeyH),
		(36, KeyCode::KeyJ),
		(37, KeyCode::KeyK),
		(38, KeyCode::KeyL),
		(39, KeyCode::Semicolon),
		(40, KeyCode::Quote),
		(41, KeyCode::Backquote),
		(42, KeyCode::ShiftLeft),
		(43, KeyCode::Backslash),
		(44, KeyCode::KeyZ),
		(45, KeyCode::KeyX),
		(46, KeyCode::KeyC),
		(47, KeyCode::KeyV),
		(48, KeyCode::KeyB),
		(49, KeyCode::KeyN),
		(50, KeyCode::KeyM),
		(51, KeyCode::Comma),
		(52, KeyCode::Period),
		(53, KeyCode::Slash),
		(54, KeyCode::ShiftRight),
		(55, KeyCode::NumpadMultiply),
		(56, KeyCode::AltLeft),
		(57, KeyCode::Space),
		(58, KeyCode::CapsLock),
		(59, KeyCode::F1),
		(60, KeyCode::F2),
		(61, KeyCode::F3),
		(62, KeyCode::F4),
		(63, KeyCode::F5),
		(64, KeyCode::F6),
		(65, KeyCode::F7),
		(66, KeyCode::F8),
		(67, KeyCode::F9),
		(68, KeyCode::F10),
		(69, KeyCode::NumLock),
		(70, KeyCode::ScrollLock),
		(71, KeyCode::Numpad7),
		(72, KeyCode::Numpad8),
		(73, KeyCode::Numpad9),
		(74, KeyCode::NumpadSubtract),
		(75, KeyCode::Numpad4),
		(76, KeyCode::Numpad5),
		(77, KeyCode::Numpad6),
		(78, KeyCode::NumpadAdd),
		(79, KeyCode::Numpad1),
		(80, KeyCode::Numpad2),
		(81, KeyCode::Numpad3),
		(82, KeyCode::Numpad0),
		(83, KeyCode::NumpadDecimal),
		(86, KeyCode::IntlBackslash),
		(87, KeyCode::F11),
		(88, KeyCode::F12),
		(89, KeyCode::IntlRo),
		(92, KeyCode::Convert),
		(93, KeyCode::KanaMode),
		(94, KeyCode::NonConvert),
		(96, KeyCode::NumpadEnter),
		(97, KeyCode::ControlRight),
		(98, KeyCode::NumpadDivide),
		(99, KeyCode::PrintScreen),
		(100, KeyCode::AltRight),
		(102, KeyCode::Home),
		(103, KeyCode::ArrowUp),
		(104, KeyCode::PageUp),
		(105, KeyCode::ArrowLeft),
		(106, KeyCode::ArrowRight),
		(107, KeyCode::End),
		(108, KeyCode::ArrowDown),
		(109, KeyCode::PageDown),
		(110, KeyCode::Insert),
		(111, KeyCode::Delete),
		(113, KeyCode::AudioVolumeMute),
		(114, KeyCode::AudioVolumeDown),
		(115, KeyCode::AudioVolumeUp),
		(116, KeyCode::Power),
		(117, KeyCode::NumpadEqual),
		(119, KeyCode::Pause),
		(121, KeyCode::NumpadComma),
		(122, KeyCode::Lang1),
		(123, KeyCode::Lang2),
		(124, KeyCode::IntlYen),
		(125, KeyCode::SuperLeft),
		(126, KeyCode::SuperRight),
		(127, KeyCode::ContextMenu),
		(131, KeyCode::Undo),
		(133, KeyCode::Copy),
		(135, KeyCode::Paste),
		(136, KeyCode::Find),
		(137, KeyCode::Cut),
		(142, KeyCode::Sleep),
		(158, KeyCode::BrowserBack),
		(159, KeyCode::BrowserForward),
		(163, KeyCode::MediaTrackNext),
		(164, KeyCode::MediaPlayPause),
		(165, KeyCode::MediaTrackPrevious),
		(166, KeyCode::MediaStop),
		(183, KeyCode::F13),
		(184, KeyCode::F14),
		(185, KeyCode::F15),
		(186, KeyCode::F16),
		(187, KeyCode::F17),
		(188, KeyCode::F18),
		(189, KeyCode::F19),
		(190, KeyCode::F20),
		(191, KeyCode::F21),
		(192, KeyCode::F22),
		(193, KeyCode::F23),
		(194, KeyCode::F24),
	];
}

#[cfg(all(test, feature = "display", feature = "wayland"))]
mod test {
	use super::*;

	/// A key a seat reads is the key a wayland client is told of.
	#[beet::test]
	fn each_key_has_one_number() {
		for (code, key_code) in InputCode::KEYS {
			InputCode::key_code(*code).xpect_eq(*key_code);
			InputCode::of_key(*key_code).xpect_eq(Some(*code));
		}
		InputCode::of_key(InputCode::key_code(0x2ff)).xpect_none();
		// two buttons go by either number, and are told by the first
		InputCode::button(0x116).xpect_eq(MouseButton::Back);
		InputCode::of_button(MouseButton::Back).xpect_eq(Some(0x113));
	}
}
