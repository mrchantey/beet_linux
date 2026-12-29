//! Two programs of others in one page, `just test-wayland-clients` where
//! they are installed: `foot` and `weston-terminal`, each drawing its own
//! windows with its own toolkit. The pictures and the trace of what happened
//! are left in `target/wayland/`.
use super::*;
use std::os::unix::fs::PermissionsExt;

/// What happened, a line each with nothing of the machine in it.
#[derive(Default, Clone, Resource)]
struct Trace(Vec<String>);

impl Desk {
	/// Traces each window's opening, closing, focus and offered size, each
	/// popup and the kind of each input handed over.
	fn trace(&mut self) {
		self.world().init_resource::<Trace>();
		self.app
			.add_observer(
				|ev: On<Add<WaylandWindow>>,
				 windows: Query<&WaylandWindow>,
				 mut trace: ResMut<Trace>| {
					let window = windows.get(ev.entity).unwrap();
					trace.0.push(format!("opened {}", window.app_id));
				},
			)
			.add_observer(
				|ev: On<Remove<WaylandWindow>>,
				 windows: Query<&WaylandWindow>,
				 mut trace: ResMut<Trace>| {
					let window = windows.get(ev.entity).unwrap();
					trace.0.push(format!("closed {}", window.app_id));
				},
			)
			.add_observer(
				|ev: On<Add<WaylandPopup>>,
				 popups: Query<&WaylandPopup>,
				 mut trace: ResMut<Trace>| {
					let WaylandPopup { position, size } =
						popups.get(ev.entity).unwrap();
					trace.0.push(format!(
						"popup {}x{} at {position}",
						size.x, size.y
					));
				},
			)
			.add_observer(
				|ev: On<Insert<OfferedSize>>,
				 windows: Query<(&WaylandWindow, &OfferedSize)>,
				 mut trace: ResMut<Trace>| {
					if let Ok((window, size)) = windows.get(ev.entity) {
						trace.0.push(format!(
							"offered {} {}x{}",
							window.app_id, size.0.x, size.0.y
						));
					}
				},
			)
			.add_observer(
				|ev: On<Add<Focus>>,
				 views: Query<&SubjectRef>,
				 windows: Query<&WaylandWindow>,
				 mut trace: ResMut<Trace>| {
					if let Ok(window) = views
						.get(ev.entity)
						.and_then(|view| windows.get(view.subject()))
					{
						trace.0.push(format!("focused {}", window.app_id));
					}
				},
			)
			.add_observer(
				|ev: On<SubjectInput>,
				 windows: Query<&WaylandWindow>,
				 mut trace: ResMut<Trace>| {
					let window = windows.get(ev.subject).unwrap();
					let kind = match &ev.input {
						SubjectInputKind::Key(key) => {
							format!("key {:?}", key.state)
						}
						SubjectInputKind::Paste(_) => "paste".into(),
						SubjectInputKind::Pointer(_) => "pointer".into(),
					};
					trace.0.push(format!("handed {} {kind}", window.app_id));
				},
			);
	}

	/// Types `letters` and enter at `window`, a [`SHELL`]'s, until it says it
	/// was given all of `line` and shows it.
	fn type_line(&mut self, window: Entity, letters: &str, line: &str) {
		let shown = self.frame(window);
		for character in letters.chars() {
			let key_code = match character {
				'a' => KeyCode::KeyA,
				'b' => KeyCode::KeyB,
				'c' => KeyCode::KeyC,
				'd' => KeyCode::KeyD,
				_ => unreachable!("only these are typed"),
			};
			let text = character.to_string();
			self.press(
				self.panel,
				key_code,
				Key::Character(text.as_str().into()),
				&text,
			);
		}
		self.press(self.panel, KeyCode::Enter, Key::Enter, "\r");
		self.until("the program has the line", |desk| {
			desk.world().get::<WaylandWindow>(window).unwrap().title == line
				&& desk.frame(window).pixels() != shown.pixels()
		});
	}

	/// The menu open, if any.
	fn menu(&mut self) -> Option<WaylandPopup> {
		self.world()
			.query::<&WaylandPopup>()
			.iter(self.app.world())
			.next()
			.cloned()
	}

	/// Leaves the panel as `target/wayland/<name>.png`, a few frames on so a
	/// program has drawn what it was last given.
	fn keep(&mut self, name: &str) {
		let started = Instant::now();
		while started.elapsed() < ClientDisplay::FRAME * 6 {
			self.settle();
			std::thread::sleep(Duration::from_millis(1));
		}
		let path = AbsPath::new_workspace_rel("target/wayland")
			.unwrap()
			.join(format!("{name}.png"));
		self.picture()
			.to_png()
			.unwrap()
			.xmap(|bytes| fs_ext::write(path, bytes))
			.unwrap();
	}
}

/// Calls its window each line it reads.
const SHELL: &str =
	r#"while read -r line; do printf '\033]0;%s\007' "$line"; done"#;

#[beet::test(timeout_ms = 120_000)]
#[ignore = "needs foot and weston, see `just test-wayland-clients`"]
fn two_programs_share_a_page() {
	const PANEL: UVec2 = UVec2::new(1200, 400);
	let half = UVec2::new(PANEL.x / 2, PANEL.y);
	let mut desk = Desk::sized(PANEL);
	desk.trace();
	let files = TempDir::new().unwrap();
	// weston's takes the path of a program, which says whose it is
	let [shell, pid] = ["shell", "pid"].map(|name| files.join(name));
	fs_ext::write(
		&shell,
		format!(
			"#!/bin/sh\necho $PPID > {pid}\necho this is weston\n{SHELL}\n"
		),
	)
	.unwrap();
	std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o700))
		.unwrap();
	let foot = desk.launch(
		Caller::Package,
		ChildProcess::new("foot")
			.with_env("LC_ALL", "C.UTF-8")
			.with_args([
				"--config=/dev/null",
				"--override=colors.background=203040",
				"sh",
				"-c",
				&format!("echo this is foot; {SHELL}"),
			]),
	);
	let weston = desk.launch(
		Caller::Package,
		ChildProcess::new("weston-terminal")
			.with_args([&format!("--shell={shell}"), "--font-size=16"]),
	);
	let keys = [&foot, &weston];
	let windows = keys.map(|key| desk.window(key));
	desk.open(&keys);
	desk.until("each says what it is", |desk| {
		windows.iter().all(|window| {
			let frame = desk.frame(*window);
			frame
				.pixels()
				.chunks_exact(PixelFrame::BYTES_PER_PIXEL)
				.collect::<HashSet<_>>()
				.len() > 8
		})
	});
	desk.keep("1-mapped");

	// each fills its pane once it is taken, a terminal to its last whole
	// cell, and is typed into
	for window in windows {
		desk.take(desk.panel, window);
		desk.until("the window fills its pane", |desk| {
			let size = desk.frame(window).size();
			size.cmple(half).all() && (size + 24).cmpge(half).all()
		});
		desk.type_line(window, "abcd", "abcd");
	}
	desk.keep("2-typed");

	// what a user pastes is the client's to take, among what they type
	let view = desk.view(desk.panel, windows[0]);
	desk.world().entity_mut(view).insert(Focus);
	desk.settle();
	desk.world()
		.entity_mut(windows[0])
		.trigger_target(SubjectInput::new(
			view,
			SubjectInputKind::Paste("pasted".into()),
		));
	let shown = desk.frame(windows[0]);
	desk.until("foot takes the paste", |desk| {
		desk.frame(windows[0]).pixels() != shown.pixels()
	});
	desk.type_line(windows[0], "ab", "pastedab");

	// a menu of the one with its own, where it was asked for in its pane
	let view = desk.view(desk.panel, windows[1]);
	desk.world().entity_mut(view).insert(Focus);
	desk.settle();
	let pressed = Vec2::new(700., 200.);
	desk.click(desk.panel, pressed, MouseButton::Right);
	desk.until("the menu opens", |desk| desk.menu().is_some());
	let menu = desk.menu().unwrap();
	let corner = (pressed - Vec2::new(half.x as f32, 0.)).as_ivec2();
	// its first item is there, past the shadow and border it draws around it
	let around = corner - menu.position;
	(around.cmpge(IVec2::ZERO) & around.cmple(IVec2::splat(64)))
		.all()
		.xpect_true();
	desk.settle();
	desk.keep("3-menu");
	desk.click(desk.panel, Vec2::new(1000., 340.), MouseButton::Left);
	desk.until("the menu closes", |desk| desk.menu().is_none());

	// another caller neither closes nor kills what is not theirs
	let other = Caller::Account(Did::parse("did:web:other.example").unwrap());
	desk.world()
		.with_state::<WaylandClientQuery, _>(|mut clients| {
			for key in keys {
				clients.close_window(&other, key).xpect_err();
				clients.kill_client(&other, key).xpect_err();
			}
		});

	// one crashes, its view saying so, and the other is given nothing of what
	// is still typed at it
	let dead = desk.view(desk.panel, windows[1]);
	let program = fs_ext::read_to_string(&pid).unwrap();
	std::process::Command::new("kill")
		.args(["-SEGV", program.trim()])
		.status()
		.unwrap()
		.success()
		.xpect_true();
	desk.until("weston is gone", |desk| desk.find_window(&weston).is_none());
	desk.settle();
	desk.world()
		.entity(dead)
		.get::<ElementStateMap>()
		.unwrap()
		.contains(&View::NO_SUBJECT)
		.xpect_true();
	desk.press(desk.panel, KeyCode::KeyD, Key::Character("d".into()), "d");
	desk.press(desk.panel, KeyCode::Enter, Key::Enter, "\r");
	desk.take(desk.panel, windows[0]);
	desk.type_line(windows[0], "cba", "cba");
	desk.keep("4-one-gone");

	// and the other closes as it is asked to
	desk.world()
		.with_state::<WaylandClientQuery, _>(|mut clients| {
			clients.close_window(&Caller::Package, &foot)
		})
		.unwrap();
	desk.until("foot is gone", |desk| desk.find_window(&foot).is_none());
	let trace = desk.world().resource::<Trace>().0.join("\n");
	fs_ext::write(
		AbsPath::new_workspace_rel("target/wayland/trace.txt").unwrap(),
		trace,
	)
	.unwrap();
}

/// A program walled in by the sandbox finds its socket, shared read only, and
/// is typed into, with no network and nothing of the machine it could write.
#[beet::test(timeout_ms = 60_000)]
#[ignore = "needs foot, see `just test-wayland-clients`"]
fn a_sandboxed_program_is_shown() {
	// exits, closing the window, where a wall is missing
	const WALLED: &str = concat!(
		"test ! -e ",
		env!("CARGO_MANIFEST_DIR"),
		" && ! touch \"${WAYLAND_DISPLAY%/*}/file\"",
		" && test \"$(grep -c : /proc/net/dev)\" = 1",
		" && ",
	);
	let mut desk = Desk::sized(UVec2::new(1200, 400));
	let room = desk.room;
	desk.world().entity_mut(room).insert(HakoniwaEngine);
	let key = desk.launch(
		Caller::Package,
		ChildProcess::new("foot")
			.with_env("LC_ALL", "C.UTF-8")
			.with_args([
				"--config=/dev/null",
				"sh",
				"-c",
				&format!("{WALLED}{SHELL}"),
			]),
	);
	let window = desk.window(&key);
	desk.open(&[&key]);
	desk.take(desk.panel, window);
	desk.type_line(window, "abcd", "abcd");
	desk.keep("5-sandboxed");
}
