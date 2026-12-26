use beet::prelude::*;

/// A machine's screens, keyboard and pointer as one person sits at them, held
/// by one process at a time.
///
/// It is taken once a surface names it with a [`SeatRef`] and given back as the
/// last leaves, or as this process ends however it ends. [`SeatState`] says
/// which, and what refused it.
///
/// ```bsx
/// <ScreenServer {Seat{keyboard_layouts:"gb"}}/>
/// ```
#[derive(Debug, Clone, PartialEq, Component, Reflect)]
#[reflect(Default, Component)]
#[require(SeatState)]
pub struct Seat {
	/// The seat's name, as udev assigns devices to it.
	#[reflect(default = "Seat::default_name")]
	pub name: SmolStr,
	/// The xkb layouts of its keyboards, ie `us` or `de,us`, the machine's own
	/// `XKB_DEFAULT_LAYOUT` where empty.
	#[reflect(default)]
	pub keyboard_layouts: SmolStr,
}

impl Default for Seat {
	fn default() -> Self {
		Self {
			name: Self::default_name(),
			keyboard_layouts: default(),
		}
	}
}

impl Seat {
	/// The seat every device is on until udev is told otherwise.
	fn default_name() -> SmolStr { "seat0".into() }
}

/// Whether this process holds a [`Seat`].
#[derive(Debug, Default, Clone, PartialEq, Eq, Component)]
pub enum SeatState {
	/// It does not, no surface naming it or the seat not yet asked for.
	#[default]
	Free,
	/// It was asked for and is not yet, or is no longer, this process's: its
	/// user has switched to another login session. The surface keeps its page and is
	/// shown again on their return.
	Away,
	/// It is held, its screen and its input this process's own.
	Held,
	/// It was refused or lost, for the reason given, and is asked for again
	/// shortly.
	Refused(SmolStr),
}

/// The seat a surface is shown on and worked from, on the surface.
#[derive(Debug, Clone, PartialEq, Eq, Component)]
#[relationship(relationship_target = SeatRefs)]
pub struct SeatRef(#[entities] pub Entity);

/// The surfaces on a seat, despawned with it. One seat works one surface, the
/// first.
#[derive(Debug, Default, Component)]
#[relationship_target(relationship = SeatRef, linked_spawn)]
pub struct SeatRefs(Vec<Entity>);

impl SeatRefs {
	/// The surface the seat's keyboard and pointer work.
	pub fn surface(&self) -> Option<Entity> { self.0.first().copied() }
}
