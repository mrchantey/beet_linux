use super::screen_guard::*;
use crate::prelude::*;
use ash::vk;
use beet::exports::bevy::render::Extract;
use beet::exports::bevy::render::renderer::RenderAdapter;
use beet::exports::bevy::render::renderer::RenderAdapterInfo;
use beet::exports::bevy::render::renderer::RenderDevice;
use beet::exports::bevy::render::renderer::RenderInstance;
use beet::exports::bevy::render::renderer::RenderQueue;
use beet::exports::bevy::render::settings::RenderCreation;
use beet::exports::bevy::render::sync_world::RenderEntity;
use beet::exports::bevy::render::view::window::ExtractedWindow;
use beet::exports::bevy::render::view::window::SurfaceData;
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
use std::mem::ManuallyDrop;
use std::num::NonZero;
use std::os::fd::AsFd;
use std::os::fd::AsRawFd;
use std::os::fd::IntoRawFd;
use std::os::fd::OwnedFd;
use std::os::fd::RawFd;
use std::os::unix::fs::MetadataExt;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::time::Duration;
use wgpu::hal::api::Vulkan;

/// The Vulkan gpu a renderer runs on, showing windows straight on the screens
/// of its own device.
///
/// A window here is a bevy [`Window`] given its handle from a screen, as one in
/// a browser is given a canvas's: the renderer makes its surface from the
/// handle, wgpu taking the display through `VK_EXT_acquire_drm_display`, and
/// each frame is shown by the driver's own page flip, copied nowhere.
///
/// wgpu panics where a display is refused and never gives one up. So a display
/// is taken and given back here before wgpu is trusted with it, one lost since
/// is [kept from it](DriverScreen::keep_lost_from_wgpu), and each is released
/// here once its surface is gone.
#[derive(Clone)]
pub(super) struct GpuAdapter {
	instance: wgpu::Instance,
	adapter: wgpu::Adapter,
	info: wgpu::AdapterInfo,
	/// The kernel's number for the device its screens are plugged into.
	device_number: (i64, i64),
}

impl GpuAdapter {
	/// Finds the gpu of this machine's screens, a software one only where
	/// `choice` asks for the gpu, and starts it: the device, then one draw read
	/// back, so what a driver cannot do is said here.
	///
	/// ## Errors
	/// Errors naming the first of those that failed.
	pub fn start(choice: ScreenDriver) -> Result<(Self, RenderCreation)> {
		let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
			backends: wgpu::Backends::VULKAN,
			..wgpu::InstanceDescriptor::new_without_display_handle()
		});
		let gpu = Self::find(instance, choice)?;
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

	fn find(instance: wgpu::Instance, choice: ScreenDriver) -> Result<Self> {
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
			let Some(device_number) = Self::device_number(&instance, &adapter)
			else {
				refusals.push(format!("{name} is not the gpu of any screen"));
				continue;
			};
			if !Self::has_connectors(device_number) {
				refusals.push(format!("{name} has nothing to plug one into"));
				continue;
			}
			if info.device_type == wgpu::DeviceType::Cpu
				&& choice != ScreenDriver::Gpu
			{
				refusals.push(format!(
					"{name} is a software one, slower than the cpu alone"
				));
				continue;
			}
			return Self {
				instance,
				adapter,
				info,
				device_number,
			}
			.xok();
		}
		bevybail!("{}", refusals.join(", "))
	}

	fn describe(info: &wgpu::AdapterInfo) -> String {
		format!("`{}` ({} {})", info.name, info.driver, info.driver_info)
	}

	/// The device showing what `adapter` draws, as the kernel numbers it.
	fn device_number(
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

	/// The display `scanout` names.
	fn display(&self, scanout: &Scanout) -> Result<RawDisplay> {
		// safety: every handle taken is of this instance, which each user holds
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
	}

	/// Takes the screen, makes a surface of it and gives both back, as wgpu
	/// will.
	fn check(&self, mode: ScreenMode, scanout: &Scanout) -> Result {
		let device = std::fs::File::from(scanout.card.try_clone()?)
			.metadata()?
			.rdev();
		let plugged = (libc::major(device) as i64, libc::minor(device) as i64);
		if plugged != self.device_number {
			bevybail!(
				"the screen is plugged into another gpu than {}, the device \
				 {}:{} and not {}:{}",
				self.name(),
				plugged.0,
				plugged.1,
				self.device_number.0,
				self.device_number.1
			);
		}
		let display = self.display(scanout)?;
		display.acquire(scanout.card.try_clone()?).map_err(|err| {
			bevyhow!("{} was refused the screen: {err}", self.name())
		})?;
		let formats = display.formats(mode, scanout);
		display.release()?;
		let formats = formats.map_err(|err| {
			bevyhow!("{} shows nothing on this screen: {err}", self.name())
		})?;
		debug!("{} shows this screen {formats:?}", self.name());
		// what wgpu knows of those a screen has
		if !formats.iter().any(|format| {
			matches!(
				*format,
				vk::Format::B8G8R8A8_SRGB
					| vk::Format::B8G8R8A8_UNORM
					| vk::Format::R8G8B8A8_SRGB
					| vk::Format::R8G8B8A8_UNORM
			)
		}) {
			bevybail!(
				"{} shows this screen no color a page is drawn in, only \
				 {formats:?}",
				self.name()
			);
		}
		OK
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
		// found once and kept, as a screen unplugged is found no more and is
		// still to be given up
		let display = self.display(&scanout)?;
		let file = Arc::new(DriverFile::new(scanout.card.try_clone()?));
		let guard = ScreenGuard::new(
			scanout.card.try_clone()?,
			scanout.seat_events.try_clone()?,
			file.number(),
		)?;
		let alert = guard.alert()?;
		let drawn = Arc::new(ScreenHandle {
			driver_fd: file.number(),
			plane: scanout.plane,
		});
		let gpu = self.clone();
		let hold = GpuHold::new(&drawn, {
			let file = file.clone();
			move || {
				// before the driver closes the descriptor, its number then
				// anyone's
				drop(guard);
				let released = display.release();
				drop(file);
				// the display is its instance's
				drop(gpu);
				released
			}
		})
		.with_on_hide(alert);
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
		surface.insert((
			window,
			handle,
			SurfacePresenter::with_first_frames(GpuFrames::FIRST),
			// one asked for by name paints as well as shows, software or not,
			// and no other software one is used
			SurfacePainter::Gpu,
			DriverScreen(file),
			GpuFrames::default(),
		));
		hold.xok()
	}

	fn hide(&self, surface: &mut EntityCommands) {
		surface.queue_silenced(|mut surface: EntityWorldMut| {
			SurfacePresenter::remove_from(&mut surface);
			surface.remove::<(DriverScreen, GpuFrames)>();
		});
	}
}

/// A screen's display as Vulkan names it.
struct RawDisplay {
	entry: ash::Entry,
	instance: ash::Instance,
	physical: vk::PhysicalDevice,
	display: vk::DisplayKHR,
}

impl RawDisplay {
	fn find(
		entry: &ash::Entry,
		instance: &ash::Instance,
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
			entry: entry.clone(),
			instance: instance.clone(),
			physical,
			display,
		})
	}

	/// Takes the display through `card`, the driver's from here on where it is
	/// given: Mesa's closes it as the display is released.
	fn acquire(&self, card: OwnedFd) -> Result<(), vk::Result> {
		// safety: as `find`
		unsafe {
			ash::ext::acquire_drm_display::Instance::new(
				&self.entry,
				&self.instance,
			)
			.acquire_drm_display(
				self.physical,
				card.as_raw_fd(),
				self.display,
			)
		}?;
		let _ = card.into_raw_fd();
		Ok(())
	}

	/// The formats a surface here is shown in, in `mode` and made as wgpu makes
	/// one, the display taken.
	fn formats(
		&self,
		mode: ScreenMode,
		scanout: &Scanout,
	) -> Result<Vec<vk::Format>> {
		let displays =
			ash::khr::display::Instance::new(&self.entry, &self.instance);
		let surfaces =
			ash::khr::surface::Instance::new(&self.entry, &self.instance);
		// safety: as `find`, the surface gone before the display is given up
		unsafe {
			let shown = displays
				.get_display_mode_properties(self.physical, self.display)?
				.into_iter()
				.find(|shown| {
					let size = shown.parameters.visible_region;
					(size.width, size.height) == (mode.size.x, mode.size.y)
						&& shown.parameters.refresh_rate
							== scanout.refresh_millihertz
				})
				.ok_or_else(|| {
					bevyhow!(
						"it has no mode of {}x{} at {} Hz",
						mode.size.x,
						mode.size.y,
						scanout.refresh_millihertz as f32 / 1000.
					)
				})?;
			let surface = displays.create_display_plane_surface(
				&vk::DisplaySurfaceCreateInfoKHR::default()
					.display_mode(shown.display_mode)
					.image_extent(shown.parameters.visible_region)
					.transform(vk::SurfaceTransformFlagsKHR::IDENTITY)
					.alpha_mode(vk::DisplayPlaneAlphaFlagsKHR::OPAQUE)
					.plane_index(scanout.plane),
				None,
			)?;
			let formats = surfaces
				// the queue family wgpu draws and shows with
				.get_physical_device_surface_support(self.physical, 0, surface)
				.and_then(|is_shown| match is_shown {
					true => surfaces.get_physical_device_surface_formats(
						self.physical,
						surface,
					),
					false => Ok(Vec::new()),
				});
			surfaces.destroy_surface(surface, None);
			formats?
				.into_iter()
				.map(|format| format.format)
				.collect::<Vec<_>>()
				.xok()
		}
	}

	/// Gives the display up, its name Vulkan's to use again.
	fn release(self) -> Result {
		let direct = ash::ext::direct_mode_display::Instance::new(
			&self.entry,
			&self.instance,
		);
		// safety: as `find`, no surface left on the display
		unsafe {
			(direct.fp().release_display_ext)(self.physical, self.display)
		}
		.result()?;
		OK
	}
}

/// The descriptor of a screen's device given to the driver, which closes it as
/// the display is released, once it has [taken](Self::is_taken) the display by
/// it. Until then it is closed here.
struct DriverFile {
	file: ManuallyDrop<OwnedFd>,
	is_taken: AtomicBool,
}

impl DriverFile {
	fn new(file: OwnedFd) -> Self {
		Self {
			file: ManuallyDrop::new(file),
			is_taken: AtomicBool::new(false),
		}
	}

	fn number(&self) -> RawFd { self.file.as_raw_fd() }
}

impl Drop for DriverFile {
	fn drop(&mut self) {
		if !*self.is_taken.get_mut() {
			// safety: this once, and the driver was never given it
			unsafe { ManuallyDrop::drop(&mut self.file) };
		}
	}
}

/// On a surface shown here, in the main world and the render world: the
/// descriptor its window's handle names.
#[derive(Clone, Component)]
pub(super) struct DriverScreen(Arc<DriverFile>);

impl DriverScreen {
	/// Extract system: the render world is given each screen as it is shown on.
	pub fn extract(
		shown: Extract<Query<(RenderEntity, &Self), Added<Self>>>,
		mut commands: Commands,
	) {
		for (entity, screen) in shown.iter() {
			commands.entity(entity).insert(screen.clone());
		}
	}

	/// System: a screen lost since the page was given it is kept from wgpu,
	/// which panics where a display is refused. The seat says so next, and the
	/// screen is then hidden.
	pub fn keep_lost_from_wgpu(
		shown: Query<
			(Entity, &Self),
			(With<RawHandleWrapper>, Without<SurfaceData>),
		>,
		mut commands: Commands,
	) {
		for (entity, Self(file)) in shown.iter() {
			if Card(file.file.as_fd()).is_lost() {
				commands
					.entity(entity)
					.remove::<(ExtractedWindow, RawHandleWrapper)>();
			} else {
				file.is_taken.store(true, Ordering::Relaxed);
			}
		}
	}
}

/// On a surface shown here: the frames seen to be shown.
#[derive(Debug, Default, Component)]
pub(super) struct GpuFrames {
	count: u64,
	/// Since when a frame is owed with none shown.
	since: Option<Instant>,
}

impl GpuFrames {
	/// Frames drawn as a screen is first shown on: one more than the buffers a
	/// driver may insist on, as Mesa's reads that a frame has reached the
	/// screen, and shows the one queued behind it, only once drawing has had to
	/// wait for a buffer. So by the last of them one has been on the screen.
	const FIRST: u64 = 4;
	/// How long a frame is waited for. A swapchain is asked for one a second at
	/// a time, and one that has failed is never made again.
	const PATIENCE: Duration = Duration::from_secs(5);

	/// Takes in that `count` frames were shown, another owed or not, answering
	/// whether one was shown since.
	fn see(&mut self, count: u64, is_owed: bool, now: Instant) -> bool {
		let is_shown = count != self.count;
		self.count = count;
		self.since = match is_owed {
			true if is_shown => Some(now),
			true => self.since.or(Some(now)),
			false => None,
		};
		is_shown
	}

	fn is_stalled(&self, now: Instant) -> bool {
		self.since.is_some_and(|since| {
			now.saturating_duration_since(since) > Self::PATIENCE
		})
	}

	/// System: says when a page has reached its screen, and what became of one
	/// whose frames no longer do.
	pub fn watch(
		mut surfaces: Populated<(Entity, &SurfacePresenter, &mut Self)>,
		mut updates: MessageWriter<RequestFrame>,
		mut commands: Commands,
	) {
		let now = Instant::now();
		for (entity, presenter, mut frames) in surfaces.iter_mut() {
			let (count, is_owed) =
				(presenter.frame_count(), presenter.is_frame_owed());
			let since = frames.since;
			if frames.see(count, is_owed, now) {
				match since {
					Some(since) => debug!(
						"frame {count} shown in {:?}",
						now.saturating_duration_since(since)
					),
					None => debug!("frame {count} shown"),
				}
				if count == Self::FIRST {
					info!("the page's first frames are on the screen");
				}
			}
			if count < Self::FIRST {
				// the last of them is seen to be shown an update later
				updates.write(RequestFrame);
			}
			if frames.is_stalled(now) {
				commands.entity(entity).try_insert(GpuFailure(
					format!(
						"the gpu has shown no frame for {} seconds",
						Self::PATIENCE.as_secs()
					)
					.into(),
				));
			}
		}
	}
}

/// What the renderer's window handle holds, for as long as it draws there.
struct DrawnScreen(Arc<ScreenHandle>);

struct ScreenHandle {
	/// The number of the driver's own descriptor of the device.
	driver_fd: RawFd,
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
		let raw =
			RawDisplayHandle::Drm(DrmDisplayHandle::new(self.0.driver_fd));
		// safety: open until the display is released, which waits on this
		unsafe { DisplayHandle::borrow_raw(raw) }.xok()
	}
}

#[cfg(test)]
mod test {
	use super::*;

	#[beet::test]
	fn only_a_frame_owed_and_never_shown_is_a_stall() {
		let start = Instant::now();
		let later = |seconds| start + Duration::from_secs(seconds);
		let mut frames = GpuFrames::default();
		frames.see(1, false, start).xpect_true();
		// at rest, however long
		frames.see(1, false, later(60)).xpect_false();
		frames.is_stalled(later(60)).xpect_false();
		// one a second is slow and no stall
		for second in 61..80 {
			frames.see(second, true, later(second)).xpect_true();
			frames.is_stalled(later(second)).xpect_false();
		}
		frames.see(79, true, later(84)).xpect_false();
		frames.is_stalled(later(84)).xpect_false();
		frames.see(79, true, later(85)).xpect_false();
		frames.is_stalled(later(85)).xpect_true();
	}

	/// The driver closes what it was given, and nothing else does.
	#[beet::test]
	fn a_descriptor_is_closed_unless_the_driver_took_it() {
		let is_open_after = |is_taken| {
			let (mut speaker, given) =
				std::os::unix::net::UnixStream::pair().unwrap();
			let file = DriverFile::new(given.into());
			let number = file.number();
			file.is_taken.store(is_taken, Ordering::Relaxed);
			drop(file);
			// the other end hears of it
			let is_open = std::io::Write::write(&mut speaker, &[1]).is_ok();
			if is_open {
				// safety: still open, as its other end says
				drop(unsafe {
					<OwnedFd as std::os::fd::FromRawFd>::from_raw_fd(number)
				});
			}
			is_open
		};
		is_open_after(false).xpect_false();
		is_open_after(true).xpect_true();
	}
}
