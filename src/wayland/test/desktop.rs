//! The desktop of `examples/desktop` on a surface of pixels in memory, two of
//! them to the css px: its page, its shell and its program, a scripted one in
//! place of `foot`, each opened from the menu.
use super::*;
use crate::applications::*;

/// The entry's directory, the root of the store it boots from, as a launch
/// roots it. Beet sits beside this repository.
const ENTRY_DIR: FwdPath = fwd_path!("beet_linux/examples/desktop");
const ENTRY: &str = "main.bsx";
const DOCUMENTS: &[&str] = &[
	"beet_linux/examples/desktop/main.bsx",
	"beet_linux/examples/desktop/Terminal.bsx",
	"beet_linux/examples/desktop/TerminalOf.bsx",
	"beet_linux/examples/desktop/WaylandWindow.bsx",
	"beet_linux/examples/desktop/WaylandWindowOf.bsx",
	"beet_linux/examples/desktop/routes/notes.bsx",
	"beet/packages/workspace/main.bsx",
	"beet/packages/workspace/Workspace.bsx",
	"beet/packages/workspace/routes/keys.bsx",
	"beet/packages/workspace/templates/Shell.bsx",
];
/// In css px.
const SIZE: UVec2 = UVec2::new(900, 360);
const ENDED: &str = "This has ended.";
/// What the shell prompts with, where its own tells its version and user.
const PROMPT: &str = "desktop$";

/// What its entry says that a suite cannot: records kept on this machine, a
/// person's own shell, held beyond this runtime, and a program run in a sandbox.
const REPLACED: &[(&str, &str)] = &[
	(r#"<FsStore path=".beet/desktop" "#, "<Entity "),
	(
		"<Shell ",
		r#"<Shell held="runtime" command="env" args=["PS1=desktop$ ", "bash", "--norc", "--noprofile", "-i"] "#,
	),
	(
		r#"command="foot""#,
		r#"command="scripted" args=["blue", "0,0,255,255"]"#,
	),
	("{HakoniwaEngine}", "{TestEngine}"),
];

/// The desktop booted, in memory alone.
async fn desktop() -> PixelHost { boot(ENTRY_DIR, DOCUMENTS, REPLACED).await }

/// The entry of `directory` booted, in memory alone, `documents` what its store
/// holds and `replaced` what it says otherwise.
pub(super) async fn boot<T: AsRef<str>>(
	directory: FwdPath,
	documents: &[&str],
	replaced: &[(&str, T)],
) -> PixelHost {
	let store = ExampleStore::seeded("..", documents)
		.await
		.with_subfolder(directory)
		.xmap(BlobStore::new);
	let entry = FwdPath::new(ENTRY).unwrap();
	let mut text =
		String::from_utf8(store.get(&entry).await.unwrap().to_vec()).unwrap();
	for (declared, replaced) in replaced {
		text.matches(declared).count().xpect_eq(1);
		text = text.replace(declared, replaced.as_ref());
	}
	store.insert(&entry, text).await.unwrap();
	PixelHost::boot_with(store, ENTRY, SIZE, linux_plugin).await
}

/// What this repo's binary adds to beet's own, its server up.
fn linux_plugin(app: &mut App) {
	app.install_types::<ApplicationsPlugin>()
		.register_type::<Environment>()
		.register_type::<TestEngine>();
	let world = app.world_mut();
	world.spawn(crate_registration!().with_skip_prefix());
	world
		.spawn(WaylandServer::default())
		.run_async_local(async |server| {
			server.call::<Request, Response>(Request::get("/")).await?;
			OK
		});
}

/// Opens the shell from the menu, once it prompts and takes what is typed.
async fn open_shell(host: &mut PixelHost) {
	host.click_text("Terminal").await;
	host.wait_for(PROMPT).await;
	until_typing_into(host, "Terminal").await;
}

/// Waits until what is typed goes to the subject of the pane called `title`.
async fn until_typing_into(host: &mut PixelHost, title: &str) {
	poll(host, "a pane takes what is typed", |host| {
		let is_leased = host
			.app
			.world_mut()
			.query_filtered::<(), (With<Focus>, With<LeaseHolderOf>)>()
			.iter(host.app.world())
			.count() == 1;
		(is_leased && current(host) == title).then_some(())
	})
	.await
}

/// Opens the program from the menu, once its window is the size of its pane.
async fn open_program(host: &mut PixelHost) -> TestClient {
	open_scripted(host, "Program").await
}

/// Opens a program by the control `text`, once its window is the size of its
/// pane.
pub(super) async fn open_scripted(
	host: &mut PixelHost,
	text: &str,
) -> TestClient {
	host.click_text(text).await;
	let client = poll(host, "the program starts", |host| {
		host.app
			.world_mut()
			.query::<&TestEngine>()
			.iter(host.app.world())
			.find_map(TestEngine::take_client)
	})
	.await;
	hear(host, &client, |heard| {
		matches!(heard, Heard::Configured { size, is_active: true } if size.y > 100)
	})
	.await;
	client
}

/// Steps `host` until `func` answers.
pub(super) async fn poll<Out>(
	host: &mut PixelHost,
	waiting: &str,
	mut func: impl FnMut(&mut PixelHost) -> Option<Out>,
) -> Out {
	let started = Instant::now();
	loop {
		if let Some(out) = func(host) {
			return out;
		}
		if started.elapsed() > Duration::from_secs(10) {
			panic!("never came to pass: {waiting}, frame:\n{}", host.frame());
		}
		AsyncRunner::step(&mut host.app).await;
	}
}

/// All `client` hears until something `is_last`.
async fn hear(
	host: &mut PixelHost,
	client: &TestClient,
	is_last: impl Fn(&Heard) -> bool,
) -> Vec<Heard> {
	let mut all = Vec::new();
	poll(host, "the client hears", |_| {
		client.hear_until(&mut all, &is_last).then_some(())
	})
	.await;
	all
}

/// Tells `client` to do `order`, returning all it heard until it had.
pub(super) async fn order(
	host: &mut PixelHost,
	client: &TestClient,
	order: Order,
) -> Vec<Heard> {
	client.order(order);
	hear(host, client, |heard| heard == &Heard::Done).await
}

/// Types `text` and `Enter`.
async fn type_line(host: &mut PixelHost, text: &str) {
	host.type_text(text).await;
	host.press(Key::Enter).await;
}

fn character(text: &str) -> Key { Key::Character(text.into()) }

/// What the pane its user is in is called.
fn current(host: &mut PixelHost) -> String {
	host.app
		.world_mut()
		.query_filtered::<&Pane, With<CurrentPane>>()
		.single(host.app.world())
		.map(|pane| pane.label().to_string())
		.unwrap_or_default()
}

/// A page, a shell and a program side by side, each typed into in turn and
/// hearing nothing of the others' keys, and the job left running is found
/// running.
#[beet::test(timeout_ms = 60_000)]
async fn returns_to_the_running_job() {
	let mut host = desktop().await;
	host.click_text("Notes").await;
	host.wait_for("beside what runs on it").await;
	open_shell(&mut host).await;
	// prints back each line it is given
	type_line(&mut host, "cat").await;
	let program = open_program(&mut host).await;
	current(&mut host).xpect_eq("Program");
	host.press(character("b")).await;
	hear(&mut host, &program, |heard| {
		heard
			== &Heard::Key {
				code: 48,
				is_pressed: false,
			}
	})
	.await;
	// pressed in its middle, as a button of it would be
	let center = host.app.world_mut().with_state::<Query<
		&LayoutRect,
		(With<LeaseHolderOf>, With<WaylandView>),
	>, _>(|rects| {
		rects.single().unwrap().0.center()
	});
	PixelSurface::click(&mut host, center);
	hear(&mut host, &program, |heard| {
		matches!(heard, Heard::Pressed(_))
	})
	.await;

	host.chord(&[Key::Alt], Key::ArrowLeft).await;
	until_typing_into(&mut host, "Terminal").await;
	type_line(&mut host, "words").await;
	// typed, and printed back
	host.wait_for_count("words", 2).await;
	host.count_text("bwords").await.xpect_eq(0);
	// the `Alt` its user left with, let go as they did, and nothing after
	let alt = |is_pressed| Heard::Key {
		code: 56,
		is_pressed,
	};
	order(&mut host, &program, Order::Fill(BLUE))
		.await
		.into_iter()
		.filter(|heard| matches!(heard, Heard::Key { .. }))
		.collect::<Vec<_>>()
		.xpect_eq(vec![alt(true), alt(false)]);
	host.picture().await.xpect_file_snapshot_as("desktop");
}

/// What is typed at a program as it ends is nobody's, a line entered included,
/// and the shell beside it is typed into once its user turns to it.
#[beet::test(timeout_ms = 60_000)]
async fn a_key_for_a_program_that_ended_is_nobodys() {
	let mut host = desktop().await;
	open_shell(&mut host).await;
	let program = open_program(&mut host).await;
	program.order(Order::Exit);
	host.wait_for(ENDED).await;
	type_line(&mut host, "one two").await;
	type_line(&mut host, "echo $((20 + 3))").await;
	current(&mut host).xpect_eq("Program");
	host.chord(&[Key::Alt], Key::ArrowLeft).await;
	until_typing_into(&mut host, "Terminal").await;
	type_line(&mut host, "echo $((40 + 2))").await;
	host.wait_for("42").await;
	host.shows("one two").await.xpect_false();
	host.shows("23").await.xpect_false();
}

/// Closing a view leaves its program running and shows it again, asking its
/// window to close is the program's to answer, and ending the shell is not
/// the program's.
#[beet::test(timeout_ms = 60_000)]
async fn closes_a_view_a_window_and_a_shell() {
	let mut host = desktop().await;
	open_shell(&mut host).await;
	let program = open_program(&mut host).await;
	host.chord(&[Key::Alt], character("w")).await;
	poll(&mut host, "the shell is current", |host| {
		(current(host) == "Terminal").then_some(())
	})
	.await;
	order(&mut host, &program, Order::Fill(GREEN))
		.await
		.contains(&Heard::AskedToClose)
		.xpect_false();
	host.shows(ENDED).await.xpect_false();
	// past the three it opens, what is closed
	host.open_from_menu(3).await;
	poll(&mut host, "the program is current", |host| {
		(current(host) == "Program").then_some(())
	})
	.await;
	host.shows(ENDED).await.xpect_false();

	host.chord(&[Key::Shift, Key::Alt], character("w")).await;
	hear(&mut host, &program, |heard| heard == &Heard::AskedToClose).await;
	// it has not answered
	host.shows(ENDED).await.xpect_false();

	host.chord(&[Key::Alt], Key::ArrowLeft).await;
	host.chord(&[Key::Shift, Key::Alt], character("w")).await;
	host.wait_for(ENDED).await;
	host.count_text(ENDED).await.xpect_eq(1);
	order(&mut host, &program, Order::Fill(GREEN)).await;
	program.order(Order::Exit);
	host.wait_for_count(ENDED, 2).await;
}

/// Another page and back finds the shell and the program as they were, and the
/// next launch their panes in place, as wide as they were left, each of what
/// ended with the last saying so and opened again there.
#[beet::test(timeout_ms = 60_000)]
async fn is_found_as_it_was_left() {
	let mut host = desktop().await;
	open_shell(&mut host).await;
	type_line(&mut host, "echo $((40 + 2))").await;
	host.wait_for("42").await;
	let program = open_program(&mut host).await;
	host.click_text("Notes").await;
	host.wait_for_arrangement("Terminal Program Notes*").await;
	let even = host.share_of("Notes").await;
	// the edge of the last pane is its left one
	host.chord(&[Key::Shift, Key::Alt], Key::ArrowLeft).await;
	host.wait_for_share("Notes", |share| share.x > even.x).await;
	let shares = shares(&mut host).await;
	host.goto("/notes").await;
	host.wait_for_absence("42").await;
	host.goto("/").await;
	host.wait_for("42").await;
	host.shows(ENDED).await.xpect_false();
	order(&mut host, &program, Order::Fill(GREEN)).await;
	host.reload().await;
	host.wait_for_count(ENDED, 2).await;
	arranged(&mut host).await.xpect_eq("Terminal Program Notes");
	self::shares(&mut host).await.xpect_eq(shares);
	// the first of them, the shell's
	host.click_text("Open another").await;
	host.wait_for(PROMPT).await;
	host.count_text(ENDED).await.xpect_eq(1);
	arranged(&mut host).await.xpect_eq("Terminal Program Notes");
}

/// How the panes sit, whichever their user is in.
async fn arranged(host: &mut PixelHost) -> String {
	host.arrangement().await.replace('*', "")
}

/// How much of the desktop each pane has.
async fn shares(host: &mut PixelHost) -> Vec<UVec2> {
	let mut shares = Vec::new();
	for title in ["Terminal", "Program", "Notes"] {
		shares.push(host.share_of(title).await);
	}
	shares
}

/// A program gone before the frame it drew is shown leaves the rest as they
/// were.
#[beet::test(timeout_ms = 60_000)]
async fn outlives_a_program_gone_mid_redraw() {
	let mut host = desktop().await;
	open_shell(&mut host).await;
	let first = open_program(&mut host).await;
	let second = open_program(&mut host).await;
	first.order(Order::Vanish(GREEN));
	host.wait_for(ENDED).await;
	order(&mut host, &second, Order::Fill(GREEN)).await;
	host.count_text(ENDED).await.xpect_eq(1);
	host.press(character("b")).await;
	hear(&mut host, &second, |heard| {
		matches!(heard, Heard::Key {
			is_pressed: true,
			..
		})
	})
	.await;
}

/// A menu is drawn over its own window, within it.
#[beet::test(timeout_ms = 60_000)]
async fn draws_a_menu_over_its_window() {
	let mut host = desktop().await;
	open_shell(&mut host).await;
	let program = open_program(&mut host).await;
	program.order(Order::OpenMenu {
		under: URect::new(10, 10, 50, 20),
		size: UVec2::new(120, 90),
		color: GREEN,
	});
	hear(&mut host, &program, |heard| {
		matches!(heard, Heard::MenuPlaced { .. })
	})
	.await;
	host.picture().await.xpect_file_snapshot_as("menu");
}

/// A shell and a program are their entry's to open to, so anyone else at the
/// surface is told neither opened.
#[beet::test(timeout_ms = 60_000)]
async fn refuses_another_and_says_so() {
	let mut host = desktop().await;
	RaisedErrors::record(host.app.world_mut());
	let other = Caller::Account(Did::parse("did:web:other.example").unwrap());
	let surface = host.host;
	host.app
		.world_mut()
		.entity_mut(surface)
		.insert(SurfaceCaller(other));
	host.click_text("Terminal").await;
	host.wait_for("Terminal did not open").await;
	host.click_text("Program").await;
	host.wait_for("Program did not open").await;
	RaisedErrors::take().len().xpect_eq(2);
	host.app
		.world_mut()
		.query::<&Pane>()
		.iter(host.app.world())
		.count()
		.xpect_eq(0);
}
