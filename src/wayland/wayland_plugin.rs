//! [`WaylandPlugin`], Wayland clients in a page.
use super::*;
use beet::prelude::*;

/// Registers the [`WaylandServer`], its clients' windows as subjects of a
/// [`WaylandView`] and the routes over both.
#[derive(Default)]
pub struct WaylandPlugin;

impl Plugin for WaylandPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<(AsyncPlugin, ViewPlugin)>()
			.init_non_send::<ClientDisplays>()
			.add_message::<RequestFrame>()
			.register_type::<WaylandServer>()
			.register_type::<WaylandClients>()
			.register_type::<WaylandClientOf>()
			.register_type::<WaylandWindow>()
			.register_type::<WaylandPopup>()
			.register_type::<WaylandView>()
			.register_type::<LaunchWaylandClient>()
			.register_type::<ListWaylandClients>()
			.register_type::<CloseWaylandWindow>()
			.register_type::<KillWaylandClient>()
			.add_observer(wayland_client::drop_display)
			.add_observer(wayland_window::hand_input)
			.add_observer(wayland_window::ask_to_close)
			.add_systems(
				Last,
				(
					wayland_window::resize_windows,
					wayland_window::focus_windows,
					wayland_window::flush_clients,
				)
					.chain(),
			);
	}
}
