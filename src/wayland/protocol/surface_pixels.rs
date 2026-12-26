//! [`SurfacePixels`], a copy of what a Wayland surface last committed, and
//! the layers of a window painted from them.
use beet::exports::bevy::math::IRect;
use beet::exports::bevy::math::IVec2;
use beet::exports::bevy::math::URect;
use beet::exports::bevy::math::UVec2;
use beet::prelude::*;
use smithay::reexports::wayland_server::protocol::wl_buffer::WlBuffer;
use smithay::reexports::wayland_server::protocol::wl_shm;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::wayland::compositor::BufferAssignment;
use smithay::wayland::compositor::Damage;
use smithay::wayland::compositor::SurfaceAttributes;
use smithay::wayland::compositor::SurfaceData;
use smithay::wayland::compositor::with_states;
use smithay::wayland::shm::with_buffer_contents;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;

/// The pixels of a Wayland surface, copied as it commits them so its buffer
/// is given back at once: what a client draws in a buffer it was handed back
/// is never seen before it commits it.
#[derive(Debug, Default)]
pub(super) struct SurfacePixels {
	/// In the surface's own units, zero while it shows nothing.
	size: UVec2,
	/// Rgba row by row, each color multiplied by its alpha as Wayland has it.
	pixels: Vec<u8>,
	/// Where the pixels were taken from.
	allowance: PixelAllowance,
	/// What changed since [`Self::take_damage`].
	damage: Vec<IRect>,
}

/// How many more bytes of pixels a client may have kept here, which its own
/// environment bounds nothing of: a buffer it shares may be larger than any
/// memory it holds.
#[derive(Debug, Clone)]
pub(super) struct PixelAllowance(Arc<AtomicUsize>);

/// A surface where a window shows it, `origin` from the window's top left.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct SurfaceLayer {
	pub surface: WlSurface,
	pub origin: IVec2,
	pub size: UVec2,
}

impl Default for PixelAllowance {
	fn default() -> Self { Self(Arc::new(AtomicUsize::new(Self::BYTES))) }
}

impl PixelAllowance {
	/// Eight windows filling a 4K screen.
	const BYTES: usize = 8 * 3840 * 2160 * PixelFrame::BYTES_PER_PIXEL;

	/// Takes `bytes`, returning whether that many were left.
	fn take(&self, bytes: usize) -> bool {
		self.0
			.try_update(Ordering::Relaxed, Ordering::Relaxed, |left| {
				left.checked_sub(bytes)
			})
			.is_ok()
	}

	fn give_back(&self, bytes: usize) {
		self.0.fetch_add(bytes, Ordering::Relaxed);
	}
}

impl Drop for SurfacePixels {
	fn drop(&mut self) { self.allowance.give_back(self.pixels.len()); }
}

impl SurfacePixels {
	/// Past this many rectangles, one around them all is copied and painted.
	const MAX_DAMAGE: usize = 8;
	const BYTES_PER_PIXEL: usize = PixelFrame::BYTES_PER_PIXEL;

	/// The pixels of the surface `states` are of.
	pub fn of(states: &SurfaceData) -> MutexGuard<'_, Self> {
		states
			.data_map
			.insert_if_missing_threadsafe(Mutex::<Self>::default);
		states
			.data_map
			.get::<Mutex<Self>>()
			.expect("just inserted")
			.lock()
			.unwrap_or_else(|poisoned| poisoned.into_inner())
	}

	/// The size shown, zero while the surface shows nothing.
	pub fn size(&self) -> UVec2 { self.size }

	/// Takes the buffer the surface last committed, if it has yet to, copying
	/// what it damaged and giving the buffer back.
	pub fn commit(states: &SurfaceData, allowance: &PixelAllowance) {
		let (assignment, damage, scale) = {
			let mut cached = states.cached_state.get::<SurfaceAttributes>();
			let attributes = cached.current();
			(
				attributes.buffer.take(),
				core::mem::take(&mut attributes.damage),
				attributes.buffer_scale.max(1) as u32,
			)
		};
		let mut pixels = Self::of(states);
		match assignment {
			Some(BufferAssignment::NewBuffer(buffer)) => {
				if let Err(err) =
					pixels.copy_buffer(&buffer, damage, scale, allowance)
				{
					debug!("a Wayland buffer was not shown: {err}");
				}
				buffer.release();
			}
			Some(BufferAssignment::Removed) => *pixels = default(),
			None => {}
		}
	}

	/// Copies what `damage` covers of `buffer`, all of it where its size
	/// changed.
	fn copy_buffer(
		&mut self,
		buffer: &WlBuffer,
		damage: Vec<Damage>,
		scale: u32,
		allowance: &PixelAllowance,
	) -> Result {
		with_buffer_contents(buffer, |start, len, data| -> Result {
			let source = ShmSource::new(start, len, data, scale)?;
			let size = source.size();
			let whole = IRect::from_corners(IVec2::ZERO, size.as_ivec2());
			let damage = if self.size == size {
				damage
					.into_iter()
					.map(|damage| Self::damaged(damage, scale as i32))
					.map(|rect| rect.intersect(whole))
					.filter(|rect| !rect.is_empty())
					.collect()
			} else {
				// what it showed is given back before more is taken
				*self = default();
				let bytes =
					size.x as usize * size.y as usize * Self::BYTES_PER_PIXEL;
				if !allowance.take(bytes) {
					bevybail!(
						"a {}x{} buffer is more than its client may show",
						size.x,
						size.y
					);
				}
				*self = Self {
					size,
					pixels: vec![0; bytes],
					allowance: allowance.clone(),
					damage: default(),
				};
				vec![whole]
			};
			let damage = Self::bounded(damage);
			let width = size.x as usize;
			for rect in damage.iter() {
				for y in rect.min.y..rect.max.y {
					let row = y as usize * width;
					let start =
						(row + rect.min.x as usize) * Self::BYTES_PER_PIXEL;
					let end =
						(row + rect.max.x as usize) * Self::BYTES_PER_PIXEL;
					source.read_row(
						UVec2::new(rect.min.x as u32, y as u32),
						&mut self.pixels[start..end],
					);
				}
			}
			self.damage.extend(damage);
			self.damage = Self::bounded(core::mem::take(&mut self.damage));
			OK
		})?
	}

	/// The rectangles of `damage`, or one around them all where they are many,
	/// a client being free to name the same pixels any number of times.
	pub fn bounded(damage: Vec<IRect>) -> Vec<IRect> {
		match damage.len() > Self::MAX_DAMAGE {
			true => damage
				.into_iter()
				.reduce(|around, rect| around.union(rect))
				.into_iter()
				.collect(),
			false => damage,
		}
	}

	/// What `damage` covers in the surface's own units, `scale` buffer pixels
	/// to each.
	fn damaged(damage: Damage, scale: i32) -> IRect {
		// a client may damage as much as the protocol can say
		match damage {
			Damage::Surface(rect) => IRect {
				min: IVec2::new(rect.loc.x, rect.loc.y),
				max: IVec2::new(
					rect.loc.x.saturating_add(rect.size.w),
					rect.loc.y.saturating_add(rect.size.h),
				),
			},
			Damage::Buffer(rect) => IRect {
				min: IVec2::new(
					rect.loc.x.div_euclid(scale),
					rect.loc.y.div_euclid(scale),
				),
				max: IVec2::new(
					rect.loc
						.x
						.saturating_add(rect.size.w)
						.saturating_add(scale - 1)
						.div_euclid(scale),
					rect.loc
						.y
						.saturating_add(rect.size.h)
						.saturating_add(scale - 1)
						.div_euclid(scale),
				),
			},
		}
	}

	/// What changed since this was last asked.
	pub fn take_damage(&mut self) -> Vec<IRect> {
		core::mem::take(&mut self.damage)
	}

	/// Draws the surface, its top left at `origin`, over the pixels of `rect`,
	/// both of one window.
	fn draw_over(&self, origin: IVec2, rect: IRect, under: &mut [u8]) {
		let shown = rect.intersect(IRect::from_corners(
			origin,
			origin + self.size.as_ivec2(),
		));
		if shown.is_empty() {
			return;
		}
		let bytes = shown.width() as usize * Self::BYTES_PER_PIXEL;
		let start = |place: IVec2, width: i32| {
			(place.y * width + place.x) as usize * Self::BYTES_PER_PIXEL
		};
		for y in shown.min.y..shown.max.y {
			let place = IVec2::new(shown.min.x, y);
			let from = start(place - origin, self.size.x as i32);
			let onto = start(place - rect.min, rect.width());
			Self::draw_row(
				&self.pixels[from..from + bytes],
				&mut under[onto..onto + bytes],
			);
		}
	}

	/// Draws a row of pixels over another.
	fn draw_row(over: &[u8], under: &mut [u8]) {
		for (over, under) in over
			.chunks_exact(Self::BYTES_PER_PIXEL)
			.zip(under.chunks_exact_mut(Self::BYTES_PER_PIXEL))
		{
			match over[3] {
				u8::MAX => under.copy_from_slice(over),
				0 => {}
				alpha => {
					let shows = u32::from(u8::MAX - alpha);
					for (over, under) in over.iter().zip(under.iter_mut()) {
						// a client may break the rule that no color passes its
						// alpha
						let below = (u32::from(*under) * shows + 127) / 255;
						*under = (u32::from(*over) + below).min(255) as u8;
					}
				}
			}
		}
	}

	/// Undoes the multiplication by alpha.
	fn straighten(pixels: &mut [u8]) {
		for pixel in pixels
			.chunks_exact_mut(Self::BYTES_PER_PIXEL)
			.filter(|pixel| !matches!(pixel[3], 0 | u8::MAX))
		{
			let alpha = u32::from(pixel[3]);
			for color in pixel.iter_mut().take(3) {
				*color = ((u32::from(*color) * 255 + alpha / 2) / alpha)
					.min(255) as u8;
			}
		}
	}
}

impl SurfaceLayer {
	/// Where the window shows it.
	pub fn rect(&self) -> IRect {
		IRect::from_corners(self.origin, self.origin + self.size.as_ivec2())
	}

	/// What the surface changed since it was last asked, in the window's
	/// units.
	pub fn take_damage(&self) -> Vec<IRect> {
		with_states(&self.surface, |states| {
			SurfacePixels::of(states).take_damage()
		})
		.into_iter()
		.map(|rect| IRect {
			min: rect.min + self.origin,
			max: rect.max + self.origin,
		})
		.collect()
	}

	/// The pixels of `rect` of a window showing `layers`, the lowest first,
	/// as straight alpha rgba.
	pub fn paint(layers: &[SurfaceLayer], rect: URect) -> Vec<u8> {
		let size = rect.size();
		let mut pixels = vec![
			0;
			(size.x * size.y) as usize
				* SurfacePixels::BYTES_PER_PIXEL
		];
		for layer in layers {
			with_states(&layer.surface, |states| {
				SurfacePixels::of(states).draw_over(
					layer.origin,
					rect.as_irect(),
					&mut pixels,
				)
			});
		}
		SurfacePixels::straighten(&mut pixels);
		pixels
	}
}

/// A client's buffer in memory it shares, read a pixel at a time since it may
/// write it meanwhile.
struct ShmSource {
	/// The first pixel.
	start: *const u8,
	/// The bytes from one row to the next.
	stride: usize,
	/// In buffer pixels.
	buffer_size: UVec2,
	/// How many buffer pixels each pixel read stands for, each way.
	scale: u32,
	/// Whether its alpha means anything.
	has_alpha: bool,
}

impl ShmSource {
	/// The buffer `data` describes in the `len` bytes at `pool`.
	///
	/// # Errors
	/// Errors where it leaves the pool or is of a format never offered.
	fn new(
		pool: *const u8,
		len: usize,
		data: smithay::wayland::shm::BufferData,
		scale: u32,
	) -> Result<Self> {
		let has_alpha = match data.format {
			wl_shm::Format::Argb8888 => true,
			wl_shm::Format::Xrgb8888 => false,
			format => bevybail!("a buffer of {format:?}, which is not offered"),
		};
		let [offset, stride, width, height] =
			[data.offset, data.stride, data.width, data.height]
				.map(|value| usize::try_from(value).unwrap_or(usize::MAX));
		let row = width.saturating_mul(SurfacePixels::BYTES_PER_PIXEL);
		let end = height
			.saturating_sub(1)
			.saturating_mul(stride)
			.saturating_add(row)
			.saturating_add(offset);
		if row > stride || end > len {
			bevybail!("a buffer leaves the memory it is shared in");
		}
		Self {
			// SAFETY: `offset` lies in the pool, as `end` does
			start: unsafe { pool.add(offset) },
			stride,
			buffer_size: UVec2::new(width as u32, height as u32),
			scale,
			has_alpha,
		}
		.xok()
	}

	/// How many pixels are read of it.
	fn size(&self) -> UVec2 { self.buffer_size / self.scale }

	/// Reads the row from `place` on into `row` as rgba.
	fn read_row(&self, place: UVec2, row: &mut [u8]) {
		let line = (place.y * self.scale) as usize * self.stride;
		for (x, pixel) in (place.x..)
			.zip(row.chunks_exact_mut(SurfacePixels::BYTES_PER_PIXEL))
		{
			let column =
				(x * self.scale) as usize * SurfacePixels::BYTES_PER_PIXEL;
			// SAFETY: `place` and `row` lie in `Self::size`, all of which
			// `Self::new` found in the pool, and no reference is made to
			// memory the client may write
			let [blue, green, red, alpha] = unsafe {
				self.start
					.add(line + column)
					.cast::<[u8; 4]>()
					.read_volatile()
			};
			let alpha = if self.has_alpha { alpha } else { u8::MAX };
			pixel.copy_from_slice(&[red, green, blue, alpha]);
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;

	fn surface(size: UVec2, pixel: [u8; 4]) -> SurfacePixels {
		SurfacePixels {
			size,
			pixels: pixel.repeat((size.x * size.y) as usize),
			damage: default(),
			// what is given back is this one's own
			allowance: default(),
		}
	}

	/// Half transparent red over blue is purple, and over nothing is the red
	/// it was before its alpha was multiplied in.
	#[beet::test]
	fn draws_through_alpha() {
		let rect = IRect::from_corners(IVec2::ZERO, IVec2::new(2, 1));
		let mut pixels = vec![0; 8];
		surface(UVec2::ONE, [0, 0, 255, 255]).draw_over(
			IVec2::ZERO,
			rect,
			&mut pixels,
		);
		surface(UVec2::new(2, 1), [128, 0, 0, 128]).draw_over(
			IVec2::ZERO,
			rect,
			&mut pixels,
		);
		SurfacePixels::straighten(&mut pixels);
		pixels.xpect_eq(vec![128, 0, 127, 255, 255, 0, 0, 128]);
	}

	/// Only what lies in the rectangle painted is drawn.
	#[beet::test]
	fn draws_what_is_asked() {
		let rect = IRect::from_corners(IVec2::ONE, IVec2::new(3, 3));
		let mut pixels = vec![0; 16];
		surface(UVec2::splat(2), [9, 9, 9, 255]).draw_over(
			IVec2::splat(2),
			rect,
			&mut pixels,
		);
		pixels
			.chunks_exact(4)
			.map(|pixel| pixel[3] > 0)
			.collect::<Vec<_>>()
			.xpect_eq(vec![false, false, false, true]);
	}

	/// A buffer a client says is larger than what it shares is refused.
	#[beet::test]
	fn refuses_a_buffer_past_its_memory() {
		let memory = [0u8; 64];
		let buffer = |width, height, offset| {
			let data = smithay::wayland::shm::BufferData {
				offset,
				width,
				height,
				stride: width * 4,
				format: wl_shm::Format::Argb8888,
			};
			ShmSource::new(memory.as_ptr(), memory.len(), data, 1).is_ok()
		};
		buffer(4, 4, 0).xpect_true();
		buffer(4, 4, 4).xpect_false();
		buffer(4, 5, 0).xpect_false();
		buffer(4, 4, -4).xpect_false();
	}
}
