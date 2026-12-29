//! The desktop of a login session, `arch/desktop`, on a surface of pixels in
//! memory: what is installed is opened from its page, a scripted program in
//! place of each application.
use super::desktop_host::*;
use super::*;

const DOCUMENTS: &[&str] = &[
	"beet_linux/arch/desktop/main.bsx",
	"beet_linux/packages/desktop-pages/main.bsx",
	"beet_linux/packages/desktop-pages/Terminal.bsx",
	"beet_linux/packages/desktop-pages/TerminalOf.bsx",
	"beet_linux/packages/desktop-pages/WaylandWindow.bsx",
	"beet_linux/packages/desktop-pages/WaylandWindowOf.bsx",
	"beet_linux/arch/desktop/routes/applications.bsx",
	"beet_linux/arch/desktop/routes/log-out.bsx",
	"beet/packages/workspace/main.bsx",
	"beet/packages/workspace/Workspace.bsx",
	"beet/packages/workspace/routes/keys.bsx",
	"beet/packages/workspace/templates/Shell.bsx",
];

/// The desktop of a machine whose desktop entries are in a directory of a test's.
struct LoginDesktop {
	host: PixelHost,
	entries: TempDir,
}

impl LoginDesktop {
	/// The desktop booted, `entries` installed, each a name and its other
	/// lines.
	async fn boot(entries: &[(&str, &str)]) -> Self {
		let directory = TempDir::new().unwrap();
		for (name, lines) in entries {
			Self::write(&directory, name, lines);
		}
		let host = desktop_host::boot(
			fwd_path!("beet_linux/arch/desktop"),
			DOCUMENTS,
			&[
				(
					r#"<FsStore path="~/.local/share/beet/desktop" "#,
					"<Entity ".to_string(),
				),
				(r#"held="service""#, r#"held="runtime""#.into()),
				(
					"held=Service",
					format!(r#"held=Runtime directories=["{}"]"#, &*directory),
				),
				("{DirectEngine}", "{TestEngine}".into()),
			],
		)
		.await;
		Self {
			host,
			entries: directory,
		}
	}

	fn write(directory: &TempDir, name: &str, lines: &str) {
		fs_ext::write(
			directory.join(format!("{}.desktop", name.to_lowercase())),
			format!(
				"[Desktop Entry]\nType=Application\nName={name}\n{lines}\n"
			),
		)
		.unwrap();
	}

	/// How each pane sits, whichever its user is in.
	async fn arranged(&mut self) -> String {
		self.host.arrangement().await.replace('*', "")
	}
}

/// A command whose window is blue, given its title.
const SCRIPTED: &str = r#"Exec=scripted "Blue one" 0,0,255,255 %U"#;

/// What is installed opens where its page was, one worked in a terminal in a
/// terminal, and neither is on the menu itself.
#[beet::test(timeout_ms = 60_000)]
async fn opens_what_is_installed() {
	let mut desktop = LoginDesktop::boot(&[
		("Radio", SCRIPTED),
		(
			"Clock",
			r#"Terminal=true
Exec=sh -c "echo ticks: \\$0; cat" %c"#,
		),
		("Secret", "NoDisplay=true\nExec=scripted"),
	])
	.await;
	let host = &mut desktop.host;
	host.wait_for("Applications").await;
	host.shows("Radio").await.xpect_false();
	host.click_text("Applications").await;
	host.wait_for("Radio").await;
	host.shows("Secret").await.xpect_false();
	let radio = open_scripted(host, "Radio").await;
	desktop.arranged().await.xpect_eq("Radio");
	let host = &mut desktop.host;
	host.click_text("Applications").await;
	host.click_text("Clock").await;
	host.wait_for("ticks: Clock").await;
	host.wait_for_absence("Secret").await;
	desktop.arranged().await.xpect_eq("Radio Clock");
	drop(radio);
	desktop.host.wait_for("This has ended.").await;
}

/// The page follows what a package manager does, one opened running on as its
/// entry goes.
#[beet::test(timeout_ms = 60_000)]
async fn follows_what_is_installed_and_removed() {
	let mut desktop = LoginDesktop::boot(&[("Radio", SCRIPTED)]).await;
	let host = &mut desktop.host;
	host.click_text("Applications").await;
	let _radio = open_scripted(host, "Radio").await;
	host.click_text("Applications").await;
	host.wait_for_count("Radio", 2).await;
	LoginDesktop::write(&desktop.entries, "Kettle", SCRIPTED);
	host.wait_for("Kettle").await;
	fs_ext::remove(desktop.entries.join("radio.desktop")).unwrap();
	// its pane's own title alone is left
	host.wait_for_count("Radio", 1).await;
	host.shows("This has ended.").await.xpect_false();
	let _kettle = open_scripted(host, "Kettle").await;
	desktop.arranged().await.xpect_eq("Radio Kettle");
}

/// What each key does is a page of the menu, the workspace package's own.
#[beet::test(timeout_ms = 60_000)]
async fn tells_what_each_key_does() {
	let mut desktop = LoginDesktop::boot(&[]).await;
	let host = &mut desktop.host;
	host.click_text("Keys").await;
	host.wait_for("Goes to the pane to the left.").await;
}

/// The way out ends the runtime once it is pressed, and not as its page is
/// opened.
#[beet::test(timeout_ms = 60_000)]
async fn logs_out() {
	let mut desktop = LoginDesktop::boot(&[]).await;
	let host = &mut desktop.host;
	host.click_text("Log out").await;
	host.wait_for("unsaved work").await;
	// a press is steps past what an exit is there for
	let exit = Store::<Option<AppExit>>::default();
	host.app
		.add_systems(Last, move |mut exits: MessageReader<AppExit>| {
			exit.set(exits.read().last().cloned().or(exit.get()));
		});
	host.app.update();
	exit.get().xpect_none();
	// its user is on the page's first line, its one control next
	host.press(Key::Tab).await;
	host.press(Key::Enter).await;
	exit.get().unwrap().xpect_eq(AppExit::Success);
}

/// A dialog is in a pane of its own beside its program's window, and that pane
/// goes as the dialog does.
#[beet::test(timeout_ms = 60_000)]
async fn shows_a_programs_next_window_while_it_is_open() {
	let mut desktop = LoginDesktop::boot(&[("Radio", SCRIPTED)]).await;
	let host = &mut desktop.host;
	host.click_text("Applications").await;
	let radio = open_scripted(host, "Radio").await;
	let panes = |host: &mut PixelHost| {
		host.app
			.world_mut()
			.query::<&Pane>()
			.iter(host.app.world())
			.count()
	};
	panes(host).xpect_eq(1);
	order(host, &radio, Order::OpenAnother(GREEN)).await;
	poll(host, "a second pane", |host| {
		(panes(host) == 2).then_some(())
	})
	.await;
	// called as the first is, and another opens as that did
	host.app
		.world_mut()
		.query::<&Pane>()
		.iter(host.app.world())
		.map(|pane| (pane.label().to_string(), pane.opener().is_some()))
		.collect::<Vec<_>>()
		.xpect_eq(vec![("Radio".to_string(), true); 2]);
	order(host, &radio, Order::CloseAnother).await;
	poll(host, "its pane goes", |host| {
		(panes(host) == 1).then_some(())
	})
	.await;
	host.shows("This has ended.").await.xpect_false();
	desktop.arranged().await.xpect_eq("Radio");
}

/// The window a program opens as its first closes is where that one was, called
/// as it was.
#[beet::test(timeout_ms = 60_000)]
async fn shows_the_next_window_where_the_first_was() {
	let mut desktop =
		LoginDesktop::boot(&[("Radio", SCRIPTED), ("Kettle", SCRIPTED)]).await;
	let host = &mut desktop.host;
	host.click_text("Applications").await;
	let radio = open_scripted(host, "Radio").await;
	host.click_text("Applications").await;
	let _kettle = open_scripted(host, "Kettle").await;
	host.wait_for_arrangement("Radio Kettle*").await;
	order(host, &radio, Order::Reopen).await;
	host.wait_for_absence("This has ended.").await;
	desktop.arranged().await.xpect_eq("Radio Kettle");
}

/// A pane its user has gone on from is no longer its program's, so the next
/// window opens beside it.
#[beet::test(timeout_ms = 60_000)]
async fn leaves_a_pane_gone_on_from() {
	let mut desktop = LoginDesktop::boot(&[("Radio", SCRIPTED)]).await;
	let host = &mut desktop.host;
	host.click_text("Applications").await;
	let radio = open_scripted(host, "Radio").await;
	let world = host.app.world_mut();
	world
		.query::<&mut Pane>()
		.single_mut(world)
		.unwrap()
		.history
		.push(PaneEntry {
			page: "/keys".into(),
			title: "Keys".into(),
			opener: None,
		});
	host.wait_for("Goes to the pane to the left.").await;
	order(host, &radio, Order::Reopen).await;
	poll(host, "a second pane", |host| {
		let world = host.app.world_mut();
		(world.query::<&Pane>().iter(world).count() == 2).then_some(())
	})
	.await;
	desktop.arranged().await.xpect_eq("Keys Radio");
}

/// A program running already is asked again for a window as a browser is, the
/// second launch exiting at once: the window it opens is what is shown, and
/// where it opens none the one it has.
#[beet::test(timeout_ms = 60_000)]
async fn shows_what_a_program_running_already_opens() {
	const ONLY: &str = r#"Exec=scripted "Blue one" 0,0,255,255 only"#;
	// two names for the one program
	let mut desktop =
		LoginDesktop::boot(&[("Radio", ONLY), ("Wireless", ONLY)]).await;
	let host = &mut desktop.host;
	host.click_text("Applications").await;
	let radio = open_scripted(host, "Radio").await;
	host.click_text("Applications").await;
	host.click_text("Wireless").await;
	host.wait_for_arrangement("Radio*").await;
	host.shows("did not open").await.xpect_false();

	host.click_text("Applications").await;
	host.click_text("Wireless").await;
	order(host, &radio, Order::OpenAnother(GREEN)).await;
	host.wait_for_arrangement("Radio Wireless*").await;
	host.shows("did not open").await.xpect_false();
}
