//! Two clients in a page, its panel a buffer in memory: scripted ones, whose
//! every pixel and event is known, and with [`real_clients`] programs of
//! others.
mod real_clients;
mod test_client;
mod test_desk;
use super::*;
use beet::exports::bevy::input::keyboard::Key;
use beet::exports::bevy::input::keyboard::KeyCode;
use beet::exports::bevy::input::mouse::MouseButton;
use beet::exports::bevy::math::IVec2;
use beet::exports::bevy::math::URect;
use beet::exports::bevy::math::UVec2;
use beet::exports::bevy::math::Vec2;
use beet::prelude::*;
use test_client::*;
use test_desk::*;

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
/// A pane of the panel, half of it.
const PANE: UVec2 = UVec2::new(120, 120);

/// Two windows side by side, each its client's color.
fn two() -> (Desk, Scripted, Scripted) {
	let mut desk = Desk::new();
	let red = desk.script("red", RED);
	let blue = desk.script("blue", BLUE);
	desk.open(&[&red.key, &blue.key]);
	(desk, red, blue)
}

/// A window is the size its client likes until a view holds its lease, and
/// that view's box from then on.
#[beet::test]
fn sizes_a_window_by_the_view_holding_its_lease() {
	let (mut desk, red, blue) = two();
	desk.frame(red.window).size().xpect_eq(UVec2::new(30, 20));
	desk.take(red.window);
	desk.until("red fills its pane", |desk| {
		desk.frame(red.window).size() == PANE
	});
	desk.frame(blue.window).size().xpect_eq(UVec2::new(30, 20));
	desk.settle();
	desk.pixel(119, 119).xpect_eq([255, 0, 0]);
	desk.pixel(125, 5).xpect_eq([0, 0, 255]);
	red.hear(
		&mut desk,
		|heard| matches!(heard, Heard::Configured { size, .. } if *size == PANE),
	);
	desk.world()
		.get::<WaylandWindow>(red.window)
		.unwrap()
		.clone()
		.xpect_eq(WaylandWindow {
			title: "red".into(),
			app_id: "test.client".into(),
		});
}

/// The keyboard is in the window of the focused view and no other, and a key
/// reaches that window's client alone.
#[beet::test]
fn types_into_the_focused_window_alone() {
	let (mut desk, red, blue) = two();
	desk.take(red.window);
	desk.take(blue.window);
	desk.press(KeyCode::KeyB, Key::Character("b".into()), "b");
	let is_b = |heard: &Heard| {
		heard
			== &Heard::Key {
				code: 48,
				is_pressed: false,
			}
	};
	let heard = blue.hear(&mut desk, is_b);
	heard
		.contains(&Heard::KeyboardEntered { menu: false })
		.xpect_true();
	let heard = red.order(&mut desk, Order::Fill(RED));
	heard.contains(&Heard::KeyboardLeft).xpect_true();
	heard.iter().any(is_b).xpect_false();
	// back again, by focus alone since the lease is still held
	let view = desk.view(red.window);
	desk.world().entity_mut(view).insert(Focus);
	desk.settle();
	red.hear(&mut desk, |heard| {
		heard == &Heard::KeyboardEntered { menu: false }
	});
	blue.hear(&mut desk, |heard| heard == &Heard::KeyboardLeft);
}

/// The pointer is where the client draws, whatever pane it is in.
#[beet::test]
fn translates_the_pointer() {
	let (mut desk, _red, blue) = two();
	desk.take(blue.window);
	desk.until("blue fills its pane", |desk| {
		desk.frame(blue.window).size() == PANE
	});
	desk.click(Vec2::new(130., 7.), MouseButton::Left);
	let heard = blue.hear(&mut desk, |heard| heard == &Heard::Pressed(0x110));
	heard
		.contains(&Heard::Pointed {
			menu: false,
			position: IVec2::new(10, 7),
		})
		.xpect_true();
}

/// A menu opens where its window says, takes the keyboard, is clicked in its
/// own place, slides in from the edge it would cross and is over once its
/// window is left.
#[beet::test]
fn places_a_menu_in_its_window() {
	let (mut desk, red, blue) = two();
	desk.take(blue.window);
	desk.take(red.window);
	desk.until("red fills its pane", |desk| {
		desk.frame(red.window).size() == PANE
	});
	let size = UVec2::new(40, 30);
	red.order(&mut desk, Order::OpenMenu {
		under: URect::new(10, 10, 50, 20),
		size,
		color: GREEN,
	});
	let position = IVec2::new(10, 20);
	let heard = red.hear(&mut desk, |heard| {
		heard == &Heard::KeyboardEntered { menu: true }
	});
	heard
		.contains(&Heard::MenuPlaced { position, size })
		.xpect_true();
	desk.until("the menu is painted", |desk| {
		desk.pixel(10, 20) == [0, 255, 0]
	});
	desk.pixel(49, 49).xpect_eq([0, 255, 0]);
	desk.pixel(9, 20).xpect_eq([255, 0, 0]);
	desk.pixel(50, 49).xpect_eq([255, 0, 0]);
	desk.world()
		.query::<(&ChildOf, &WaylandPopup)>()
		.iter(desk.app.world())
		.map(|(parent, popup)| (parent.parent(), popup.clone()))
		.collect::<Vec<_>>()
		.xpect_eq(vec![(red.window, WaylandPopup { position, size })]);
	desk.picture().xpect_file_snapshot_as("menu");
	desk.click(Vec2::new(12., 25.), MouseButton::Left);
	red.hear(&mut desk, |heard| heard == &Heard::Pressed(0x110))
		.contains(&Heard::Pointed {
			menu: true,
			position: IVec2::new(2, 5),
		})
		.xpect_true();
	let view = desk.view(blue.window);
	desk.world().entity_mut(view).insert(Focus);
	desk.settle();
	red.hear(&mut desk, |heard| heard == &Heard::MenuDone);
	desk.until("the menu is gone", |desk| desk.pixel(10, 20) == [255, 0, 0]);
	desk.world()
		.query::<&WaylandPopup>()
		.iter(desk.app.world())
		.count()
		.xpect_eq(0);
}

/// What a client draws over a buffer it was given back is never seen before
/// it is committed.
#[beet::test]
fn shows_no_buffer_reused_early() {
	let (mut desk, red, _blue) = two();
	for shade in 0..50 {
		let color = [shade, 100, 200, 255];
		red.order(&mut desk, Order::Fill(color));
		red.client.order(Order::Scribble(GREEN));
		let scribbled = red.hear(&mut desk, |heard| heard == &Heard::Done);
		scribbled.contains(&Heard::AskedToClose).xpect_false();
		desk.settle();
		desk.frame(red.window)
			.pixels()
			.chunks_exact(4)
			.all(|pixel| pixel == color)
			.xpect_true();
	}
}

/// Each window closes on its own: a view gone ends nothing, a window asked
/// to close is its client's to close, and a client is killed whole.
#[beet::test]
fn ends_a_view_a_window_and_a_client() {
	let (mut desk, red, blue) = two();
	desk.take(red.window);
	let view = desk.view(red.window);
	desk.world().entity_mut(view).despawn();
	desk.settle();
	desk.find_window(&red.key).xpect_some();

	desk.world()
		.with_state::<WaylandClientQuery, _>(|mut clients| {
			clients.close(&Caller::Package, &red.key)
		})
		.unwrap();
	red.hear(&mut desk, |heard| heard == &Heard::AskedToClose);
	// it was asked, no more
	desk.find_window(&red.key).xpect_some();
	red.client.order(Order::Exit);
	desk.until("red closes", |desk| desk.find_window(&red.key).is_none());

	desk.world()
		.with_state::<WaylandClientQuery, _>(|mut clients| {
			clients.kill(&Caller::Package, &blue.key)
		})
		.unwrap();
	desk.settle();
	desk.find_window(&blue.key).xpect_none();
	desk.world()
		.query::<&WaylandClient>()
		.iter(desk.app.world())
		.count()
		.xpect_eq(0);
}

/// A client crashing takes its own window alone, whose view says so, and the
/// focus moves to the window left, still drawn and told of its frames.
#[beet::test]
fn outlives_a_crash() {
	let (mut desk, red, blue) = two();
	desk.take(blue.window);
	desk.take(red.window);
	let [dead, live] =
		[red.window, blue.window].map(|window| desk.view(window));
	drop(red);
	desk.until("red is gone", |desk| {
		desk.world().get::<SubjectRef>(dead).is_none()
	});
	desk.settle();
	desk.world()
		.entity(dead)
		.get::<ElementStateMap>()
		.unwrap()
		.contains(&View::NO_SUBJECT)
		.xpect_true();
	desk.world().get::<Focus>(live).xpect_some();
	desk.world().get::<Focus>(dead).xpect_none();
	blue.order(&mut desk, Order::AskFrame);
	blue.hear(&mut desk, |heard| heard == &Heard::FrameShown);
	desk.press(KeyCode::KeyB, Key::Character("b".into()), "b");
	blue.hear(&mut desk, |heard| {
		heard
			== &Heard::Key {
				code: 48,
				is_pressed: true,
			}
	});
	blue.order(&mut desk, Order::Fill(GREEN));
	desk.until("blue turns green", |desk| desk.pixel(125, 5) == [0, 255, 0]);
	desk.picture().xpect_file_snapshot_as("crashed");
}

/// Another caller at the panel watches a window and can neither take its
/// lease, close it nor kill its client.
#[beet::test]
fn answers_its_owner_alone() {
	let (mut desk, red, _blue) = two();
	let other = Caller::Account(Did::parse("did:web:other.example").unwrap());
	let panel = desk.panel;
	desk.world()
		.entity_mut(panel)
		.insert(SurfaceCaller(other.clone()));
	desk.take(red.window);
	desk.world().get::<LeaseHolder>(red.window).xpect_none();
	desk.press(KeyCode::KeyB, Key::Character("b".into()), "b");
	red.order(&mut desk, Order::Fill(RED))
		.iter()
		.any(|heard| {
			matches!(heard, Heard::Key { .. } | Heard::KeyboardEntered { .. })
		})
		.xpect_false();
	desk.pixel(5, 5).xpect_eq([255, 0, 0]);
	desk.world()
		.with_state::<WaylandClientQuery, _>(|mut clients| {
			clients.close(&other, &red.key).xpect_err();
			clients.kill(&other, &red.key).xpect_err();
			clients.list(&other).xpect_empty();
			clients.list(&Caller::Package).len().xpect_eq(2);
		});
}

/// A window nobody views is told of no frame, so its client draws none.
#[beet::test]
fn paces_the_frames_of_a_window_in_view() {
	let mut desk = Desk::new();
	let red = desk.script("red", RED);
	red.order(&mut desk, Order::AskFrame);
	std::thread::sleep(ClientDisplay::FRAME * 2);
	desk.settle();
	red.order(&mut desk, Order::Fill(RED))
		.contains(&Heard::FrameShown)
		.xpect_false();
	desk.open(&[&red.key]);
	red.hear(&mut desk, |heard| heard == &Heard::FrameShown);
	let started = Instant::now();
	for _ in 0..4 {
		red.client.order(Order::AskFrame);
		red.hear(&mut desk, |heard| heard == &Heard::FrameShown);
	}
	(started.elapsed() >= ClientDisplay::FRAME * 3).xpect_true();
}

/// A client launched over a route is its caller's, who alone lists it, closes
/// its window and kills it, and only whoever the route is opened to launches.
#[beet::test]
fn works_over_routes() {
	const ROUTES: &str = r#"
<Route path="editor" {LaunchWaylandClient{command:"scripted", args:["editor", "255,0,0,255"], open:"signed-in"}}/>
<Route path="list" {ListWaylandClients{open:"signed-in"}}/>
<Route path="close" {CloseWaylandWindow{open:"signed-in"}}/>
<Route path="kill" {KillWaylandClient{open:"signed-in"}}/>
"#;
	let [alice, bob] = ["did:web:alice.example", "did:web:bob.example"]
		.map(|did| Caller::Account(Did::parse(did).unwrap()));
	let mut desk = Desk::new();
	let router = desk.route(ROUTES);
	desk.call(router, &Caller::Anonymous, "/editor")
		.0
		.xpect_eq(StatusCode::FORBIDDEN);

	let (status, launched) = desk.call(router, &alice, "/editor");
	status.xpect_eq(StatusCode::OK);
	let launched = MediaBytes::new_json(launched)
		.deserialize::<WaylandClientInfo>()
		.unwrap();
	desk.window(&launched.key);
	desk.call(router, &alice, "/list")
		.1
		.xpect_contains("test.client");
	desk.call(router, &bob, "/list").1.xpect_eq("[]");

	let paths =
		["close", "kill"].map(|verb| format!("/{verb}/{}", launched.key));
	for path in &paths {
		desk.call(router, &bob, path)
			.0
			.xpect_eq(StatusCode::NOT_FOUND);
	}
	for path in &paths {
		desk.call(router, &alice, path).0.xpect_eq(StatusCode::OK);
	}
	desk.settle();
	desk.find_window(&launched.key).xpect_none();
	desk.call(router, &alice, "/list").1.xpect_eq("[]");
}
