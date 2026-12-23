use beet::prelude::*;

/// A setting IP Control reads and sets through one `*Control` method, which
/// reads it when called with no value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TvSetting {
	/// [`TvPower`], as the screen has it.
	Power,
	/// The volume, 0 to 100.
	Volume,
	/// The mute, `muteOn` or `muteOff`.
	Mute,
	/// The input shown, [`TvSource`].
	Source,
	/// The picture mode, [`TvPictureMode`], read back with an `HDR` suffix
	/// while HDR plays, ie `StandardHDR`.
	PictureMode,
}

impl TvSetting {
	/// The method reading and setting it, ie `powerControl`.
	pub fn method(&self) -> &'static str {
		match self {
			Self::Power => "powerControl",
			Self::Volume => "directVolumeControl",
			Self::Mute => "muteControl",
			Self::Source => "inputSourceControl",
			Self::PictureMode => "pictureModeControl",
		}
	}

	/// The field its params and result carry it in, ie `power`.
	pub fn field(&self) -> &'static str {
		match self {
			Self::Power => "power",
			Self::Volume => "volume",
			Self::Mute => "mute",
			Self::Source => "inputSource",
			Self::PictureMode => "pictureMode",
		}
	}
}

/// The TV's power as IP Control reports and sets it, which, unlike the
/// device info's `PowerState`, follows the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TvPower {
	/// The screen is on.
	On,
	/// In standby, the network still up.
	Off,
}

impl TvPower {
	/// The word IP Control speaks, ie `powerOn`.
	pub fn as_ip_control(&self) -> &'static str {
		match self {
			Self::On => "powerOn",
			Self::Off => "powerOff",
		}
	}

	/// The power IP Control reports.
	pub fn from_ip_control(value: &Value) -> Result<Self> {
		match value.as_str()? {
			"powerOn" => Self::On.xok(),
			"powerOff" => Self::Off.xok(),
			other => {
				bevybail!("IP Control reported an unknown power `{other}`")
			}
		}
	}
}

impl core::fmt::Display for TvPower {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match self {
			Self::On => write!(f, "on"),
			Self::Off => write!(f, "off"),
		}
	}
}

/// An input the TV shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Reflect)]
pub enum TvSource {
	/// The tuner.
	Tv,
	/// HDMI 1.
	Hdmi1,
	/// HDMI 2.
	Hdmi2,
	/// HDMI 3.
	Hdmi3,
	/// HDMI 4.
	Hdmi4,
}

impl TvSource {
	/// The name IP Control speaks, ie `HDMI1`.
	pub fn as_ip_control(&self) -> &'static str {
		match self {
			Self::Tv => "TV",
			Self::Hdmi1 => "HDMI1",
			Self::Hdmi2 => "HDMI2",
			Self::Hdmi3 => "HDMI3",
			Self::Hdmi4 => "HDMI4",
		}
	}
}

/// A picture mode by its SmartThings name, which IP Control takes in every
/// menu language, never the menu's label.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Reflect)]
pub enum TvPictureMode {
	/// Bright and saturated.
	Dynamic,
	/// The default.
	Standard,
	/// Warmer and dimmer.
	Movie,
	/// Processing off, the content's own grade.
	FilmmakerMode,
	/// Power saving.
	Eco,
}

impl TvPictureMode {
	/// The name IP Control speaks, ie `FilmmakerMode`.
	pub fn as_ip_control(&self) -> &'static str {
		match self {
			Self::Dynamic => "Dynamic",
			Self::Standard => "Standard",
			Self::Movie => "Movie",
			Self::FilmmakerMode => "FilmmakerMode",
			Self::Eco => "Eco",
		}
	}
}

/// A remote key IP Control presses. Power is left out, since the TV's power
/// key only toggles and from standby wakes it with its screen dark: switch it
/// with [`TvSetting::Power`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Reflect)]
pub enum TvKey {
	/// The up arrow.
	Up,
	/// The down arrow.
	Down,
	/// The left arrow.
	Left,
	/// The right arrow.
	Right,
	/// The center select.
	Enter,
	/// Back, the remote's return key.
	Back,
	/// Leave the app or menu.
	Exit,
	/// The settings menu.
	Menu,
	/// Smart Hub's home.
	Home,
	/// Play.
	Play,
	/// Pause.
	Pause,
	/// Stop.
	Stop,
	/// Rewind.
	Rewind,
	/// Fast forward.
	FastForward,
	/// The red key.
	Red,
	/// The green key.
	Green,
	/// The yellow key.
	Yellow,
	/// The blue key.
	Blue,
	/// Digit 0.
	Number0,
	/// Digit 1.
	Number1,
	/// Digit 2.
	Number2,
	/// Digit 3.
	Number3,
	/// Digit 4.
	Number4,
	/// Digit 5.
	Number5,
	/// Digit 6.
	Number6,
	/// Digit 7.
	Number7,
	/// Digit 8.
	Number8,
	/// Digit 9.
	Number9,
}

impl TvKey {
	/// The name IP Control speaks, ie `cursorDn`.
	pub fn as_ip_control(&self) -> &'static str {
		match self {
			Self::Up => "cursorUp",
			Self::Down => "cursorDn",
			Self::Left => "cursorLeft",
			Self::Right => "cursorRight",
			Self::Enter => "enter",
			Self::Back => "return",
			Self::Exit => "exit",
			Self::Menu => "menu",
			Self::Home => "firstScreen",
			Self::Play => "play",
			Self::Pause => "pause",
			Self::Stop => "stop",
			Self::Rewind => "rewind",
			Self::FastForward => "fastforward",
			Self::Red => "red",
			Self::Green => "green",
			Self::Yellow => "yellow",
			Self::Blue => "blue",
			Self::Number0 => "number0",
			Self::Number1 => "number1",
			Self::Number2 => "number2",
			Self::Number3 => "number3",
			Self::Number4 => "number4",
			Self::Number5 => "number5",
			Self::Number6 => "number6",
			Self::Number7 => "number7",
			Self::Number8 => "number8",
			Self::Number9 => "number9",
		}
	}
}
