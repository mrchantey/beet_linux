use super::cpu_driver::PointerShape;
use super::linux_seat::*;
use crate::prelude::*;
use beet::exports::bevy::math::IVec2;
use beet::exports::bevy::math::UVec2;
use beet::prelude::*;
use drm::ClientCapability;
use drm::Device;
use drm::DriverCapability;
use drm::buffer::Buffer;
use drm::buffer::DrmFourcc;
use drm::control::Device as ControlDevice;
use drm::control::Event;
use drm::control::Mode;
use drm::control::ModeTypeFlags;
use drm::control::PageFlipFlags;
use drm::control::connector;
use drm::control::crtc;
use drm::control::dumbbuffer::DumbBuffer;
use drm::control::framebuffer;
use drm::control::plane;
use std::io::ErrorKind;
use std::os::fd::AsFd;
use std::os::fd::BorrowedFd;
use std::os::fd::OwnedFd;

/// A screen shown through the kernel's modesetting: two buffers of the device's
/// own memory, mapped to be written, and a flip to the one
/// written at the refresh after.
pub(super) struct KmsScreen {
	buffers: [ScanoutBuffer; 2],
	connector: connector::Handle,
	crtc: crtc::Handle,
	mode: Mode,
	physical_size: UVec2,
	/// The pointer's arrow, in the part of the device that draws one over
	/// whatever is shown, once it is asked for.
	pointer: Option<DumbBuffer>,
	// dropped last, the buffers being its own
	card: Card,
}

/// A device given by the seat, spoken to by its ioctls.
struct Card(SeatFile);

impl AsFd for Card {
	fn as_fd(&self) -> BorrowedFd<'_> { self.0.as_fd() }
}
impl Device for Card {}
impl ControlDevice for Card {}

/// Memory a screen shows as it is.
struct ScanoutBuffer {
	memory: DumbBuffer,
	framebuffer: framebuffer::Handle,
}

impl KmsScreen {
	/// The screen on `file`'s device that `screen` names, at the mode the screen
	/// itself prefers.
	///
	/// ## Errors
	/// Errors where the device shows nothing, ie one that only renders, or no
	/// screen is connected to it.
	pub fn open(file: SeatFile, screen: &Screen) -> Result<Self> {
		let card = Card(file);
		if card.get_driver_capability(DriverCapability::DumbBuffer)? == 0 {
			bevybail!("the device has no memory a screen shows");
		}
		let resources = card.resource_handles()?;
		// 1. the screen named, or the first with anything on it
		let connectors = resources
			.connectors()
			.iter()
			.map(|handle| card.get_connector(*handle, true))
			.collect::<Result<Vec<_>, _>>()?;
		let connector = connectors
			.iter()
			.filter(|connector| {
				connector.state() == connector::State::Connected
					&& !connector.modes().is_empty()
			})
			.find(|connector| {
				screen.connector.is_empty()
					|| connector.to_string() == screen.connector
			})
			.ok_or_else(|| {
				bevyhow!(
					"{} is connected, only: {}",
					match screen.connector.is_empty() {
						true => "no screen".to_string(),
						false => format!("no screen `{}`", screen.connector),
					},
					connectors
						.iter()
						.map(|connector| format!(
							"{connector} {:?}",
							connector.state()
						))
						.collect::<Vec<_>>()
						.join(", ")
				)
			})?;
		let mode = connector
			.modes()
			.iter()
			.find(|mode| mode.mode_type().contains(ModeTypeFlags::PREFERRED))
			.unwrap_or(&connector.modes()[0]);
		// 2. what drives it
		let crtc = connector
			.encoders()
			.iter()
			.filter_map(|encoder| card.get_encoder(*encoder).ok())
			.find_map(|encoder| {
				resources
					.filter_crtcs(encoder.possible_crtcs())
					.first()
					.copied()
			})
			.ok_or_else(|| {
				bevyhow!("nothing on the device drives {connector}")
			})?;
		// 3. what it shows
		let (width, height) = mode.size();
		let buffers = [
			ScanoutBuffer::new(&card, width, height)?,
			ScanoutBuffer::new(&card, width, height)?,
		];
		let (width, height) = connector.size().unwrap_or_default();
		Self {
			buffers,
			connector: connector.handle(),
			crtc,
			mode: *mode,
			physical_size: UVec2::new(width, height),
			pointer: None,
			card,
		}
		.xok()
	}

	/// The arrow, in memory the size the device draws a pointer at.
	fn draw_pointer(&self) -> Result<DumbBuffer> {
		let size = UVec2::new(
			self.card
				.get_driver_capability(DriverCapability::CursorWidth)? as u32,
			self.card
				.get_driver_capability(DriverCapability::CursorHeight)? as u32,
		);
		let mut memory = self.card.create_dumb_buffer(
			(size.x, size.y),
			DrmFourcc::Argb8888,
			32,
		)?;
		let stride = memory.pitch() as usize;
		// as large as the page's own scale where the device's pointer is
		let fits = size.as_ivec2() / PointerShape::SIZE;
		let scale = (self.mode().scale() as i32).min(fits.min_element()).max(1);
		self.card.map_dumb_buffer(&mut memory).map(|mut bytes| {
			bytes.as_mut().fill(0);
			PointerShape::draw(&mut bytes, stride, size, IVec2::ZERO, scale);
		})?;
		memory.xok()
	}

	#[expect(
		deprecated,
		reason = "the one way to draw a pointer that waits on no refresh and \
		          takes no part in the commits of a driver showing the rest"
	)]
	fn set_pointer(&self, pointer: Option<&DumbBuffer>) -> Result {
		self.card.set_cursor(self.crtc, pointer)?.xok()
	}

	#[expect(deprecated, reason = "as `set_pointer`")]
	fn move_pointer(&self, tip: IVec2) -> Result {
		self.card.move_cursor(self.crtc, tip.into())?.xok()
	}

	/// The plane showing on this screen, which every kind of plane is asked
	/// for to find.
	fn plane(&self) -> Result<plane::Handle> {
		self.card
			.set_client_capability(ClientCapability::UniversalPlanes, true)?;
		self.card
			.plane_handles()?
			.into_iter()
			.find(|plane| {
				self.card.get_plane(*plane).is_ok_and(|plane| {
					plane.crtc() == Some(self.crtc)
						&& plane.framebuffer().is_some()
				})
			})
			.ok_or_else(|| bevyhow!("nothing is shown on the screen"))
	}
}

impl ScanoutBuffer {
	/// Four bytes a pixel, blue first, the last unused.
	const FORMAT: DrmFourcc = DrmFourcc::Xrgb8888;

	fn new(card: &Card, width: u16, height: u16) -> Result<Self> {
		let memory = card.create_dumb_buffer(
			(width.into(), height.into()),
			Self::FORMAT,
			32,
		)?;
		let framebuffer = match card.add_framebuffer(&memory, 24, 32) {
			Ok(framebuffer) => framebuffer,
			Err(err) => {
				card.destroy_dumb_buffer(memory).ok();
				return Err(err.into());
			}
		};
		Self {
			memory,
			framebuffer,
		}
		.xok()
	}
}

impl Drop for KmsScreen {
	fn drop(&mut self) {
		// a screen unplugged or a seat lost has freed them already
		for buffer in &self.buffers {
			self.card.destroy_framebuffer(buffer.framebuffer).ok();
			self.card.destroy_dumb_buffer(buffer.memory).ok();
		}
		if let Some(pointer) = self.pointer.take() {
			self.set_pointer(None).ok();
			self.card.destroy_dumb_buffer(pointer).ok();
		}
	}
}

impl ScreenDevice for KmsScreen {
	fn mode(&self) -> ScreenMode {
		let (width, height) = self.mode.size();
		ScreenMode {
			size: UVec2::new(width.into(), height.into()),
			refresh_hz: self.mode.vrefresh(),
			physical_size: self.physical_size,
		}
	}

	fn stride(&self) -> usize { self.buffers[0].memory.pitch() as usize }

	fn map(
		&mut self,
		buffer: usize,
		write: &mut dyn FnMut(&mut [u8]),
	) -> Result {
		let mut memory = self
			.card
			.map_dumb_buffer(&mut self.buffers[buffer].memory)?;
		write(memory.as_mut());
		OK
	}

	fn start(&mut self, buffer: usize) -> Result {
		// a flip from before the seat went to another login session is no later one's
		self.flipped()?;
		self.card
			.set_crtc(
				self.crtc,
				Some(self.buffers[buffer].framebuffer),
				(0, 0),
				&[self.connector],
				Some(self.mode),
			)?
			.xok()
	}

	fn flip(&mut self, buffer: usize) -> Result {
		self.card
			.page_flip(
				self.crtc,
				self.buffers[buffer].framebuffer,
				PageFlipFlags::EVENT,
				None,
			)?
			.xok()
	}

	fn flipped(&mut self) -> Result<bool> {
		match self.card.receive_events() {
			Ok(mut events) => events
				.any(|event| matches!(event, Event::PageFlip(_)))
				.xok(),
			Err(err) if err.kind() == ErrorKind::WouldBlock => false.xok(),
			Err(err) => Err(err.into()),
		}
	}

	fn is_connected(&self) -> bool {
		self.card
			.get_connector(self.connector, false)
			.is_ok_and(|connector| {
				connector.state() == connector::State::Connected
			})
	}

	fn watched(&self) -> Result<Option<OwnedFd>> {
		self.card.as_fd().try_clone_to_owned()?.xsome().xok()
	}

	fn point(&mut self, tip: Option<IVec2>) -> Result {
		let is_shown = self.pointer.is_some();
		match tip {
			Some(tip) if is_shown => self.move_pointer(tip)?,
			Some(tip) => {
				let pointer = self.draw_pointer()?;
				self.set_pointer(Some(&pointer))?;
				self.pointer = Some(pointer);
				self.move_pointer(tip)?;
			}
			None => {
				self.set_pointer(None)?;
				if let Some(pointer) = self.pointer.take() {
					self.card.destroy_dumb_buffer(pointer)?;
				}
			}
		}
		OK
	}

	fn scanout(&self) -> Result<Scanout> {
		let ((.., columns), (.., rows)) =
			(self.mode.hsync(), self.mode.vsync());
		let pixels = columns as f64 * rows as f64;
		Scanout {
			card: self.card.as_fd().try_clone_to_owned()?,
			seat_events: self.card.0.seat().watched()?,
			plane: self.plane()?.into(),
			connector: self.connector.into(),
			// the clock is in thousands of pixels a second
			refresh_millihertz: (self.mode.clock() as f64 * 1e6 / pixels)
				.round() as u32,
		}
		.xok()
	}
}
