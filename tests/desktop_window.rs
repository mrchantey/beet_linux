//! The desktop (`examples/desktop`) as a person runs it: this repo's own binary
//! in a window of a display, its keys and clicks sent to that display, its
//! program a real `foot` in its sandbox.
//!
//! What came of each is read off the machine, the files a shell wrote and the
//! processes running, never off the picture. A picture of each step is left in
//! `target/desktop`, to look at.
//!
//! ```sh
//! just test-desktop-window
//! ```
beet::test_main!();

use beet::prelude::*;

/// Where each test leaves its pictures, and a folder of its own.
const RUN: &str = "target/desktop";
/// The display, in device pixels, past the window on every side.
const DISPLAY: UVec2 = UVec2::new(1600, 1000);
/// The window, in device pixels.
const WINDOW: UVec2 = UVec2::new(1280, 720);
/// What the menu opens, by its place there.
const PROGRAM: usize = 0;
const TERMINAL: usize = 1;
const NOTES: usize = 2;
/// The first pane closed, whose subject runs on, listed past what opens.
const UNSHOWN: usize = 3;

/// Three panes are opened, typed into and closed each of its ways, and the next
/// launch, at another scale, finds what is left where it was. A shell open as one
/// ends is found running by the one after.
#[beet::test(timeout_ms = 180_000)]
#[ignore = "needs a display, a gpu adapter and foot: `just test-desktop-window`"]
async fn a_desktop_lives_in_a_window() {
	let run = Desktop::new_run("lives");
	let mut desktop = Desktop::launch(&run, 1.).await;
	desktop.open(NOTES).await;
	desktop.open(TERMINAL).await;
	let job = desktop.file("job");
	desktop
		.type_line(&format!("kept=yes; echo $$ > {}", desktop.file("shell")))
		.await;
	let shell = desktop.wait_for_file("shell").await;
	desktop.type_line(&format!("cat > {job}")).await;

	// a program is typed into, then pressed where it waits to be
	desktop.open(PROGRAM).await;
	let pressed = desktop.marker(1);
	desktop.type_line(&wait_for_press(&pressed)).await;
	desktop.until_still().await;
	Desktop::is_running(&pressed).await.xpect_false();
	desktop.click(UVec2::new(1070, 400)).await;
	Desktop::until_running(&pressed).await;
	Desktop::picture("1-three-panes").await;

	// the job left running is found running, and heard nothing meanwhile
	desktop.key("alt+Left").await;
	desktop.type_line("still here").await;
	desktop.wait_for_file("job").await.xpect_eq("still here");
	desktop.key("ctrl+d").await;

	// a key held as the window loses focus is let go
	desktop.xdotool(&["keydown", "alt"]).await;
	desktop.leave().await;
	desktop.has_keyboard().await.xpect_false();
	desktop.xdotool(&["keyup", "alt"]).await;
	desktop.enter().await;
	desktop.has_keyboard().await.xpect_true();
	let held = desktop.file("held");
	desktop.type_line(&format!("echo words > {held}")).await;
	desktop.wait_for_file("held").await.xpect_eq("words");

	// a closed view leaves its shell running, which is found again
	desktop.key("alt+w").await;
	desktop.until_still().await;
	Desktop::picture("2-view-closed").await;
	desktop.open(UNSHOWN).await;
	desktop
		.type_line(&format!("echo $kept > {}", desktop.file("kept")))
		.await;
	desktop.wait_for_file("kept").await.xpect_eq("yes");

	// an ended shell is gone, and so is a program asked to close
	fs_ext::exists(format!("/proc/{shell}"))
		.unwrap()
		.xpect_true();
	desktop.key("shift+alt+w").await;
	poll("the shell ends", async || {
		(!fs_ext::exists(format!("/proc/{shell}")).unwrap()).then_some(())
	})
	.await;
	desktop.until_still().await;
	Desktop::picture("3-shell-ended").await;
	Desktop::is_running(&pressed).await.xpect_true();
	desktop.key("alt+Right").await;
	desktop.key("shift+alt+w").await;
	Desktop::until_gone(&pressed).await;
	desktop.until_still().await;
	Desktop::picture("4-program-closed").await;
	drop(desktop);

	// at twice the scale, where a press still lands on what is under it
	let mut desktop = Desktop::launch(&run, 2.).await;
	Desktop::picture("5-found-again").await;
	// the middle pane is the shell's, as it was, and opens another there
	desktop.click(UVec2::new(568, 238)).await;
	desktop.until_still().await;
	desktop
		.type_line(&format!(
			"later=yes; echo $SHELL > {}",
			desktop.file("again")
		))
		.await;
	desktop.wait_for_file("again").await.xpect_eq("/bin/bash");
	desktop.open(PROGRAM).await;
	let pressed = desktop.marker(2);
	desktop.type_line(&wait_for_press(&pressed)).await;
	desktop.until_still().await;
	Desktop::picture("6-program-at-two").await;
	desktop.click(UVec2::new(1200, 500)).await;
	Desktop::until_running(&pressed).await;
	drop(desktop);
	// what it ran goes with it
	Desktop::until_gone(&pressed).await;

	// but its shell runs on, typed into by the next launch where it was
	let mut desktop = Desktop::launch(&run, 1.).await;
	Desktop::picture("7-shell-found-running").await;
	desktop.click(UVec2::new(568, 400)).await;
	desktop.until_still().await;
	desktop
		.type_line(&format!("echo $later > {}", desktop.file("later")))
		.await;
	desktop.wait_for_file("later").await.xpect_eq("yes");
	// the last shell's end leaves nothing holding it
	let holder = desktop.file("beet/holder.sock");
	fs_ext::exists(&holder).unwrap().xpect_true();
	desktop.key("shift+alt+w").await;
	poll("what held it is gone", async || {
		(!fs_ext::exists(&holder).unwrap()).then_some(())
	})
	.await;
}

/// Panes split, resized and made tabs are found so by the launch after a kill,
/// each of its shells told the size it had there.
#[beet::test(timeout_ms = 180_000)]
#[ignore = "needs a display, a gpu adapter and foot: `just test-desktop-window`"]
async fn panes_are_found_as_they_were_arranged() {
	/// In the upper and the lower of the two shells stacked beside the page,
	/// and in either where they are tabs.
	const UPPER: UVec2 = UVec2::new(900, 150);
	const LOWER: UVec2 = UVec2::new(900, 600);

	let run = Desktop::new_run("arranged");
	let mut desktop = Desktop::launch(&run, 1.).await;
	desktop.open(NOTES).await;
	desktop.open(TERMINAL).await;
	desktop.type_line("name=upper").await;
	desktop.until_still().await;
	desktop.open(TERMINAL).await;
	desktop.type_line("name=lower").await;
	desktop.until_still().await;
	let thirds = desktop.shell_size().await;

	// split, then the edge beside the stack and the one within it moved
	for chord in [
		"ctrl+alt+Left",
		"shift+alt+Left",
		"shift+alt+Left",
		"shift+alt+Up",
	] {
		desktop.key(chord).await;
		desktop.until_still().await;
	}
	let lower = desktop.shell_size().await;
	desktop.click(UPPER).await;
	desktop.until_still().await;
	let upper = desktop.shell_size().await;
	Desktop::picture("8-split").await;
	lower.name.as_str().xpect_eq("lower");
	upper.name.as_str().xpect_eq("upper");
	(lower.cols > thirds.cols).xpect_true();
	lower.cols.xpect_eq(upper.cols);
	(lower.rows > upper.rows && lower.rows < thirds.rows).xpect_true();
	drop(desktop);

	let mut desktop = Desktop::launch(&run, 1.).await;
	Desktop::picture("9-split-found").await;
	desktop.click(UPPER).await;
	desktop.until_still().await;
	desktop.shell_size().await.xpect_eq(upper.clone());
	desktop.click(LOWER).await;
	desktop.until_still().await;
	desktop.shell_size().await.xpect_eq(lower);

	// as tabs the one shown has the whole of the column
	desktop.key("alt+t").await;
	desktop.until_still().await;
	let tab = desktop.shell_size().await;
	Desktop::picture("10-tabs").await;
	tab.name.as_str().xpect_eq("lower");
	tab.cols.xpect_eq(upper.cols);
	tab.rows.xpect_eq(thirds.rows);
	drop(desktop);

	let mut desktop = Desktop::launch(&run, 1.).await;
	Desktop::picture("11-tabs-found").await;
	desktop.click(UPPER).await;
	desktop.until_still().await;
	desktop.shell_size().await.xpect_eq(tab.clone());
	desktop.key("shift+alt+w").await;
	desktop.until_still().await;
	// the other is the tab behind it
	desktop.key("alt+Next").await;
	desktop.until_still().await;
	desktop.shell_size().await.xpect_eq(ShellSize {
		name: "upper".into(),
		..tab
	});
	desktop.key("shift+alt+w").await;
	desktop.until_still().await;
}

/// What a shell runs to run `command` once the pointer is pressed over it.
fn wait_for_press(command: &str) -> String {
	format!(r"printf '\e[?1000h'; read -rsn6; {command}")
}

/// The size a shell of the desktop was told, by the `$name` it was given.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ShellSize {
	name: String,
	rows: u32,
	cols: u32,
}

/// The desktop running in its window, killed as this is dropped.
struct Desktop {
	_process: ChildHandle,
	/// The folder of its test, where it keeps its records and what holds its
	/// shells listens, a home's own `.local/state` otherwise.
	run: AbsPath,
	/// The window, by the id its display gives it.
	window: String,
	/// The display as last seen.
	seen: Vec<u8>,
}

impl Desktop {
	/// An empty folder for the test called `name`.
	fn new_run(name: &str) -> AbsPath {
		let run = AbsPath::new(format!("{RUN}/{name}")).unwrap();
		fs_ext::remove(&run).ok();
		fs_ext::create_dir_all(&run).unwrap();
		run
	}

	/// Launches it on what `run` holds, at `scale` device pixels to a css px,
	/// resting at its page.
	async fn launch(run: &AbsPath, scale: f32) -> Self {
		let process = ChildProcess::new(env!("CARGO_BIN_EXE_beet-linux"))
			.with_args([
				concat!(
					"--entry=",
					env!("CARGO_MANIFEST_DIR"),
					"/examples/desktop"
				),
				"--server=window,wayland",
			])
			.with_env("WINIT_X11_SCALE_FACTOR", scale.to_string())
			.with_env("SHELL", "/bin/bash")
			// where it keeps its records
			.with_env(fs_ext::WORKSPACE_ROOT, run.to_string())
			// and what holds its shells
			.with_env("XDG_STATE_HOME", run.to_string())
			.without_env("WAYLAND_DISPLAY")
			.spawn()
			.unwrap();
		let mut desktop = Self {
			_process: process,
			run: run.clone(),
			window: String::new(),
			seen: Self::display().await,
		};
		let find = ["search", "--onlyvisible", "--name", "Desktop"];
		poll("its window opens", async || {
			// refused where there is none
			let found = ChildProcess::new("xdotool")
				.with_args(find)
				.run_async_unchecked()
				.await
				.unwrap()
				.stdout;
			desktop.window = String::from_utf8(found)
				.unwrap()
				.lines()
				.last()?
				.to_string();
			Some(())
		})
		.await;
		let window = desktop.window.clone();
		let [width, height] = WINDOW.to_array().map(|side| side.to_string());
		desktop
			.xdotool(&["windowsize", &window, &width, &height])
			.await;
		desktop.enter().await;
		desktop.until_still().await;
		desktop
	}

	/// Opens the `nth` of its menu by the keyboard alone, once it shows.
	async fn open(&mut self, nth: usize) {
		info!("opening the menu's {nth}");
		self.key("alt+o").await;
		for _ in 0..nth {
			self.key("Tab").await;
		}
		self.key("Return").await;
		self.until_still().await;
	}

	/// Types `line` and enters it.
	async fn type_line(&self, line: &str) {
		self.xdotool(&["type", "--delay", "20", line]).await;
		self.key("Return").await;
	}

	async fn key(&self, chord: &str) { self.xdotool(&["key", chord]).await; }

	/// Presses the window at `position`, in its device pixels.
	async fn click(&self, position: UVec2) {
		let [x, y] = position.to_array().map(|side| side.to_string());
		self.xdotool(&["mousemove", "--window", &self.window, &x, &y])
			.await;
		self.xdotool(&["click", "1"]).await;
	}

	/// Gives the window the keyboard.
	async fn enter(&self) {
		self.xdotool(&["windowfocus", "--sync", &self.window]).await;
	}

	/// Leaves the window for the bare display, which the keyboard follows the
	/// pointer over.
	async fn leave(&self) {
		let [x, y] = (DISPLAY - 10).to_array().map(|side| side.to_string());
		self.xdotool(&["mousemove", &x, &y]).await;
		self.xdotool(&["windowfocus", "1"]).await;
	}

	/// Whether the window has the keyboard.
	async fn has_keyboard(&self) -> bool {
		// refused where nothing has it
		let focused = ChildProcess::new("xdotool")
			.with_args(["getwindowfocus", "-f"])
			.run_async_unchecked()
			.await
			.unwrap()
			.stdout;
		String::from_utf8(focused).unwrap().trim() == self.window
	}

	async fn xdotool(&self, args: &[&str]) {
		ChildProcess::new("xdotool")
			.with_args(args.iter().copied())
			.run_async()
			.await
			.unwrap();
	}

	/// Every pixel of the display, rgba.
	async fn display() -> Vec<u8> {
		ChildProcess::new("import")
			.with_args(["-window", "root", "-depth", "8", "rgba:-"])
			.run_async()
			.await
			.unwrap()
			.stdout
	}

	/// Waits until the display has changed since it was last still, and is
	/// still again.
	async fn until_still(&mut self) {
		let before = core::mem::take(&mut self.seen);
		let mut last = before.clone();
		let mut same = 0;
		self.seen = poll("the display changes and is still", async || {
			time_ext::sleep_millis(100).await;
			let seen = Self::display().await;
			same = if seen == last { same + 1 } else { 0 };
			last = seen;
			(last != before && same == 5).then(|| last.clone())
		})
		.await;
	}

	/// Leaves the display as it is in [`RUN`], called `name`.
	async fn picture(name: &str) {
		let png = Raster::from_rgba(DISPLAY, &Self::display().await)
			.unwrap()
			.to_png()
			.unwrap();
		fs_ext::write(format!("{RUN}/{name}.png"), png).unwrap();
	}

	/// The file of this run called `name`, as any shell reads it.
	fn file(&self, name: &str) -> String { format!("{}/{name}", self.run) }

	/// What the shell typed into says its size is.
	async fn shell_size(&mut self) -> ShellSize {
		let file = self.file("size");
		fs_ext::remove(&file).ok();
		self.type_line(&format!("echo $name $(stty size) > {file}"))
			.await;
		let said = self.wait_for_file("size").await;
		self.until_still().await;
		let [name, rows, cols] =
			said.split(' ').collect::<Vec<_>>().try_into().unwrap();
		ShellSize {
			name: name.to_string(),
			rows: rows.parse().unwrap(),
			cols: cols.parse().unwrap(),
		}
	}

	/// The words a shell of the desktop wrote to `name`, once it has.
	async fn wait_for_file(&self, name: &str) -> String {
		let path = self.file(name);
		poll(&format!("`{name}` is written"), async || {
			fs_ext::read_to_string(&path)
				.ok()
				.map(|text| text.trim_end().to_string())
				.filter(|text| !text.is_empty())
		})
		.await
	}

	/// A command that rests, no other of this machine's.
	fn marker(&self, nth: u32) -> String {
		format!("sleep {}", 1_000_000 * nth + std::process::id())
	}

	/// Whether `command` runs on this machine, in a sandbox or out of one.
	async fn is_running(command: &str) -> bool {
		ChildProcess::new("pgrep")
			.with_args(["--exact", "--full", command])
			.run_async_unchecked()
			.await
			.unwrap()
			.status
			.success()
	}

	async fn until_running(command: &str) {
		poll(&format!("`{command}` runs"), async || {
			Self::is_running(command).await.then_some(())
		})
		.await;
	}

	async fn until_gone(command: &str) {
		poll(&format!("`{command}` ends"), async || {
			(!Self::is_running(command).await).then_some(())
		})
		.await;
	}
}

/// Asks `func` until it answers.
async fn poll<Out>(
	waiting: &str,
	mut func: impl AsyncFnMut() -> Option<Out>,
) -> Out {
	let polled = poll_ext::poll_async_with(
		async || {
			Ok(match func().await {
				Some(out) => ControlFlow::Break(out),
				None => ControlFlow::Continue(()),
			})
		},
		Duration::from_secs(20),
		Duration::from_millis(50),
	)
	.await;
	if polled.is_err() {
		Desktop::picture("failed").await;
	}
	polled.unwrap_or_else(|err| panic!("never came to pass: {waiting}, {err}"))
}
