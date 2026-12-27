use super::gpu_adapter::*;
use crate::prelude::*;
use beet::exports::bevy::render::ExtractSchedule;
use beet::exports::bevy::render::Render;
use beet::exports::bevy::render::RenderApp;
use beet::exports::bevy::render::RenderPlugin;
use beet::exports::bevy::render::RenderSystems;
use beet::exports::bevy::render::view::window::create_surfaces;
use beet::prelude::*;

/// Starts the renderer that shows a [`Screen`]'s page by the gpu, where the
/// launch names the [`ScreenServer`] (`--server=screen`) and its
/// [`ScreenDriver`] is not the cpu. Any other launch starts none.
///
/// A renderer is part of the `App`, started before an entry is read, so an entry
/// whose own server is the screen is shown by the cpu unless its launch names
/// it. Added among a runtime's first plugins, right after its log:
///
/// ```no_run
/// # use beet::prelude::*;
/// # use beet_linux::prelude::*;
/// App::new()
/// 	.add_plugins(BeetPlugins.build().add_after::<LogPlugin>(GpuScreenPlugin))
/// 	.run();
/// ```
///
/// ## What a gpu must have
///
/// - a Vulkan driver, its device the one the screen is plugged into
/// - `VK_KHR_display`, `VK_EXT_acquire_drm_display`,
///   `VK_EXT_direct_mode_display` and `VK_EXT_physical_device_drm`, by which a
///   program shows on a screen with no window server
/// - what bevy's renderer asks of any
///
/// Mesa's drivers for AMD, Intel and later Raspberry Pi gpus have them, and so
/// does its driver for a virtual machine's (Venus) from 26.3. Its `lavapipe`
/// has not, and a gpu whose only driver is OpenGL's is not used. Where one is
/// missing the [`ScreenGpu`] says which, and the cpu shows the page.
#[derive(Default)]
pub struct GpuScreenPlugin;

impl Plugin for GpuScreenPlugin {
	fn build(&self, app: &mut App) {
		let is_named = BootstrapConfig::get()
			.server
			.as_ref()
			.is_some_and(|server| server.passes(ScreenServer::LABEL));
		// a malformed one is the server's to refuse
		let choice = ScreenDriver::of_launch().unwrap_or(ScreenDriver::Cpu);
		if !is_named
			|| choice == ScreenDriver::Cpu
			// a launch opening windows too has their renderer
			|| app.is_plugin_added::<RenderPlugin>()
		{
			return;
		}
		match GpuAdapter::start(choice) {
			Ok((adapter, creation)) => {
				info!("the gpu for this machine's screens: {}", adapter.name());
				app.add_plugins(SurfaceRenderPlugins.build().set(
					RenderPlugin {
						render_creation: creation,
						..default()
					},
				))
				.insert_resource(ScreenGpu::new(adapter))
				.add_systems(Update, GpuFrames::watch);
				app.sub_app_mut(RenderApp)
					.add_systems(ExtractSchedule, DriverScreen::extract)
					.add_systems(
						Render,
						DriverScreen::keep_lost_from_wgpu
							// which gives the render world the window
							.after(RenderSystems::ExtractCommands)
							.before(create_surfaces),
					);
			}
			Err(err) => {
				let reason = err.to_string();
				let reason = reason.lines().next().unwrap_or_default();
				info!("no gpu shows this machine's screens: {reason}");
				app.insert_resource(ScreenGpu::refused(reason));
			}
		}
	}
}
