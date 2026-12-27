//! [`ApplicationsPlugin`], what a person has installed, in a workspace.
use super::later_window::LaterWindow;
use super::*;
use crate::prelude::*;
use beet::prelude::*;

/// Registers [`DesktopEntries`] and the [`ApplicationList`] offering them, and
/// [`LogOut`], see the [module docs](super).
#[derive(Default)]
pub struct ApplicationsPlugin;

impl Plugin for ApplicationsPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<WaylandPlugin>()
			.register_type::<DesktopEntry>()
			.register_type::<DesktopEntries>()
			.register_type::<ApplicationList>()
			.register_type::<LogOut>()
			.add_observer(LaterWindow::close)
			.add_systems(
				Update,
				(
					ApplicationList::draw
						.run_if(any_with_component::<ApplicationList>),
					LaterWindow::open,
				),
			);
	}
}
