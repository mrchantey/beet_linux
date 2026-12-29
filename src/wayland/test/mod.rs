//! Two clients in a page, its panel a buffer in memory: scripted ones, whose
//! every pixel and event is known, and with [`real_clients`] programs of
//! others.
#[cfg(feature = "desktop")]
mod desktop;
#[cfg(any(feature = "desktop", feature = "login_session"))]
mod desktop_host;
#[cfg(feature = "desktop")]
mod gpu_frames;
#[cfg(feature = "login_session")]
mod login_session;
mod real_clients;
pub mod test_client;
mod test_desk;
use super::*;
use beet::exports::bevy::input::ButtonState;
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
	desk.take(desk.panel, red.window);
	desk.until("red fills its pane", |desk| {
		desk.frame(red.window).size() == PANE
	});
	desk.frame(blue.window).size().xpect_eq(UVec2::new(30, 20));
	desk.settle();
	desk.picture().pixel(119, 119).xpect_eq(RED);
	desk.picture().pixel(125, 5).xpect_eq(BLUE);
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
	desk.take(desk.panel, red.window);
	desk.take(desk.panel, blue.window);
	desk.press(desk.panel, KeyCode::KeyB, Key::Character("b".into()), "b");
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
	let view = desk.view(desk.panel, red.window);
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
	desk.take(desk.panel, blue.window);
	desk.until("blue fills its pane", |desk| {
		desk.frame(blue.window).size() == PANE
	});
	desk.click(desk.panel, Vec2::new(130., 7.), MouseButton::Left);
	let heard = blue.hear(&mut desk, |heard| heard == &Heard::Pressed(0x110));
	heard
		.contains(&Heard::Pointed {
			menu: false,
			position: IVec2::new(10, 7),
		})
		.xpect_true();
	// and nowhere once it is off that pane
	desk.hover(desk.panel, Vec2::new(5., 7.));
	blue.hear(&mut desk, |heard| heard == &Heard::PointerLeft);
}

/// A screen of twice the pixels shows a window as large as the page around
/// it, sharp once its client draws them all, and its menu and its pointer
/// where the client has them.
#[beet::test]
fn draws_at_the_scale_of_its_surface() {
	let mut desk = Desk::new();
	let red = desk.script("red", RED);
	desk.rescale(2.);
	desk.open(&[&red.key]);
	desk.take(desk.panel, red.window);
	// told before its size, which it would else draw at the scale it was
	let size = PANE / 2;
	let told = red.hear(&mut desk, |heard| {
		heard
			== &Heard::Configured {
				size,
				is_active: true,
			}
	});
	told.contains(&Heard::Scaled(2)).xpect_true();
	// a client drawing at no scale but its own fills it all the same
	desk.until("red fills its pane", |desk| {
		desk.frame(red.window).size() == PANE
	});
	desk.settle();
	desk.picture().pixel(0, 0).xpect_eq(RED);
	desk.picture().pixel(119, 119).xpect_eq(RED);
	// a window's own positions are css pixels
	desk.click(desk.panel, Vec2::new(50.5, 20.5), MouseButton::Left);
	red.hear(&mut desk, |heard| heard == &Heard::Pressed(0x110))
		.contains(&Heard::Pointed {
			menu: false,
			position: IVec2::new(50, 20),
		})
		.xpect_true();
	// and one drawing at the screen's has each pixel of it
	red.order(&mut desk, Order::Redraw {
		scale: 2,
		color: BLUE,
	});
	desk.until("each pixel is its own", |desk| {
		desk.picture().pixel(118, 119) == BLUE
	});
	desk.picture().pixel(119, 119).xpect_eq([255; 4]);
	let changed = URect::new(20, 20, 40, 40);
	red.order(&mut desk, Order::Scribble(GREEN));
	red.order(&mut desk, Order::Touch(changed));
	desk.until("what changed is painted", |desk| {
		desk.picture().pixel(20, 20) == GREEN
	});
	desk.picture().pixel(38, 39).xpect_eq(GREEN);
	desk.picture().pixel(40, 39).xpect_eq(BLUE);
	red.client.order(Order::OpenMenu {
		under: URect::new(5, 5, 25, 10),
		size: UVec2::new(20, 15),
		color: RED,
	});
	desk.until("the menu is painted", |desk| {
		desk.picture().pixel(10, 20) == RED
	});
	desk.picture().pixel(49, 49).xpect_eq(RED);
	desk.world()
		.query::<&WaylandPopup>()
		.single(desk.app.world())
		.unwrap()
		.clone()
		.xpect_eq(WaylandPopup {
			position: IVec2::new(10, 20),
			size: UVec2::new(40, 30),
		});
	// a screen of half the pixels has as many as the window was told of
	// before, so the size it hears next is that
	desk.rescale(1.);
	red.hear(&mut desk, |heard| heard == &Heard::Scaled(1));
	red.hear(
		&mut desk,
		|heard| matches!(heard, Heard::Configured { size, .. } if *size == PANE),
	);
}

/// A client's windows on screens of two scales each fill their pane at once,
/// its screen having the larger scale for as long as that window is open.
#[beet::test]
fn draws_two_windows_at_two_scales() {
	let mut desk = Desk::new();
	let red = desk.script("red", RED);
	desk.open(&[&red.key]);
	desk.take(desk.panel, red.window);
	red.order(&mut desk, Order::OpenAnother(BLUE));
	let mut another = None;
	desk.until("the other opens", |desk| {
		another = desk
			.world()
			.query_filtered::<(Entity, &Subject), With<WaylandWindow>>()
			.iter(desk.app.world())
			.find(|(window, _)| *window != red.window)
			.map(|(window, subject)| (window, subject.key.clone()));
		another.is_some()
	});
	let (another, key) = another.unwrap();
	let near = desk.turn_to_another(2.);
	desk.open(&[&key]);
	desk.take(desk.panel, another);
	red.hear(&mut desk, |heard| heard == &Heard::Scaled(2));
	desk.until("each fills its pane", |desk| {
		[red.window, another]
			.into_iter()
			.all(|window| desk.frame(window).size() == PANE)
			&& desk.picture().pixel(119, 119) == BLUE
	});
	desk.panel = near;
	desk.picture().pixel(119, 119).xpect_eq(RED);
	red.client.order(Order::CloseAnother);
	red.hear(&mut desk, |heard| heard == &Heard::Scaled(1));
	red.order(&mut desk, Order::Fill(GREEN));
	desk.until("the one left is drawn", |desk| {
		desk.picture().pixel(119, 119) == GREEN
	});
}

/// A menu opens where its window says, takes the keyboard, is clicked in its
/// own place and is over once its window is left.
#[beet::test]
fn places_a_menu_in_its_window() {
	let (mut desk, red, blue) = two();
	desk.take(desk.panel, blue.window);
	desk.take(desk.panel, red.window);
	desk.until("red fills its pane", |desk| {
		desk.frame(red.window).size() == PANE
	});
	let size = UVec2::new(40, 30);
	red.client.order(Order::OpenMenu {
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
		desk.picture().pixel(10, 20) == GREEN
	});
	desk.picture().pixel(49, 49).xpect_eq(GREEN);
	desk.picture().pixel(9, 20).xpect_eq(RED);
	desk.picture().pixel(50, 49).xpect_eq(RED);
	desk.world()
		.query::<(&ChildOf, &WaylandPopup)>()
		.iter(desk.app.world())
		.map(|(parent, popup)| (parent.parent(), popup.clone()))
		.collect::<Vec<_>>()
		.xpect_eq(vec![(red.window, WaylandPopup { position, size })]);
	desk.picture().xpect_file_snapshot_as("menu");
	desk.click(desk.panel, Vec2::new(12., 25.), MouseButton::Left);
	red.hear(&mut desk, |heard| heard == &Heard::Pressed(0x110))
		.contains(&Heard::Pointed {
			menu: true,
			position: IVec2::new(2, 5),
		})
		.xpect_true();
	let view = desk.view(desk.panel, blue.window);
	desk.world().entity_mut(view).insert(Focus);
	desk.settle();
	red.hear(&mut desk, |heard| heard == &Heard::MenuDone);
	desk.until("the menu is gone", |desk| {
		desk.picture().pixel(10, 20) == RED
	});
	desk.world()
		.query::<&WaylandPopup>()
		.iter(desk.app.world())
		.count()
		.xpect_eq(0);
}

/// A menu opened from a menu is placed by it, above it and beneath its window,
/// and both are over once that is left.
#[beet::test]
fn stacks_a_menu_on_a_menu() {
	let (mut desk, red, blue) = two();
	desk.take(desk.panel, blue.window);
	desk.take(desk.panel, red.window);
	desk.until("red fills its pane", |desk| {
		desk.frame(red.window).size() == PANE
	});
	let sizes = [UVec2::new(40, 30), UVec2::new(20, 15)];
	red.client.order(Order::OpenMenu {
		under: URect::new(10, 10, 50, 20),
		size: sizes[0],
		color: GREEN,
	});
	red.client.order(Order::OpenMenu {
		under: URect::new(30, 0, 40, 10),
		size: sizes[1],
		color: BLUE,
	});
	desk.until("the second menu is painted", |desk| {
		desk.picture().pixel(59, 44) == BLUE
	});
	// over the first where both are
	desk.picture().pixel(40, 30).xpect_eq(BLUE);
	desk.picture().pixel(39, 30).xpect_eq(GREEN);
	desk.picture().pixel(40, 29).xpect_eq(GREEN);
	desk.picture().pixel(60, 44).xpect_eq(RED);
	let mut popups = desk
		.world()
		.query::<(&ChildOf, &WaylandPopup)>()
		.iter(desk.app.world())
		.map(|(parent, popup)| (parent.parent(), popup.clone()))
		.collect::<Vec<_>>();
	popups.sort_by_key(|(_, popup)| popup.position.x);
	popups.xpect_eq(vec![
		(red.window, WaylandPopup {
			position: IVec2::new(10, 20),
			size: sizes[0],
		}),
		(red.window, WaylandPopup {
			position: IVec2::new(40, 30),
			size: sizes[1],
		}),
	]);
	let view = desk.view(desk.panel, blue.window);
	desk.world().entity_mut(view).insert(Focus);
	desk.settle();
	for _ in 0..2 {
		red.hear(&mut desk, |heard| heard == &Heard::MenuDone);
	}
	desk.until("both menus are gone", |desk| {
		desk.picture().pixel(40, 30) == RED
			&& desk.picture().pixel(10, 20) == RED
	});
}

/// A menu slides in from the edge it would cross, where it is told to go and
/// as its window shrinks, moving once its client has drawn it there, and one
/// its client keeps open is shown no longer than it should be.
#[beet::test]
fn keeps_a_menu_in_its_window() {
	let (mut desk, red, blue) = two();
	desk.take(desk.panel, red.window);
	desk.until("red fills its pane", |desk| {
		desk.frame(red.window).size() == PANE
	});
	let size = UVec2::new(40, 30);
	let corner = URect::new(100, 100, 120, 110);
	let placed = |x, y| {
		let position = IVec2::new(x, y);
		move |heard: &Heard| heard == &Heard::MenuPlaced { position, size }
	};
	red.client.order(Order::OpenMenu {
		under: corner,
		size,
		color: GREEN,
	});
	red.hear(&mut desk, placed(80, 90));
	desk.until("the menu is in the corner", |desk| {
		desk.picture().pixel(119, 119) == GREEN
	});
	desk.picture().pixel(79, 119).xpect_eq(RED);
	let panel = desk.panel;
	desk.world()
		.entity_mut(panel)
		.insert(PixelBuffer::new(UVec2::new(200, 120), PixelFormat::Rgb888));
	red.hear(&mut desk, placed(60, 90));
	desk.until("the menu is in the nearer corner", |desk| {
		desk.picture().pixel(99, 119) == GREEN
			&& desk.picture().pixel(59, 119) == RED
	});
	red.client.order(Order::MoveMenu {
		under: URect::new(0, 100, 20, 110),
		size,
	});
	red.hear(&mut desk, placed(0, 90));
	desk.until("the menu is in the other", |desk| {
		desk.picture().pixel(0, 119) == GREEN
			&& desk.picture().pixel(99, 119) == RED
	});
	red.order(&mut desk, Order::KeepMenu);
	desk.take(desk.panel, blue.window);
	red.hear(&mut desk, |heard| heard == &Heard::MenuDone);
	desk.until("the menu is hidden", |desk| {
		desk.frame(red.window)
			.pixels()
			.chunks_exact(4)
			.all(|pixel| pixel == RED)
	});
	desk.world()
		.query::<&WaylandPopup>()
		.iter(desk.app.world())
		.count()
		.xpect_eq(0);
}

/// What a client draws over a buffer it was given back is never seen before
/// it is committed, nor then but where it says it changed.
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
	let touched = URect::new(3, 4, 8, 9);
	red.order(&mut desk, Order::Touch(touched));
	desk.settle();
	let frame = desk.frame(red.window);
	(0..frame.size().y)
		.flat_map(|y| (0..frame.size().x).map(move |x| UVec2::new(x, y)))
		.filter(|place| frame.pixel(*place) == GREEN)
		.count()
		.xpect_eq((touched.width() * touched.height()) as usize);
	frame.pixel(UVec2::new(3, 4)).xpect_eq(GREEN);
	frame.pixel(UVec2::new(7, 8)).xpect_eq(GREEN);
}

/// A window its client hides is shown again as it asks, told its size anew,
/// what it committed of itself meanwhile being no fault.
#[beet::test]
fn shows_a_window_again() {
	let (mut desk, red, _blue) = two();
	red.order(&mut desk, Order::Hide);
	desk.until("red hides", |desk| {
		desk.frame(red.window).size() == UVec2::ZERO
	});
	red.client.order(Order::AddPart {
		position: IVec2::new(2, 3),
		size: UVec2::splat(4),
		color: GREEN,
	});
	red.hear(&mut desk, |heard| matches!(heard, Heard::Configured { .. }));
	desk.until("red shows itself and its part", |desk| {
		desk.picture().pixel(0, 0) == RED && desk.picture().pixel(2, 3) == GREEN
	});
	// and what a part covered is seen as it goes, with no word of the window
	red.order(&mut desk, Order::DropPart);
	desk.until("the part is gone", |desk| desk.picture().pixel(2, 3) == RED);
	// told once more, by the commit asking alone
	red.order(&mut desk, Order::Hide);
	red.order(&mut desk, Order::Show);
	desk.until("red shows again", |desk| desk.picture().pixel(2, 3) == RED);
}

/// A window closed and another opened on its surface at once are two, the
/// second with a key of its own.
#[beet::test]
fn tells_a_window_from_one_on_its_surface() {
	let (mut desk, red, _blue) = two();
	red.order(&mut desk, Order::Reopen);
	desk.until("the second opens", |desk| {
		desk.world()
			.query::<(&WaylandWindow, &PixelFrame)>()
			.iter(desk.app.world())
			.any(|(window, frame)| {
				window.title == "reopened" && frame.size() != UVec2::ZERO
			})
	});
	desk.find_window(&red.key).xpect_none();
	desk.world()
		.query::<&WaylandWindow>()
		.iter(desk.app.world())
		.count()
		.xpect_eq(2);
}

/// What one client says to break the server leaves every other shown and
/// heard, and costs it no more than itself.
#[beet::test]
fn outlives_misuse() {
	for misuse in [
		Misuse::OwnParent,
		Misuse::EmptyPool,
		Misuse::NegativeDamage,
		Misuse::ManyPools,
	] {
		let (mut desk, red, blue) = two();
		red.client.order(Order::Misuse(misuse));
		match misuse {
			Misuse::OwnParent => {
				red.hear(&mut desk, |heard| heard == &Heard::MenuDone);
			}
			// a fault to the protocol's code in a build that asserts alone
			Misuse::NegativeDamage => {}
			_ => desk.until("red is put out", |desk| {
				desk.find_window(&red.key).is_none()
			}),
		}
		blue.order(&mut desk, Order::Fill(GREEN));
		desk.until("blue turns green", |desk| {
			desk.picture().pixel(125, 5) == GREEN
		});
	}
}

/// A window made vast by a part far away shows nothing, rather than taking
/// the memory it would, until that part goes.
#[beet::test]
fn shows_no_window_past_its_room() {
	let (mut desk, red, _blue) = two();
	red.order(&mut desk, Order::AddPart {
		position: IVec2::MAX,
		size: UVec2::ONE,
		color: GREEN,
	});
	desk.settle();
	desk.frame(red.window).size().xpect_eq(UVec2::ZERO);
	red.order(&mut desk, Order::DropPart);
	desk.until("red shows again", |desk| desk.picture().pixel(0, 0) == RED);
}

/// A key types what the user's own keyboard did, whatever they hold for it
/// there, which is held again once it is typed.
#[beet::test]
fn types_what_a_user_holds_other_keys_for() {
	use ButtonState::*;
	let mut desk = Desk::new();
	let red = desk.script("red", RED);
	desk.open(&[&red.key]);
	desk.take(desk.panel, red.window);
	let mut turns = |turns: &[(KeyCode, Key, &str, ButtonState)]| {
		for (key_code, key, text, state) in turns.iter().cloned() {
			desk.key(desk.panel, key_code, key, text, state);
		}
		desk.settle();
		red.order(&mut desk, Order::Fill(RED))
			.into_iter()
			.filter_map(|heard| match heard {
				Heard::Key { code, is_pressed } => Some(if is_pressed {
					code as i32
				} else {
					-(code as i32)
				}),
				_ => None,
			})
			.collect::<Vec<_>>()
	};
	turns(&[]);
	let one = || Key::Character("1".into());
	// a french `1` is shifted: shift 42 is let go of around the key 2
	turns(&[
		(KeyCode::ShiftLeft, Key::Shift, "", Pressed),
		(KeyCode::Digit1, one(), "1", Pressed),
		(KeyCode::Digit1, one(), "1", Released),
		(KeyCode::ShiftLeft, Key::Shift, "", Released),
	])
	.xpect_eq(vec![42, -42, 2, 42, -2, -42]);
	// a german `@` is on the right alt, 100, and a us one on shift and 3
	let at = || Key::Character("@".into());
	turns(&[
		(KeyCode::AltRight, Key::AltGraph, "", Pressed),
		(KeyCode::KeyQ, at(), "@", Pressed),
		(KeyCode::KeyQ, at(), "@", Released),
		(KeyCode::AltRight, Key::AltGraph, "", Released),
	])
	.xpect_eq(vec![100, -100, 42, 3, -42, 100, -3, -100]);
	// a capital by caps lock, 58, asks for no shift
	let capital = || Key::Character("A".into());
	turns(&[
		(KeyCode::CapsLock, Key::CapsLock, "", Pressed),
		(KeyCode::CapsLock, Key::CapsLock, "", Released),
		(KeyCode::KeyA, capital(), "A", Pressed),
		(KeyCode::KeyA, capital(), "A", Released),
	])
	.xpect_eq(vec![58, -58, 30, -30]);
	// a shortcut is what is held
	let copy = || Key::Character("c".into());
	turns(&[
		(KeyCode::ControlLeft, Key::Control, "", Pressed),
		(KeyCode::KeyC, copy(), "\u{3}", Pressed),
		(KeyCode::KeyC, copy(), "\u{3}", Released),
		(KeyCode::ControlLeft, Key::Control, "", Released),
	])
	.contains(&46)
	.xpect_true();
}

/// Each window closes on its own: a view gone ends nothing, a window asked
/// to close is its client's to close, and a client is killed whole.
#[beet::test]
fn ends_a_view_a_window_and_a_client() {
	let (mut desk, red, blue) = two();
	desk.take(desk.panel, red.window);
	let view = desk.view(desk.panel, red.window);
	desk.world().entity_mut(view).despawn();
	desk.settle();
	desk.find_window(&red.key).xpect_some();

	desk.world()
		.with_state::<WaylandClientQuery, _>(|mut clients| {
			clients.close_window(&Caller::Package, &red.key)
		})
		.unwrap();
	red.hear(&mut desk, |heard| heard == &Heard::AskedToClose);
	// it was asked, no more
	desk.find_window(&red.key).xpect_some();
	red.client.order(Order::Exit);
	desk.until("red closes", |desk| desk.find_window(&red.key).is_none());

	desk.world()
		.with_state::<WaylandClientQuery, _>(|mut clients| {
			clients.kill_client(&Caller::Package, &blue.key)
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

/// Killing a client kills its program, though it never connected.
#[beet::test]
fn kills_a_program() {
	let mut desk = Desk::new();
	let directory = TempDir::new().unwrap();
	let written = directory.join("pid");
	let key = desk.launch(
		Caller::Package,
		ChildProcess::new("sh").with_args([
			"-c",
			&format!(
				"echo $$ > {written}.new; mv {written}.new {written}; exec sleep 600"
			),
		]),
	);
	desk.until("the program runs", |_| fs_ext::exists(&written).unwrap());
	let program = fs_ext::read_to_string(&written)
		.unwrap()
		.trim()
		.xmap(|program| AbsPath::new(format!("/proc/{program}")).unwrap());
	fs_ext::exists(&program).unwrap().xpect_true();
	desk.world()
		.with_state::<WaylandClientQuery, _>(|mut clients| {
			clients.kill_client(&Caller::Package, &key)
		})
		.unwrap();
	desk.until("the program is gone", |_| {
		!fs_ext::exists(&program).unwrap()
	});
}

/// A program that opens no window is ended once it has had its time to, and
/// whoever waits for one is told.
#[beet::test]
fn ends_a_program_that_opens_nothing() {
	let mut desk = Desk::new();
	let key = desk.launch(
		Caller::Package,
		ChildProcess::new("sleep").with_args(["1000"]),
	);
	let refused = Store::<Option<bool>>::default();
	let within = Duration::from_millis(50);
	desk.world().run_async_local(async move |world| {
		let opened = WaylandClient::until_open(&world, &key, within).await;
		refused.set(Some(opened.is_err()));
	});
	desk.until("its time is over", |_| refused.get().is_some());
	refused.get().unwrap().xpect_true();
	desk.world()
		.with_state::<WaylandClientQuery, _>(|clients| {
			clients.list(&Caller::Package)
		})
		.xpect_empty();
}

/// A program running already that is launched twice more at once shows each
/// launch by the window it says is for it, new or not, and by the ones it opens
/// in turn where it says nothing.
#[beet::test]
fn shows_each_launch_its_own_window() {
	let mut desk = Desk::new();
	let launch = |desk: &mut Desk| {
		let key = desk.launch(
			Caller::Package,
			ChildProcess::new(TestEngine::SCRIPTED).with_args([
				"red",
				"255,0,0,255",
				TestEngine::ONLY,
			]),
		);
		let shown = Store::<Option<Rkey>>::default();
		desk.world().run_async_local({
			let key = key.clone();
			async move |world| {
				let within = Duration::from_secs(5);
				WaylandClient::until_open(&world, &key, within)
					.await?
					.xmap(|window| shown.set(Some(window)));
				OK
			}
		});
		(key, desk.engine.last_token(), shown)
	};
	let (key, _, first) = launch(&mut desk);
	let window = desk.window(&key);
	first.get().xpect_eq(Some(key.clone()));
	let red = Scripted {
		key,
		window,
		client: desk.engine.take_client().unwrap(),
	};
	let until_shown = |desk: &mut Desk, shown: Store<Option<Rkey>>| {
		desk.until("a launch is shown", |_| shown.get().is_some());
		shown.get().unwrap()
	};
	let newest = |desk: &mut Desk| {
		desk.world()
			.with_state::<WaylandClientQuery, _>(|clients| {
				clients.list(&Caller::Package)
			})
			.into_iter()
			.flat_map(|client| client.windows)
			.last()
			.unwrap()
			.key
	};
	// 1. saying nothing, one each in turn
	let [(.., second), (.., third)] = [launch(&mut desk), launch(&mut desk)];
	red.order(&mut desk, Order::OpenAnother(GREEN));
	until_shown(&mut desk, second).xpect_eq(newest(&mut desk));
	third.get().xpect_none();
	red.order(&mut desk, Order::OpenAnother(BLUE));
	until_shown(&mut desk, third).xpect_eq(newest(&mut desk));
	// 2. saying which, whichever was asked first
	let [(.., fourth), (_, token, fifth)] =
		[launch(&mut desk), launch(&mut desk)];
	red.order(&mut desk, Order::Activate("another's".into()));
	red.order(&mut desk, Order::OpenAnother(GREEN));
	red.order(&mut desk, Order::Activate(token));
	until_shown(&mut desk, fifth).xpect_eq(newest(&mut desk));
	fourth.get().xpect_none();
	// 3. the window it has, where it says so
	let (_, token, sixth) = launch(&mut desk);
	red.order(&mut desk, Order::CloseAnother);
	red.order(&mut desk, Order::Activate(token));
	until_shown(&mut desk, sixth).xpect_eq(red.key.clone());
}

/// The server boots where `--server` names it, and with none named where it
/// is a default.
#[beet::test]
fn boots_as_it_is_selected() {
	for (default_boot, selected, is_serving) in [
		(true, None, true),
		(false, None, false),
		(false, Some("wayland"), true),
		(true, Some("http"), false),
	] {
		let mut world = (AsyncPlugin, WaylandPlugin).into_world();
		let server = world
			.spawn(WaylandServer {
				default_boot,
				..default()
			})
			.id();
		let request = match selected {
			Some(server) => Request::get("/").with_param("server", server),
			None => Request::get("/"),
		};
		world.entity_mut(server).run_async_local(async |server| {
			server.call::<Request, Response>(request).await.ok();
			OK
		});
		for _ in 0..5 {
			world.update_local();
		}
		world
			.entity(server)
			.contains::<ServesWayland>()
			.xpect_eq(is_serving);
	}
}

/// A client crashing takes its own window alone, whose view says so and keeps
/// its user, whatever they are still typing at it. The window left is drawn,
/// told of its frames and typed into once its user turns to it.
#[beet::test]
fn outlives_a_crash() {
	let (mut desk, red, blue) = two();
	desk.take(desk.panel, blue.window);
	desk.take(desk.panel, red.window);
	let dead = desk.view(desk.panel, red.window);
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
	blue.see_frame(&mut desk);
	desk.press(desk.panel, KeyCode::KeyA, Key::Character("a".into()), "a");
	desk.press(desk.panel, KeyCode::Enter, Key::Enter, "\n");
	desk.press(desk.panel, KeyCode::KeyA, Key::Character("a".into()), "a");
	desk.world().get::<Focus>(dead).xpect_some();
	blue.order(&mut desk, Order::Fill(BLUE))
		.iter()
		.any(|heard| matches!(heard, Heard::Key { .. }))
		.xpect_false();
	desk.take(desk.panel, blue.window);
	desk.press(desk.panel, KeyCode::KeyB, Key::Character("b".into()), "b");
	blue.hear(&mut desk, |heard| {
		heard
			== &Heard::Key {
				code: 48,
				is_pressed: true,
			}
	});
	blue.order(&mut desk, Order::Fill(GREEN));
	desk.until("blue turns green", |desk| {
		desk.picture().pixel(125, 5) == GREEN
	});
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
	desk.take(desk.panel, red.window);
	desk.world().get::<LeaseHolder>(red.window).xpect_none();
	desk.press(desk.panel, KeyCode::KeyB, Key::Character("b".into()), "b");
	red.order(&mut desk, Order::Fill(RED))
		.iter()
		.any(|heard| {
			matches!(heard, Heard::Key { .. } | Heard::KeyboardEntered { .. })
		})
		.xpect_false();
	desk.picture().pixel(5, 5).xpect_eq(RED);
	desk.world()
		.with_state::<WaylandClientQuery, _>(|mut clients| {
			clients.close_window(&other, &red.key).xpect_err();
			clients.kill_client(&other, &red.key).xpect_err();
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

/// A frame asked for by what is not yet part of a window is told of once it is,
/// as a client that draws only when told of one waits for it.
#[beet::test]
fn tells_of_a_frame_asked_for_ahead_of_a_window() {
	let (mut desk, red, _blue) = two();
	red.client.order(Order::AddPart {
		position: IVec2::new(2, 3),
		size: UVec2::splat(4),
		color: GREEN,
	});
	red.hear(&mut desk, |heard| heard == &Heard::FrameShown);
}

/// A client launched over a route is its caller's, who alone lists it, closes
/// its window and kills it, and only whoever the route is opened to launches.
#[beet::test]
fn works_over_routes() {
	const ROUTES: &str = r#"
<Route path="editor">
	<WaylandLauncher command="scripted" args=["editor", "255,0,0,255"] open="signed-in"/>
</Route>
"#;
	let [alice, bob] = ["did:web:alice.example", "did:web:bob.example"]
		.map(|did| Caller::Account(Did::parse(did).unwrap()));
	let mut desk = Desk::new();
	let router = desk.route(ROUTES);
	desk.call(router, &Caller::Anonymous, "/editor/launch")
		.0
		.xpect_eq(StatusCode::FORBIDDEN);

	let (status, launched) = desk.call(router, &alice, "/editor/launch");
	status.xpect_eq(StatusCode::OK);
	let launched = MediaBytes::new_json(launched)
		.deserialize::<WaylandClientInfo>()
		.unwrap();
	desk.window(&launched.key);
	desk.call(router, &alice, "/editor/list")
		.1
		.xpect_contains("test.client");
	desk.call(router, &bob, "/editor/list").1.xpect_eq("[]");

	let paths = ["close", "kill"]
		.map(|verb| format!("/editor/{verb}/{}", launched.key));
	for path in &paths {
		desk.call(router, &bob, path)
			.0
			.xpect_eq(StatusCode::NOT_FOUND);
	}
	desk.call(router, &alice, "/editor/kill/not a key")
		.0
		.xpect_eq(StatusCode::BAD_REQUEST);
	for path in &paths {
		desk.call(router, &alice, path).0.xpect_eq(StatusCode::OK);
	}
	desk.settle();
	desk.find_window(&launched.key).xpect_none();
	desk.call(router, &alice, "/editor/list").1.xpect_eq("[]");
}
