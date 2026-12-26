//! What a frame of a program costs on its way to a gpu, measured.
use super::*;
use beet::exports::bevy::asset::RenderAssetUsages;
use beet::exports::bevy::camera::RenderTarget;
use beet::exports::bevy::image::Image;
use beet::exports::bevy::render::render_resource::TextureFormat;
use beet::exports::bevy::render::renderer::RenderAdapterInfo;

/// The window measured, in pixels.
const WINDOW: UVec2 = UVec2::new(1280, 720);
/// How many frames each cost is the median of.
const FRAMES: usize = 60;

/// A frame's cost as it is copied out of its client's memory, and from its
/// commit until the page showing it is handed to the gpu, the adapter named.
/// Nothing paces a frame here, as a display does. Left in
/// `target/desktop-costs.txt`.
#[beet::test(timeout_ms = 180_000)]
#[ignore = "needs a gpu adapter: `just test-desktop-window`"]
fn measures_a_frame() {
	let mut app = App::new();
	app.add_plugins((MinimalPlugins, SurfaceRenderPlugins));
	// a pane is half of its panel
	let panel = UVec2::new(WINDOW.x * 2, WINDOW.y);
	let mut desk = Desk::of(app, panel, PixelFormat::Bgra8888);
	let surface = desk.panel;
	let mut image = Image::new_target_texture(
		panel.x,
		panel.y,
		TextureFormat::Bgra8UnormSrgb,
		None,
	);
	image.asset_usage = RenderAssetUsages::RENDER_WORLD;
	let world = desk.world();
	let image = world.resource_mut::<Assets<Image>>().add(image);
	world.entity_mut(surface).insert((
		SurfacePresenter::default(),
		SurfacePainter::Gpu,
		RenderTarget::Image(image.into()),
	));
	let blue = desk.script("blue", BLUE);
	desk.open(&[&blue.key]);
	desk.take(blue.window);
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
		let costs = copy_costs(rect);
		say(&format!("copying {what}"), costs);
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

/// What writing `rect` of a [`WINDOW`] costs, the frame before it still shown
/// as each is written.
fn copy_costs(rect: URect) -> Vec<Duration> {
	let pixels = vec![200; rect.size().element_product() as usize * 4];
	let mut frame = PixelFrame::filled(WINDOW, BLUE);
	let mut shown = frame.clone();
	let costs = (0..FRAMES)
		.map(|_| {
			let started = Instant::now();
			frame.copy_from(rect, &pixels).unwrap();
			let cost = started.elapsed();
			shown = frame.clone();
			cost
		})
		.collect();
	drop(shown);
	costs
}

/// How long until `rect` of a window is shown, from its client being told to
/// commit it.
fn commit_cost(desk: &mut Desk, client: &Scripted, rect: URect) -> Duration {
	let surface = desk.panel;
	let frame_count = |desk: &mut Desk| {
		desk.world()
			.get::<SurfacePresenter>(surface)
			.unwrap()
			.frame_count()
	};
	desk.settle();
	let before = frame_count(desk);
	let started = Instant::now();
	client.client.order(Order::Touch(rect));
	while frame_count(desk) == before {
		if started.elapsed() > Duration::from_secs(10) {
			panic!("a commit was never shown");
		}
		desk.app.update();
	}
	let cost = started.elapsed();
	client.hear(desk, |heard| heard == &Heard::Done);
	cost
}
