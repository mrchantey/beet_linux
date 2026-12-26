//! Two programs of others in one page, `just test-wayland-clients` where
//! they are installed: `foot` and `weston-terminal`, each drawing its own
//! windows with its own toolkit. The pictures and the trace of what happened
//! are left in `target/wayland/`.
use super::*;

/// What happened, a line each with nothing of the machine in it.
#[derive(Default, Clone, Resource)]
struct Trace(Vec<String>);

impl Desk {
	/// Traces each window's opening, closing and offered size, each popup and
	/// the kind of each input handed over.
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

	/// Updates until `window` has shown nothing new for a while, a program
	/// drawing in its own time.
	fn calm(&mut self, window: Entity) {
		let mut last = self.frame(window);
		let mut since = Instant::now();
		while since.elapsed() < Duration::from_millis(300) {
			self.app.update();
			std::thread::sleep(Duration::from_millis(2));
			let frame = self.frame(window);
			if frame.size() != last.size() || frame.pixels() != last.pixels() {
				last = frame;
				since = Instant::now();
			}
		}
		self.settle();
	}

	/// Leaves the panel as `target/wayland/<name>.png`.
	fn keep(&mut self, name: &str) {
		let path = AbsPath::new_workspace_rel("target/wayland")
			.unwrap()
			.join(format!("{name}.png"));
		self.picture()
			.to_png()
			.unwrap()
			.xmap(|bytes| fs_ext::write(path, bytes))
			.unwrap();
	}

	/// Types `text`, one key a character.
	fn type_text(&mut self, text: &str) {
		for (character, key_code) in text.chars().zip([
			KeyCode::KeyA,
			KeyCode::KeyB,
			KeyCode::KeyC,
			KeyCode::KeyD,
		]) {
			let text = character.to_string();
			self.press(key_code, Key::Character(text.as_str().into()), &text);
		}
	}
}

#[beet::test(timeout_ms = 120_000)]
#[ignore = "needs foot and weston, see `just test-wayland-clients`"]
fn two_programs_share_a_page() {
	const PANEL: UVec2 = UVec2::new(1200, 400);
	let half = UVec2::new(PANEL.x / 2, PANEL.y);
	let mut desk = Desk::sized(PANEL);
	desk.trace();
	let foot = desk.launch(
		Caller::Package,
		ChildProcess::new("foot")
			.with_env("LC_ALL", "C.UTF-8")
			.with_args([
				"--config=/dev/null",
				"--override=colors.background=203040",
				"sh",
				"-c",
				"echo this is foot; exec cat",
			]),
	);
	let weston = desk.launch(
		Caller::Package,
		ChildProcess::new("weston-terminal")
			.with_args(["--shell=/bin/cat", "--font-size=16"]),
	);
	let keys = [&foot, &weston];
	let windows = keys.map(|key| desk.window(key));
	desk.open(&keys);
	for window in windows {
		desk.calm(window);
	}
	desk.keep("1-mapped");

	// each fills its pane once it is taken, a terminal to its last whole
	// cell, and is typed into
	for window in windows {
		desk.take(window);
		desk.until("the window fills its pane", |desk| {
			let size = desk.frame(window).size();
			size.cmple(half).all() && (size + 24).cmpge(half).all()
		});
		desk.calm(window);
		let shown = desk.frame(window);
		desk.type_text("abcd");
		desk.calm(window);
		(desk.frame(window).pixels() != shown.pixels()).xpect_true();
	}
	desk.keep("2-typed");

	// what a user pastes is the client's to take
	let shown = desk.frame(windows[0]);
	let view = desk.view(windows[0]);
	desk.world()
		.entity_mut(windows[0])
		.trigger_target(SubjectInput::new(
			view,
			SubjectInputKind::Paste(" pasted".into()),
		));
	desk.until("foot takes the paste", |desk| {
		desk.frame(windows[0]).pixels() != shown.pixels()
	});

	// a menu of the one with its own, inside its pane
	desk.click(Vec2::new(700., 200.), MouseButton::Right);
	desk.until("the menu opens", |desk| {
		desk.world()
			.query::<&WaylandPopup>()
			.iter(desk.app.world())
			.next()
			.is_some()
	});
	desk.calm(windows[1]);
	desk.keep("3-menu");
	desk.click(Vec2::new(1000., 340.), MouseButton::Left);
	desk.click(Vec2::new(1000., 340.), MouseButton::Left);
	desk.until("the menu closes", |desk| {
		desk.world()
			.query::<&WaylandPopup>()
			.iter(desk.app.world())
			.next()
			.is_none()
	});

	// one is killed, and the other is typed into with no step of the user's
	desk.world()
		.with_state::<WaylandClientQuery, _>(|mut clients| {
			clients.kill(&Caller::Package, &weston)
		})
		.unwrap();
	desk.until("weston is gone", |desk| desk.find_window(&weston).is_none());
	desk.calm(windows[0]);
	let shown = desk.frame(windows[0]);
	desk.type_text("dcba");
	desk.calm(windows[0]);
	(desk.frame(windows[0]).pixels() != shown.pixels()).xpect_true();
	desk.keep("4-one-gone");

	// and the other closes as it is asked to
	desk.world()
		.with_state::<WaylandClientQuery, _>(|mut clients| {
			clients.close(&Caller::Package, &foot)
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
		" && exec cat"
	);
	let mut desk = Desk::sized(UVec2::new(1200, 400));
	let room = desk.room;
	desk.world().entity_mut(room).insert(HakoniwaEngine);
	let key = desk.launch(
		Caller::Package,
		ChildProcess::new("foot")
			.with_env("LC_ALL", "C.UTF-8")
			.with_args(["--config=/dev/null", "sh", "-c", WALLED]),
	);
	let window = desk.window(&key);
	desk.open(&[&key]);
	desk.take(window);
	desk.calm(window);
	let shown = desk.frame(window);
	desk.type_text("abcd");
	desk.calm(window);
	(desk.frame(window).pixels() != shown.pixels()).xpect_true();
	desk.keep("5-sandboxed");
}
