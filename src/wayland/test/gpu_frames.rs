//! A program's frames on a gpu: what is shown of one, and what it costs.
use super::*;
use beet::exports::bevy::asset::RenderAssetUsages;
use beet::exports::bevy::camera::RenderTarget;
use beet::exports::bevy::image::Image;
use beet::exports::bevy::render::render_resource::TextureFormat;
use beet::exports::bevy::render::render_resource::TextureUsages;
use beet::exports::bevy::render::renderer::RenderAdapterInfo;
use beet::exports::bevy::render::view::screenshot::Screenshot;
use beet::exports::bevy::render::view::screenshot::ScreenshotCaptured;

/// The window measured, in pixels.
const WINDOW: UVec2 = UVec2::new(1280, 720);
/// How many frames each cost is the median of.
const FRAMES: usize = 60;

impl Desk {
	/// A desk whose panel is an image a gpu paints, a window of `pane` filling
	/// half of it.
	fn on_a_gpu(pane: UVec2) -> (Self, Handle<Image>) {
		let mut app = App::new();
		app.add_plugins((MinimalPlugins, SurfaceRenderPlugins));
		let panel = UVec2::new(pane.x * 2, pane.y);
		let mut desk = Self::of(app, panel, PixelFormat::Bgra8888);
		let mut image = Image::new_target_texture(
			panel.x,
			panel.y,
			TextureFormat::Bgra8UnormSrgb,
			None,
		);
		image.asset_usage = RenderAssetUsages::RENDER_WORLD;
		image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
		let surface = desk.panel;
		let world = desk.world();
		let image = world.resource_mut::<Assets<Image>>().add(image);
		world.entity_mut(surface).insert((
			SurfacePresenter::default(),
			SurfacePainter::Gpu,
			RenderTarget::Image(image.clone().into()),
		));
		(desk, image)
	}

	/// How many frames were handed to the gpu.
	fn frame_count(&mut self) -> u64 {
		let panel = self.panel;
		self.world()
			.get::<SurfacePresenter>(panel)
			.unwrap()
			.frame_count()
	}
}

/// A frame of a program is on the gpu what its client drew, and so is one of
/// which a part alone changed.
#[beet::test(timeout_ms = 60_000)]
#[ignore = "needs a gpu adapter: `just test-desktop-window`"]
fn shows_what_a_program_drew() {
	let (mut desk, image) = Desk::on_a_gpu(PANE);
	let red = desk.script("red", RED);
	desk.open(&[&red.key]);
	desk.take(desk.panel, red.window);
	desk.until("red fills its pane", |desk| {
		desk.frame(red.window).size() == PANE
	});
	red.order(&mut desk, Order::Fill(BLUE));
	desk.settle();
	let before = desk.frame_count();
	red.order(&mut desk, Order::Scribble(GREEN));
	red.order(&mut desk, Order::Touch(URect::new(20, 30, 40, 50)));
	desk.until("what changed is presented", |desk| {
		desk.frame_count() > before
	});

	let captured = Store::<Option<Vec<u8>>>::default();
	desk.world().spawn(Screenshot::image(image)).observe(
		move |ev: On<ScreenshotCaptured>| {
			captured.set(Some(
				ev.image
					.clone()
					.try_into_dynamic()
					.unwrap()
					.to_rgba8()
					.into_raw(),
			));
		},
	);
	desk.until("the gpu is read", |_| captured.get().is_some());
	let shown = captured.get().unwrap();
	let pixel = |x: usize, y: usize| {
		let start = (y * PANE.x as usize * 2 + x) * 4;
		<[u8; 4]>::try_from(&shown[start..start + 4]).unwrap()
	};
	pixel(20, 30).xpect_eq(GREEN);
	pixel(39, 49).xpect_eq(GREEN);
	pixel(40, 49).xpect_eq(BLUE);
	pixel(119, 119).xpect_eq(BLUE);
	let panel = desk.panel;
	desk.world()
		.get::<PixelBuffer>(panel)
		.unwrap()
		.xmap(|buffer| SurfacePainter::differences(buffer, &shown))
		.xpect_empty();
}

/// A commit's cost as it is served, what changed copied out of its client's
/// memory into the window's frame, and from its client being told to make it
/// until the page showing it is handed to the gpu, the adapter named. Nothing
/// paces a frame here, as a display does. Left in `target/desktop-costs.txt`.
#[beet::test(timeout_ms = 180_000)]
#[ignore = "needs a gpu adapter: `just test-desktop-window`"]
fn measures_a_frame() {
	let (mut desk, _image) = Desk::on_a_gpu(WINDOW);
	let blue = desk.script("blue", BLUE);
	desk.open(&[&blue.key]);
	desk.take(desk.panel, blue.window);
	desk.until("blue fills its pane", |desk| {
		desk.frame(blue.window).size() == WINDOW
	});
	blue.order(&mut desk, Order::Fill(BLUE));

	let adapter = desk.world().resource::<RenderAdapterInfo>();
	let mut report = format!(
		"a {}x{} window on {} ({:?})\n",
		WINDOW.x, WINDOW.y, adapter.name, adapter.device_type
	);
	let mut say = |what: &str, mut costs: Vec<Duration>| {
		costs.sort();
		report.push_str(&format!("{what}: {:?}\n", costs[FRAMES / 2]));
	};
	let parts = [
		("all of it", URect::from_corners(UVec2::ZERO, WINDOW)),
		("a line of it", URect::new(0, 0, WINDOW.x, 20)),
	];
	for (what, rect) in parts {
		let costs = (0..FRAMES)
			.map(|_| serve_cost(&mut desk, &blue, rect))
			.collect();
		say(&format!("serving a commit of {what}"), costs);
	}
	let rest = (0..FRAMES)
		.map(|_| {
			let started = Instant::now();
			desk.app.update();
			started.elapsed()
		})
		.collect();
	say("an update showing nothing new", rest);
	for (what, rect) in parts {
		let costs = (0..FRAMES)
			.map(|_| commit_cost(&mut desk, &blue, rect))
			.collect();
		say(&format!("a commit of {what} until shown"), costs);
	}
	eprintln!("{report}");
	fs_ext::write("target/desktop-costs.txt", report).unwrap();
}

/// How long the server takes over a commit of `rect`.
fn serve_cost(desk: &mut Desk, program: &Scripted, rect: URect) -> Duration {
	desk.settle();
	let window = program.window;
	let client = desk.world().get::<ChildOf>(window).unwrap().parent();
	let before = desk.frame(window).revision();
	program.client.order(Order::Touch(rect));
	// its client may be waiting on an answer of the server's before it is told
	for _ in 0..10 {
		std::thread::sleep(Duration::from_millis(10));
		let started = Instant::now();
		desk.world()
			.run_system_cached_with::<_, Result, _, _>(
				wayland_window::serve_client,
				client,
			)
			.unwrap()
			.unwrap();
		let cost = started.elapsed();
		if desk.frame(window).revision() != before {
			program.hear(desk, |heard| heard == &Heard::Done);
			return cost;
		}
	}
	panic!("a commit was never served");
}

/// How long until `rect` of a window is shown, from its client being told to
/// commit it.
fn commit_cost(desk: &mut Desk, program: &Scripted, rect: URect) -> Duration {
	desk.settle();
	let before = desk.frame_count();
	let started = Instant::now();
	program.client.order(Order::Touch(rect));
	while desk.frame_count() == before {
		if started.elapsed() > Duration::from_secs(10) {
			panic!("a commit was never shown");
		}
		desk.app.update();
	}
	let cost = started.elapsed();
	program.hear(desk, |heard| heard == &Heard::Done);
	cost
}
