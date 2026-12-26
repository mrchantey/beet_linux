use super::screen_guard::*;
use crate::prelude::*;
use ash::vk;
use beet::exports::bevy::render::renderer::RenderAdapter;
use beet::exports::bevy::render::renderer::RenderAdapterInfo;
use beet::exports::bevy::render::renderer::RenderDevice;
use beet::exports::bevy::render::renderer::RenderInstance;
use beet::exports::bevy::render::renderer::RenderQueue;
use beet::exports::bevy::render::settings::RenderCreation;
use beet::exports::bevy::window::RawHandleWrapper;
use beet::exports::bevy::window::Window;
use beet::exports::bevy::window::WindowResolution;
use beet::exports::bevy::window::WindowWrapper;
use beet::prelude::*;
use raw_window_handle::DisplayHandle;
use raw_window_handle::DrmDisplayHandle;
use raw_window_handle::DrmWindowHandle;
use raw_window_handle::HandleError;
use raw_window_handle::HasDisplayHandle;
use raw_window_handle::HasWindowHandle;
use raw_window_handle::RawDisplayHandle;
use raw_window_handle::RawWindowHandle;
use raw_window_handle::WindowHandle;
use std::any::Any;
use std::num::NonZero;
use std::os::fd::AsRawFd;
use std::os::fd::IntoRawFd;
use std::os::fd::OwnedFd;
use std::os::fd::RawFd;
use std::os::unix::fs::MetadataExt;
use std::sync::Arc;
use wgpu::hal::api::Vulkan;

/// The Vulkan gpu a renderer runs on, showing windows straight on the screens
/// of its own device.
///
/// A window here is a bevy [`Window`] given its handle from a screen, as one in
/// a browser is given a canvas's: the renderer makes its surface from the
/// handle, wgpu taking the display through `VK_EXT_acquire_drm_display`, and
/// each frame is shown by the driver's own page flip, copied nowhere.
///
/// wgpu panics where a display is refused and never gives one up, so a display
/// is taken and given back here before wgpu is trusted with it, and released
/// here once its surface is gone.
#[derive(Clone)]
pub(super) struct GpuAdapter {
	instance: wgpu::Instance,
	adapter: wgpu::Adapter,
	info: wgpu::AdapterInfo,
	/// The kernel's number for the device its screens are plugged into.
	card: (i64, i64),
}

impl GpuAdapter {
	/// Finds the gpu of this machine's screens, a software one only where
	/// `output` asks for the gpu, and starts it: the device, then one draw read
	/// back, so what a driver cannot do is said here.
	///
	/// ## Errors
	/// Errors naming the first of those that failed.
	pub fn start(output: ScreenOutput) -> Result<(Self, RenderCreation)> {
		let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
			backends: wgpu::Backends::VULKAN,
			..wgpu::InstanceDescriptor::new_without_display_handle()
		});
		let gpu = Self::find(instance, output)?;
		let (device, queue) = gpu.open_device()?;
		gpu.draw(&device, &queue)?;
		let creation = RenderCreation::manual(
			RenderDevice::from(device),
			RenderQueue::new(queue),
			RenderAdapterInfo::new(gpu.info.clone()),
			RenderAdapter::new(gpu.adapter.clone()),
			RenderInstance::new(gpu.instance.clone()),
		);
		(gpu, creation).xok()
	}

	fn find(instance: wgpu::Instance, output: ScreenOutput) -> Result<Self> {
		// 1. the loader's half
		// safety: the instance is only read
		let has_displays = unsafe { instance.as_hal::<Vulkan>() }
			.ok_or_else(|| {
				bevyhow!("there is no Vulkan loader, or no driver it finds")
			})?
			.shared_instance()
			.extensions()
			.contains(&ash::ext::acquire_drm_display::NAME);
		// 2. every gpu, real ones first
		let mut adapters = async_ext::block_on(
			instance.enumerate_adapters(wgpu::Backends::VULKAN),
		);
		adapters.sort_by_key(|adapter| {
			adapter.get_info().device_type == wgpu::DeviceType::Cpu
		});
		if adapters.is_empty() {
			bevybail!("Vulkan finds no gpu, or no driver for one");
		}
		if !has_displays {
			bevybail!(
				"no Vulkan driver here shows on a screen itself, \
				 `VK_EXT_acquire_drm_display`"
			);
		}
		// 3. the first whose device has a screen's connector
		let mut refusals = Vec::new();
		for adapter in adapters {
			let info = adapter.get_info();
			let name = Self::describe(&info);
			let Some(card) = Self::card(&instance, &adapter) else {
				refusals.push(format!("{name} is not the gpu of any screen"));
				continue;
			};
			if !Self::has_connectors(card) {
				refusals.push(format!("{name} has nothing to plug one into"));
				continue;
			}
			if info.device_type == wgpu::DeviceType::Cpu
				&& output != ScreenOutput::Gpu
			{
				refusals.push(format!(
					"{name} is a program, slower than the cpu alone"
				));
				continue;
			}
			return Self {
				instance,
				adapter,
				info,
				card,
			}
			.xok();
		}
		bevybail!("{}", refusals.join(", "))
	}

	fn describe(info: &wgpu::AdapterInfo) -> String {
		format!("`{}` ({} {})", info.name, info.driver, info.driver_info)
	}

	/// The device showing what `adapter` draws, as the kernel numbers it.
	fn card(
		instance: &wgpu::Instance,
		adapter: &wgpu::Adapter,
	) -> Option<(i64, i64)> {
		let mut drm = vk::PhysicalDeviceDrmPropertiesEXT::default();
		let mut properties =
			vk::PhysicalDeviceProperties2::default().push_next(&mut drm);
		// safety: both are of the one instance, and the device outlives the call
		unsafe {
			let physical = adapter.as_hal::<Vulkan>()?.raw_physical_device();
			instance
				.as_hal::<Vulkan>()?
				.shared_instance()
				.raw_instance()
				.get_physical_device_properties2(physical, &mut properties);
		}
		(drm.has_primary == vk::TRUE)
			.then_some((drm.primary_major, drm.primary_minor))
	}

	/// Whether the kernel lists a connector of the device, ie `card0-HDMI-A-1`.
	fn has_connectors((major, minor): (i64, i64)) -> bool {
		std::fs::read_dir(format!("/sys/dev/char/{major}:{minor}"))
			.into_iter()
			.flatten()
			.flatten()
			.any(|entry| entry.path().join("status").exists())
	}

	/// The device with everything the gpu has, as bevy opens its own.
	fn open_device(&self) -> Result<(wgpu::Device, wgpu::Queue)> {
		let mut features = self.adapter.features();
		if self.info.device_type == wgpu::DeviceType::DiscreteGpu {
			// buffers mapped across the bus are slower to draw from
			features.remove(wgpu::Features::MAPPABLE_PRIMARY_BUFFERS);
		}
		async_ext::block_on(self.adapter.request_device(
			&wgpu::DeviceDescriptor {
				label: Some("screen"),
				required_features: features,
				required_limits: self.adapter.limits(),
				// safety: as bevy, whose features these are
				experimental_features: unsafe {
					wgpu::ExperimentalFeatures::enabled()
				},
				..default()
			},
		))
		.map_err(|err| bevyhow!("{} did not start: {err}", self.name()))
	}

	/// Draws one pixel and reads it back.
	fn draw(&self, device: &wgpu::Device, queue: &wgpu::Queue) -> Result {
		const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;
		let size = wgpu::Extent3d {
			width: 1,
			height: 1,
			depth_or_array_layers: 1,
		};
		let texture = device.create_texture(&wgpu::TextureDescriptor {
			label: Some("first pixel"),
			size,
			mip_level_count: 1,
			sample_count: 1,
			dimension: wgpu::TextureDimension::D2,
			format: FORMAT,
			usage: wgpu::TextureUsages::RENDER_ATTACHMENT
				| wgpu::TextureUsages::COPY_SRC,
			view_formats: &[],
		});
		let read = device.create_buffer(&wgpu::BufferDescriptor {
			label: Some("first pixel"),
			size: 4,
			usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
			mapped_at_creation: false,
		});
		let view = texture.create_view(&default());
		let mut encoder = device.create_command_encoder(&default());
		drop(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
			color_attachments: &[Some(wgpu::RenderPassColorAttachment {
				view: &view,
				depth_slice: None,
				resolve_target: None,
				ops: wgpu::Operations {
					load: wgpu::LoadOp::Clear(wgpu::Color {
						r: 1.,
						g: 0.,
						b: 1.,
						a: 1.,
					}),
					store: wgpu::StoreOp::Store,
				},
			})],
			..default()
		}));
		encoder.copy_texture_to_buffer(
			texture.as_image_copy(),
			wgpu::TexelCopyBufferInfo {
				buffer: &read,
				layout: default(),
			},
			size,
		);
		queue.submit([encoder.finish()]);
		read.slice(..).map_async(wgpu::MapMode::Read, |_| {});
		device
			.poll(wgpu::PollType::wait_indefinitely())
			.map_err(|err| bevyhow!("{} did not draw: {err}", self.name()))?;
		let drawn = read.slice(..).get_mapped_range()?.to_vec();
		if drawn != [255, 0, 255, 255] {
			bevybail!("{} drew {drawn:?} for magenta", self.name());
		}
		OK
	}

	/// Calls `func` with the display `scanout` names.
	fn with_display<Out>(
		&self,
		scanout: &Scanout,
		func: impl FnOnce(RawDisplay) -> Result<Out>,
	) -> Result<Out> {
		// safety: held for the call, and every handle is of this instance
		let (instance, adapter) = unsafe {
			(
				self.instance.as_hal::<Vulkan>(),
				self.adapter.as_hal::<Vulkan>(),
			)
		};
		let (Some(instance), Some(adapter)) = (instance, adapter) else {
			bevybail!("{} is not Vulkan's", self.name());
		};
		let shared = instance.shared_instance();
		RawDisplay::find(
			shared.entry(),
			shared.raw_instance(),
			adapter.raw_physical_device(),
			scanout,
		)
		.map_err(|err| {
			bevyhow!("{} does not show on this screen: {err}", self.name())
		})
		.and_then(func)
	}

	/// Takes the screen and gives it back, as wgpu will take it.
	fn check(&self, mode: ScreenMode, scanout: &Scanout) -> Result {
		let device = std::fs::File::from(scanout.card.try_clone()?)
			.metadata()?
			.rdev();
		let plugged = (libc::major(device) as i64, libc::minor(device) as i64);
		if plugged != self.card {
			bevybail!(
				"the screen is plugged into another gpu than {}, the device \
				 {}:{} and not {}:{}",
				self.name(),
				plugged.0,
				plugged.1,
				self.card.0,
				self.card.1
			);
		}
		self.with_display(scanout, |display| {
			display.acquire(scanout.card.try_clone()?).map_err(|err| {
				bevyhow!("{} was refused the screen: {err}", self.name())
			})?;
			let modes = display.modes();
			display.release()?;
			modes?
				.contains(&(mode.size, scanout.refresh_millihertz))
				.then_some(())
				.ok_or_else(|| {
					bevyhow!(
						"{} has no mode of {}x{} at {} Hz",
						self.name(),
						mode.size.x,
						mode.size.y,
						scanout.refresh_millihertz as f32 / 1000.
					)
				})
		})
	}
}

impl ScreenAdapter for GpuAdapter {
	fn name(&self) -> SmolStr { Self::describe(&self.info).into() }

	fn is_software(&self) -> bool {
		self.info.device_type == wgpu::DeviceType::Cpu
	}

	fn show(
		&self,
		surface: &mut EntityCommands,
		mode: ScreenMode,
		scanout: Scanout,
	) -> Result<GpuHold> {
		self.check(mode, &scanout)?;
		let card = scanout.card.try_clone()?.into_raw_fd();
		let guard = ScreenGuard::new(
			scanout.card.try_clone()?,
			scanout.seat.try_clone()?,
			card,
		)?;
		let alert = guard.alert()?;
		let drawn = Arc::new(ScreenHandle {
			card,
			plane: scanout.plane,
		});
		let hold: Arc<dyn Any + Send + Sync> = drawn.clone();
		let handle =
			RawHandleWrapper::new(&WindowWrapper::new(DrawnScreen(drawn)))?;
		let window = Window {
			resolution: WindowResolution::new(mode.size.x, mode.size.y)
				.with_scale_factor_override(mode.scale()),
			decorations: false,
			// two buffers, so a frame is presented only once the one before is
			// on the screen: Mesa's driver may show one queued behind another
			// only as a third is drawn, which a page at rest never does
			desired_maximum_frame_latency: NonZero::new(1),
			resizable: false,
			..default()
		};
		// a gpu asked for by name paints as well as shows, software or not
		let painter = match self.is_software() {
			true => SurfacePainter::Gpu,
			false => SurfacePainter::Auto,
		};
		surface.insert((
			window,
			handle,
			SurfacePresenter::with_first_frames(FIRST_FRAMES),
			painter,
		));
		let gpu = self.clone();
		GpuHold::new(Arc::downgrade(&hold), move || {
			// before the driver closes the descriptor, its number then anyone's
			drop(guard);
			gpu.with_display(&scanout, |display| display.release())
		})
		.with_on_hide(alert)
		.xok()
	}

	fn hide(&self, surface: &mut EntityCommands) {
		surface.queue_silenced(|mut surface: EntityWorldMut| {
			SurfacePresenter::remove_from(&mut surface);
		});
	}
}

/// Frames drawn as a screen is first shown on: one more than the buffers a
/// driver may insist on, as Mesa's reads that a frame has reached the screen, and
/// shows the one queued behind it, only once drawing has had to wait for a
/// buffer.
const FIRST_FRAMES: u64 = 4;

/// A screen's display as Vulkan names it.
struct RawDisplay<'a> {
	entry: &'a ash::Entry,
	instance: &'a ash::Instance,
	physical: vk::PhysicalDevice,
	display: vk::DisplayKHR,
}

impl<'a> RawDisplay<'a> {
	fn find(
		entry: &'a ash::Entry,
		instance: &'a ash::Instance,
		physical: vk::PhysicalDevice,
		scanout: &Scanout,
	) -> Result<Self, vk::Result> {
		// safety: the device is the instance's and the descriptor is open
		let display = unsafe {
			ash::ext::acquire_drm_display::Instance::new(entry, instance)
				.get_drm_display(
					physical,
					scanout.card.as_raw_fd(),
					scanout.connector,
				)
		}?;
		Ok(Self {
			entry,
			instance,
			physical,
			display,
		})
	}

	/// Takes the display through `card`, which is the driver's from here on:
	/// Mesa's closes it as the display is released.
	fn acquire(&self, card: OwnedFd) -> Result<(), vk::Result> {
		// safety: as `find`
		unsafe {
			ash::ext::acquire_drm_display::Instance::new(
				self.entry,
				self.instance,
			)
			.acquire_drm_display(
				self.physical,
				card.into_raw_fd(),
				self.display,
			)
		}
	}

	/// Each mode's size and its refreshes in a thousand seconds.
	fn modes(&self) -> Result<Vec<(beet::exports::bevy::math::UVec2, u32)>> {
		// safety: as `find`
		unsafe {
			ash::khr::display::Instance::new(self.entry, self.instance)
				.get_display_mode_properties(self.physical, self.display)
		}?
		.into_iter()
		.map(|mode| {
			let size = mode.parameters.visible_region;
			(
				(size.width, size.height).into(),
				mode.parameters.refresh_rate,
			)
		})
		.collect::<Vec<_>>()
		.xok()
	}

	fn release(&self) -> Result {
		let direct = ash::ext::direct_mode_display::Instance::new(
			self.entry,
			self.instance,
		);
		// safety: as `find`, no surface left on the display
		unsafe {
			(direct.fp().release_display_ext)(self.physical, self.display)
		}
		.result()?;
		OK
	}
}

/// What the renderer's window handle holds, for as long as it draws there.
struct DrawnScreen(Arc<ScreenHandle>);

struct ScreenHandle {
	/// The driver's own descriptor of the device, closed as it releases the
	/// display.
	card: RawFd,
	plane: u32,
}

impl HasWindowHandle for DrawnScreen {
	fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
		let raw = RawWindowHandle::Drm(DrmWindowHandle::new(self.0.plane));
		// safety: a number, valid for as long as the screen is held
		unsafe { WindowHandle::borrow_raw(raw) }.xok()
	}
}

impl HasDisplayHandle for DrawnScreen {
	fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
		let raw = RawDisplayHandle::Drm(DrmDisplayHandle::new(self.0.card));
		// safety: open until the display is released, which waits on this
		unsafe { DisplayHandle::borrow_raw(raw) }.xok()
	}
}
