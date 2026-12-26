//! [`WaylandSurfacePixels`], a copy of what a Wayland surface last committed, and
//! the layers of a window painted from them.
use beet::exports::bevy::math::IRect;
use beet::exports::bevy::math::IVec2;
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
pub(super) struct WaylandSurfacePixels {
	/// In the surface's own units, zero while it shows nothing.
	size: UVec2,
	/// How many of its pixels are across and down one of those units.
	scale: u32,
	/// Rgba row by row, each color multiplied by its alpha as Wayland has it.
	pixels: Vec<u8>,
	/// The room its pixels take.
	_taken: Option<TakenPixels>,
	/// What changed since [`Self::take_damage`], in the surface's own units.
	damage: Vec<IRect>,
	/// Whether the last buffer committed was one, shown or not, rather than
	/// none, which is how a client hides a surface.
	is_attached: bool,
}

/// How many more bytes of pixels a client may have kept here, which its own
/// environment bounds nothing of: a buffer it shares may be larger than any
/// memory it holds, and two surfaces far apart make a window larger than both.
#[derive(Debug, Clone)]
pub(super) struct PixelAllowance(Arc<AtomicUsize>);

/// Bytes taken of a [`PixelAllowance`], given back as this drops.
#[derive(Debug)]
pub(super) struct TakenPixels {
	allowance: PixelAllowance,
	bytes: usize,
}

/// A surface where a window shows it, `origin` from the window's top left,
/// both in the units its client counts in.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct WaylandSurfaceLayer {
	pub surface: WlSurface,
	pub origin: IVec2,
	pub size: UVec2,
}

impl Default for PixelAllowance {
	fn default() -> Self { Self(Arc::new(AtomicUsize::new(Self::BYTES))) }
}

impl PixelAllowance {
	/// Eight windows filling a 4K screen, each kept as its surfaces and as
	/// its frame.
	const BYTES: usize = 2 * 8 * 3840 * 2160 * PixelFrame::BYTES_PER_PIXEL;

	/// Takes the bytes of `size` pixels, `None` where fewer are left.
	pub fn take(&self, size: UVec2) -> Option<TakenPixels> {
		let bytes = (size.x as usize)
			.saturating_mul(size.y as usize)
			.saturating_mul(PixelFrame::BYTES_PER_PIXEL);
		self.0
			.try_update(Ordering::Relaxed, Ordering::Relaxed, |left| {
				left.checked_sub(bytes)
			})
			.ok()?;
		TakenPixels {
			allowance: self.clone(),
			bytes,
		}
		.xsome()
	}
}

impl Drop for TakenPixels {
	fn drop(&mut self) {
		self.allowance.0.fetch_add(self.bytes, Ordering::Relaxed);
	}
}

impl WaylandSurfacePixels {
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

	/// Whether the client last gave the surface a buffer, not taking it away.
	pub fn is_attached(&self) -> bool { self.is_attached }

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
				pixels.is_attached = true;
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
			let source = ShmSource::new(start, len, data)?;
			let size = source.size / scale;
			let whole = IRect::from_corners(IVec2::ZERO, size.as_ivec2());
			let damage = if (self.size, self.scale) == (size, scale) {
				damage
					.into_iter()
					.map(|damage| Self::damaged(damage, scale as i32))
					.map(|rect| rect.intersect(whole))
					.filter(|rect| !rect.is_empty())
					.collect()
			} else {
				// what it showed is given back before more is taken
				*self = Self {
					is_attached: true,
					..default()
				};
				let taken = allowance.take(size * scale).ok_or_else(|| {
					bevyhow!(
						"a {} buffer is more than its client may show",
						source.size
					)
				})?;
				*self = Self {
					size,
					scale,
					pixels: vec![0; taken.bytes],
					_taken: Some(taken),
					damage: default(),
					is_attached: true,
				};
				vec![whole]
			};
			let damage = Self::bounded(damage);
			let width = (size.x * scale) as usize;
			for rect in damage.iter().map(|rect| rect.as_urect()) {
				let [min, max] = [rect.min * scale, rect.max * scale];
				for y in min.y..max.y {
					let row = y as usize * width;
					let start = (row + min.x as usize) * Self::BYTES_PER_PIXEL;
					let end = (row + max.x as usize) * Self::BYTES_PER_PIXEL;
					source.read_row(
						UVec2::new(min.x, y),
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

	/// Draws the surface, its top left at `origin`, over `rect` of a window
	/// `width` wide, whose pixels are `scale` to each of these units.
	fn draw_over(
		&self,
		origin: IVec2,
		rect: IRect,
		width: u32,
		scale: u32,
		under: &mut [u8],
	) {
		let shown = rect.intersect(IRect::from_corners(
			origin,
			origin.saturating_add(self.size.as_ivec2()),
		));
		if shown.is_empty() {
			return;
		}
		// each from its own top left, one in pixels of the window and the
		// other of the surface
		let onto = IRect::as_urect(&shown);
		let onto_min = onto.min * scale;
		let columns = onto.width() * scale;
		let from_min = (shown.min - origin).as_uvec2() * scale;
		let start = |place: UVec2, width: u32| {
			(place.y as usize * width as usize + place.x as usize)
				* Self::BYTES_PER_PIXEL
		};
		let bytes = columns as usize * Self::BYTES_PER_PIXEL;
		let mut resized = Vec::new();
		for y in 0..onto.height() * scale {
			let line = start(
				UVec2::new(0, (from_min.y + y) * self.scale / scale),
				self.size.x * self.scale,
			);
			let line = &self.pixels[line..];
			let row = match self.scale == scale {
				true => &line[start(UVec2::new(from_min.x, 0), 0)..][..bytes],
				// drawn for a screen of another scale, by the nearest pixel
				false => {
					resized.clear();
					resized.extend((0..columns).flat_map(|x| {
						let column = (from_min.x + x) * self.scale / scale;
						let pixel = start(UVec2::new(column, 0), 0);
						line[pixel..pixel + Self::BYTES_PER_PIXEL]
							.iter()
							.copied()
					}));
					&resized
				}
			};
			let place = start(onto_min + UVec2::new(0, y), width * scale);
			Self::draw_row(row, &mut under[place..place + bytes]);
		}
	}

	/// Whether nothing shows through any of `pixels`.
	fn is_opaque(pixels: &[u8]) -> bool {
		pixels
			.chunks_exact(Self::BYTES_PER_PIXEL)
			.fold(u8::MAX, |alpha, pixel| alpha & pixel[3])
			== u8::MAX
	}

	/// Draws a row of pixels over another.
	fn draw_row(over: &[u8], under: &mut [u8]) {
		// as most rows are, each then a copy
		if Self::is_opaque(over) {
			return under.copy_from_slice(over);
		}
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
		if Self::is_opaque(pixels) {
			return;
		}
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

impl WaylandSurfaceLayer {
	/// Where the window shows it.
	pub fn rect(&self) -> IRect {
		IRect::from_corners(
			self.origin,
			self.origin.saturating_add(self.size.as_ivec2()),
		)
	}

	/// What the surface changed since it was last asked, in the window's
	/// units.
	pub fn take_damage(&self) -> Vec<IRect> {
		with_states(&self.surface, |states| {
			WaylandSurfacePixels::of(states).take_damage()
		})
		.into_iter()
		.map(|rect| IRect {
			min: rect.min.saturating_add(self.origin),
			max: rect.max.saturating_add(self.origin),
		})
		.collect()
	}

	/// Paints `rect` of a window of `size` showing `layers`, the lowest first,
	/// onto its `pixels`, straight alpha rgba and `scale` to each unit.
	pub fn paint(
		layers: &[WaylandSurfaceLayer],
		rect: IRect,
		size: UVec2,
		scale: u32,
		pixels: &mut [u8],
	) {
		let bytes = |units: u32| {
			units as usize
				* scale as usize
				* WaylandSurfacePixels::BYTES_PER_PIXEL
		};
		let painted = rect.as_urect();
		let width = bytes(size.x);
		let [start, end] = [bytes(painted.min.x), bytes(painted.max.x)];
		let rows =
			(painted.min.y * scale) as usize..(painted.max.y * scale) as usize;
		for y in rows.clone() {
			pixels[y * width..][start..end].fill(0);
		}
		for layer in layers {
			with_states(&layer.surface, |states| {
				WaylandSurfacePixels::of(states).draw_over(
					layer.origin,
					rect,
					size.x,
					scale,
					pixels,
				)
			});
		}
		for y in rows {
			WaylandSurfacePixels::straighten(
				&mut pixels[y * width..][start..end],
			);
		}
	}
}

/// A client's buffer in memory it shares, copied out before it is looked at
/// since the client may write it meanwhile.
struct ShmSource {
	/// The first pixel.
	start: *const u8,
	/// The bytes from one row to the next.
	stride: usize,
	size: UVec2,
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
	) -> Result<Self> {
		let has_alpha = match data.format {
			wl_shm::Format::Argb8888 => true,
			wl_shm::Format::Xrgb8888 => false,
			format => bevybail!("a buffer of {format:?}, which is not offered"),
		};
		let [offset, stride, width, height] =
			[data.offset, data.stride, data.width, data.height]
				.map(|value| usize::try_from(value).unwrap_or(usize::MAX));
		let row = width.saturating_mul(WaylandSurfacePixels::BYTES_PER_PIXEL);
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
			size: UVec2::new(width as u32, height as u32),
			has_alpha,
		}
		.xok()
	}

	/// Reads the row from `place` on into `row` as rgba.
	fn read_row(&self, place: UVec2, row: &mut [u8]) {
		/// Read at once, where a row is as long.
		const BLOCK: usize = 64;
		let start = place.y as usize * self.stride
			+ place.x as usize * WaylandSurfacePixels::BYTES_PER_PIXEL;
		// SAFETY: `place` and `row` lie in `Self::size`, all of which
		// `Self::new` found in the pool, and no reference is made to memory
		// the client may write
		let read = |offset: usize| unsafe { self.start.add(start + offset) };
		let (blocks, rest) = row.as_chunks_mut::<BLOCK>();
		let rest_start = blocks.len() * BLOCK;
		for (index, block) in blocks.iter_mut().enumerate() {
			// SAFETY: as `read` says
			*block = unsafe {
				read(index * BLOCK).cast::<[u8; BLOCK]>().read_volatile()
			};
		}
		for (offset, byte) in rest.iter_mut().enumerate() {
			// SAFETY: as `read` says
			*byte = unsafe { read(rest_start + offset).read_volatile() };
		}
		// what shows through is meant to only where the format has it
		let opaque = if self.has_alpha {
			0
		} else {
			u32::from(u8::MAX) << 24
		};
		for pixel in row.as_chunks_mut::<4>().0 {
			// blue, green, red and alpha, the first the lowest
			let bgra = u32::from_le_bytes(*pixel);
			let rgba = (bgra & 0xff00_ff00)
				| ((bgra >> 16) & 0xff)
				| ((bgra & 0xff) << 16);
			*pixel = (rgba | opaque).to_le_bytes();
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;

	fn surface(size: UVec2, pixel: [u8; 4]) -> WaylandSurfacePixels {
		WaylandSurfacePixels {
			size,
			scale: 1,
			pixels: pixel.repeat((size.x * size.y) as usize),
			..default()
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
			2,
			1,
			&mut pixels,
		);
		surface(UVec2::new(2, 1), [128, 0, 0, 128]).draw_over(
			IVec2::ZERO,
			rect,
			2,
			1,
			&mut pixels,
		);
		WaylandSurfacePixels::straighten(&mut pixels);
		pixels.xpect_eq(vec![128, 0, 127, 255, 255, 0, 0, 128]);
	}

	/// Only what lies in the rectangle painted is drawn.
	#[beet::test]
	fn draws_what_is_asked() {
		let rect = IRect::from_corners(IVec2::ONE, IVec2::new(3, 3));
		let mut pixels = vec![0; 4 * 4 * 4];
		surface(UVec2::splat(2), [9, 9, 9, 255]).draw_over(
			IVec2::splat(2),
			rect,
			4,
			1,
			&mut pixels,
		);
		pixels
			.chunks_exact(4)
			.enumerate()
			.filter(|(_, pixel)| pixel[3] > 0)
			.map(|(index, _)| index)
			.collect::<Vec<_>>()
			.xpect_eq(vec![10]);
	}

	/// A surface drawn for one scale is as large in a window of another, and
	/// each of its pixels is one of a window of its own.
	#[beet::test]
	fn draws_at_any_scale() {
		let halves = |scale: u32| WaylandSurfacePixels {
			size: UVec2::ONE,
			scale,
			pixels: (0..scale * scale)
				.flat_map(|index| [index as u8, 0, 0, 255])
				.collect(),
			..default()
		};
		let drawn = |from: u32, onto: u32| {
			let mut pixels = vec![0; (2 * onto * onto * 4) as usize];
			halves(from).draw_over(
				IVec2::X,
				IRect::new(0, 0, 2, 1),
				2,
				onto,
				&mut pixels,
			);
			pixels
				.chunks_exact(4)
				.map(|pixel| (pixel[3] > 0).then_some(pixel[0]))
				.collect::<Vec<_>>()
		};
		drawn(1, 1).xpect_eq(vec![None, Some(0)]);
		drawn(2, 1).xpect_eq(vec![None, Some(0)]);
		let row = |left, right| [None, None, Some(left), Some(right)];
		drawn(1, 2).xpect_eq([row(0, 0), row(0, 0)].concat());
		drawn(2, 2).xpect_eq([row(0, 1), row(2, 3)].concat());
	}

	/// A row is read whole and as rgba, from any place on, its alpha only where
	/// the format has one.
	#[beet::test]
	fn reads_a_row() {
		// two rows of 20 pixels, a row longer than is read at once
		let memory = (0..160u8).collect::<Vec<_>>();
		let read = |format, place: UVec2| {
			let data = smithay::wayland::shm::BufferData {
				offset: 0,
				width: 20,
				height: 2,
				stride: 80,
				format,
			};
			let mut row = vec![0; (20 - place.x as usize) * 4];
			ShmSource::new(memory.as_ptr(), memory.len(), data)
				.unwrap()
				.read_row(place, &mut row);
			row
		};
		let expected = |from: u8, alpha: fn(u8) -> u8| {
			(from..from.next_multiple_of(80))
				.step_by(4)
				.flat_map(|blue| [blue + 2, blue + 1, blue, alpha(blue + 3)])
				.collect::<Vec<_>>()
		};
		read(wl_shm::Format::Argb8888, UVec2::new(1, 0))
			.xpect_eq(expected(4, |alpha| alpha));
		read(wl_shm::Format::Xrgb8888, UVec2::new(3, 1))
			.xpect_eq(expected(92, |_| 255));
	}

	/// What is taken is given back as it drops, and never more than is left.
	#[beet::test]
	fn takes_no_more_than_is_left() {
		let allowance = PixelAllowance::default();
		allowance.take(UVec2::MAX).xpect_none();
		let half = UVec2::new(3840 * 8, 2160);
		let taken = [allowance.take(half), allowance.take(half)];
		taken.iter().all(Option::is_some).xpect_true();
		allowance.take(UVec2::ONE).xpect_none();
		drop(taken);
		allowance.take(half).xpect_some();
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
			ShmSource::new(memory.as_ptr(), memory.len(), data).is_ok()
		};
		buffer(4, 4, 0).xpect_true();
		buffer(4, 4, 4).xpect_false();
		buffer(4, 5, 0).xpect_false();
		buffer(4, 4, -4).xpect_false();
	}
}
