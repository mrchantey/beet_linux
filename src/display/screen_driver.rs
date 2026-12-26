use crate::prelude::*;
use beet::exports::bevy::math::IRect;
use beet::exports::bevy::math::IVec2;
use beet::prelude::*;

/// Shows a [`PixelBuffer`] on a [`ScreenDevice`]: copies what changed into the
/// buffer not being shown, draws the pointer over it and flips to it.
///
/// Taking a surface's damage drains it and each of the two buffers misses what
/// the other was given, so what each has missed is kept here.
pub struct ScreenDriver {
	device: Box<dyn ScreenDevice>,
	/// Whether the screen shows a frame of this driver's.
	is_started: bool,
	/// The buffer last shown.
	shown: usize,
	/// Whether a flip to the other buffer is still to complete.
	is_flipping: bool,
	/// What each buffer has missed since it was last written.
	missed: [Vec<IRect>; 2],
	/// Whether anything has changed since the last frame shown.
	is_owed: bool,
	/// Where the pointer was drawn in the last frame.
	pointer: Option<IVec2>,
	frame_count: u64,
}

impl ScreenDriver {
	/// How many rectangles a buffer misses before they are held as the one
	/// around them all.
	const MAX_MISSED: usize = 32;

	/// A driver of `device`, whose first frame is the whole surface.
	pub fn new(device: Box<dyn ScreenDevice>) -> Self {
		let mut driver = Self {
			device,
			is_started: false,
			shown: 1,
			is_flipping: false,
			missed: default(),
			is_owed: false,
			pointer: None,
			frame_count: 0,
		};
		driver.restart();
		driver
	}

	/// The screen's mode.
	pub fn mode(&self) -> ScreenMode { self.device.mode() }

	/// The frames shown.
	pub fn frame_count(&self) -> u64 { self.frame_count }

	/// The device shown on.
	pub fn device(&self) -> &dyn ScreenDevice { &*self.device }

	/// Begins again, as on a screen another login session has used since: the next
	/// frame sets the mode and is the whole surface.
	pub fn restart(&mut self) {
		let screen = self.screen();
		self.is_started = false;
		self.is_flipping = false;
		self.missed = [vec![screen], vec![screen]];
		self.is_owed = true;
	}

	/// Shows `surface` where it has changed since the last frame, the pointer at
	/// `pointer` or hidden, answering whether a frame was shown. While the last
	/// is still to reach the screen, what changed is held for the next call.
	///
	/// ## Errors
	/// Errors where the device refuses, after which only [`Self::restart`] or
	/// dropping it is of use.
	pub fn show(
		&mut self,
		surface: &mut PixelBuffer,
		pointer: Option<IVec2>,
	) -> Result<bool> {
		// 1. the last flip, answered whatever else there is to do
		if self.is_flipping && self.device.flipped()? {
			self.is_flipping = false;
		}
		// a surface not yet laid out at the screen's size has its frame to come
		if surface.size() != self.mode().size
			|| surface.format() != PixelFormat::Bgra8888
		{
			return false.xok();
		}
		// 2. everything changed, missed by both buffers until each is written
		self.miss(surface.take_damage());
		if pointer != self.pointer {
			let scale = self.pointer_scale();
			let drawn = [self.pointer, pointer]
				.into_iter()
				.flatten()
				.map(|tip| PointerShape::rect(tip, scale))
				.collect();
			self.pointer = pointer;
			self.miss(drawn);
		}
		// one flip at a time
		if self.is_flipping || !self.is_owed {
			return false.xok();
		}
		// 3. the buffer not shown, brought up to date
		let next = 1 - self.shown;
		let missed = core::mem::take(&mut self.missed[next]);
		let (stride, scale) = (self.device.stride(), self.pointer_scale());
		self.device.map(next, &mut |bytes| {
			for &region in &missed {
				Self::copy(surface, region, bytes, stride);
			}
			if let Some(tip) = pointer {
				PointerShape::draw(bytes, stride, surface.size(), tip, scale);
			}
		})?;
		// 4. shown
		match self.is_started {
			false => self.device.start(next)?,
			true => self.device.flip(next)?,
		}
		self.is_flipping = self.is_started;
		self.is_started = true;
		self.shown = next;
		self.is_owed = false;
		self.frame_count += 1;
		true.xok()
	}

	/// The whole screen.
	fn screen(&self) -> IRect {
		IRect::from_corners(IVec2::ZERO, self.mode().size.as_ivec2())
	}

	fn pointer_scale(&self) -> i32 { self.mode().scale() as i32 }

	/// Holds `changed`, within the screen, as missed by both buffers.
	fn miss(&mut self, changed: Vec<IRect>) {
		let screen = self.screen();
		let changed = changed
			.into_iter()
			.map(|rect| rect.intersect(screen))
			.filter(|rect| !rect.is_empty())
			.collect::<Vec<_>>();
		if changed.is_empty() {
			return;
		}
		self.is_owed = true;
		for missed in &mut self.missed {
			missed.extend(&changed);
			if missed.len() > Self::MAX_MISSED {
				let around = missed
					.drain(..)
					.reduce(|around, rect| around.union(rect))
					.unwrap_or(screen);
				missed.push(around);
			}
		}
	}

	/// Copies `region` of the surface, whose rows are packed, into rows
	/// `stride` bytes apart.
	fn copy(
		surface: &PixelBuffer,
		region: IRect,
		bytes: &mut [u8],
		stride: usize,
	) {
		let pixel = PixelFormat::Bgra8888.bytes_per_pixel();
		let packed = surface.size().x as usize * pixel;
		let columns =
			region.min.x as usize * pixel..region.max.x as usize * pixel;
		for row in region.min.y as usize..region.max.y as usize {
			let source = row * packed;
			let target = row * stride;
			bytes[target + columns.start..target + columns.end]
				.copy_from_slice(
					&surface.bytes()
						[source + columns.start..source + columns.end],
				);
		}
	}
}

/// The arrow drawn where a seat's pointer is, since nothing beneath this process
/// draws one.
pub(super) struct PointerShape;

impl PointerShape {
	/// The arrow, `#` its outline and `.` its fill, its tip the first pixel.
	const ROWS: [&'static str; 17] = [
		"#           ",
		"##          ",
		"#.#         ",
		"#..#        ",
		"#...#       ",
		"#....#      ",
		"#.....#     ",
		"#......#    ",
		"#.......#   ",
		"#........#  ",
		"#.........# ",
		"#......#####",
		"#...#..#    ",
		"#..##...#   ",
		"#.#  #..#   ",
		"##   #...#  ",
		"      ###   ",
	];
	pub const SIZE: IVec2 = IVec2::new(12, 17);

	/// The pixels it covers with its tip at `tip`.
	fn rect(tip: IVec2, scale: i32) -> IRect {
		IRect::from_corners(tip, tip + Self::SIZE * scale)
	}

	/// Draws it on a screen of `size`, clipped to its edges.
	pub fn draw(
		bytes: &mut [u8],
		stride: usize,
		size: beet::exports::bevy::math::UVec2,
		tip: IVec2,
		scale: i32,
	) {
		let format = PixelFormat::Bgra8888;
		let covered = Self::rect(tip, scale)
			.intersect(IRect::from_corners(IVec2::ZERO, size.as_ivec2()));
		for y in covered.min.y..covered.max.y {
			for x in covered.min.x..covered.max.x {
				let cell = (IVec2::new(x, y) - tip) / scale;
				let color = match Self::ROWS[cell.y as usize].as_bytes()
					[cell.x as usize]
				{
					b'#' => [0; 3],
					b'.' => [255; 3],
					_ => continue,
				};
				let index =
					y as usize * stride + x as usize * format.bytes_per_pixel();
				format.write(&mut bytes[index..], color);
			}
		}
	}
}

#[cfg(test)]
mod test {
	use super::super::test_seat::*;
	use super::*;
	use beet::exports::bevy::math::UVec2;

	const SIZE: UVec2 = UVec2::new(40, 30);

	/// A surface of one box, moved by `left`, and the app painting it.
	fn surface(app: &mut App) -> (Entity, Entity) {
		let surface = app
			.world_mut()
			.spawn((
				PixelBuffer::new(SIZE, PixelFormat::Bgra8888),
				SurfaceRef::self_referential(),
				children![(Element::new("p"), children![Value::from("a")])],
			))
			.id();
		app.update();
		let text = app
			.world_mut()
			.query_filtered::<Entity, With<Value>>()
			.iter(app.world())
			.next()
			.unwrap();
		(surface, text)
	}

	fn app() -> App {
		let mut app = App::new();
		app.add_plugins((
			MinimalPlugins,
			PixelSurfacePlugin,
			BsxDefaultsPlugin,
		));
		app
	}

	fn show(
		app: &mut App,
		surface: Entity,
		driver: &mut ScreenDriver,
		pointer: Option<IVec2>,
	) -> bool {
		app.update();
		let mut buffer =
			app.world_mut().get_mut::<PixelBuffer>(surface).unwrap();
		driver.show(&mut buffer, pointer).unwrap()
	}

	/// Whether what the screen shows is what the surface holds.
	fn agrees(app: &App, surface: Entity, screen: &TestScreen) -> bool {
		app.world().get::<PixelBuffer>(surface).unwrap().bytes()
			== screen.shown().as_slice()
	}

	/// Every frame reaches the screen whole though each is given only what
	/// changed: rows padded, the two buffers alternating, a frame each apart.
	#[beet::test]
	fn each_buffer_catches_up_on_what_it_missed() {
		let mut app = app();
		let (surface, text) = surface(&mut app);
		let screen = TestScreen::new(SIZE);
		let mut driver = ScreenDriver::new(Box::new(screen.clone()));
		for (frame, letter) in ["a", "b", "c", "d", "e"].into_iter().enumerate()
		{
			app.world_mut().entity_mut(text).insert(Value::from(letter));
			show(&mut app, surface, &mut driver, None).xpect_true();
			screen.refresh();
			screen.shown_buffer().xpect_eq(Some(frame % 2));
			agrees(&app, surface, &screen).xpect_true();
		}
		// the padding of each row is the device's, never written
		screen.padding_is_untouched().xpect_true();
	}

	/// A page at rest shows no frame, though one of its buffers is behind.
	#[beet::test]
	fn rests_with_the_page() {
		let mut app = app();
		let (surface, text) = surface(&mut app);
		let screen = TestScreen::new(SIZE);
		let mut driver = ScreenDriver::new(Box::new(screen.clone()));
		show(&mut app, surface, &mut driver, None).xpect_true();
		app.world_mut().entity_mut(text).insert(Value::from("b"));
		show(&mut app, surface, &mut driver, None).xpect_true();
		screen.refresh();
		for _ in 0..3 {
			show(&mut app, surface, &mut driver, None).xpect_false();
		}
		driver.frame_count().xpect_eq(2);
	}

	/// What changes while a flip is pending is shown by the next frame.
	#[beet::test]
	fn holds_what_changes_during_a_flip() {
		let mut app = app();
		let (surface, text) = surface(&mut app);
		let screen = TestScreen::new(SIZE);
		let mut driver = ScreenDriver::new(Box::new(screen.clone()));
		show(&mut app, surface, &mut driver, None).xpect_true();
		for (letter, is_shown) in [("b", true), ("c", false), ("d", false)] {
			app.world_mut().entity_mut(text).insert(Value::from(letter));
			show(&mut app, surface, &mut driver, None).xpect_eq(is_shown);
		}
		screen.refresh();
		show(&mut app, surface, &mut driver, None).xpect_true();
		screen.refresh();
		agrees(&app, surface, &screen).xpect_true();
	}

	/// The pointer is drawn over the page, leaves no trail in either buffer and
	/// is clipped at the screen's edge.
	#[beet::test]
	fn the_pointer_leaves_no_trail() {
		let mut app = app();
		let (surface, _) = surface(&mut app);
		let screen = TestScreen::new(SIZE);
		let mut driver = ScreenDriver::new(Box::new(screen.clone()));
		for tip in [(2, 2), (20, 10), (38, 28), (-5, 4)] {
			let tip = IVec2::from(tip);
			show(&mut app, surface, &mut driver, Some(tip)).xpect_true();
			screen.refresh();
			agrees(&app, surface, &screen).xpect_false();
		}
		show(&mut app, surface, &mut driver, None).xpect_true();
		screen.refresh();
		agrees(&app, surface, &screen).xpect_true();
	}

	/// A screen another login session has used is set again and shown whole.
	#[beet::test]
	fn restarts_whole() {
		let mut app = app();
		let (surface, _) = surface(&mut app);
		let screen = TestScreen::new(SIZE);
		let mut driver = ScreenDriver::new(Box::new(screen.clone()));
		show(&mut app, surface, &mut driver, None).xpect_true();
		screen.scribble();
		agrees(&app, surface, &screen).xpect_false();
		driver.restart();
		show(&mut app, surface, &mut driver, None).xpect_true();
		screen.starts().xpect_eq(2);
		agrees(&app, surface, &screen).xpect_true();
	}

	/// A refusal is answered rather than taken for a frame.
	#[beet::test]
	fn a_refused_frame_errors() {
		let mut app = app();
		let (surface, _) = surface(&mut app);
		let screen = TestScreen::new(SIZE);
		let mut driver = ScreenDriver::new(Box::new(screen.clone()));
		screen.refuse(Some("permission denied"));
		app.update();
		let mut buffer =
			app.world_mut().get_mut::<PixelBuffer>(surface).unwrap();
		driver
			.show(&mut buffer, None)
			.unwrap_err()
			.to_string()
			.xpect_contains("permission denied");
	}
}
