use crate::prelude::*;
use beet::prelude::*;
use std::path::Path;
use std::path::PathBuf;

/// A command the stage walk may run. Each is built by a constructor here and
/// checked against the allowlist again before it runs, so no other verb of
/// `adb`, `rkdeveloptool` or `fastboot` can ever reach the board: no flash,
/// erase, write, `oem`, `flashing`, `set_active` or other reboot target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WalkCommand {
	program: SmolStr,
	args: Vec<SmolStr>,
}

impl WalkCommand {
	/// `adb -t <transport> reboot loader`, from stock Android to the vendor
	/// loader, setting only the volatile boot-mode register.
	pub fn reboot_loader(transport: &AdbTransport) -> Self {
		Self::new("adb", ["-t", transport.id(), "reboot", "loader"])
	}
	/// `rkdeveloptool ld`, which lists rockusb devices.
	pub fn rk_list() -> Self { Self::new("rkdeveloptool", ["ld"]) }
	/// `rkdeveloptool rd 3`, from the loader to maskrom.
	pub fn rk_reset_maskrom() -> Self {
		Self::new("rkdeveloptool", ["rd", "3"])
	}
	/// `rkdeveloptool db <loader>`, sending DDR init and our U-Boot to
	/// maskrom, which runs them from RAM.
	pub fn rk_download_boot(loader: &Path) -> Self {
		Self::new("rkdeveloptool", ["db", &loader.to_string_lossy()])
	}
	/// `fastboot boot <image>`, sending our kernel to our U-Boot, which runs
	/// it from RAM.
	pub fn fastboot_boot(image: &Path) -> Self {
		Self::new("fastboot", ["boot", &image.to_string_lossy()])
	}
	/// `stty -F /dev/<tty> raw -echo`, so the host never echoes the
	/// kernel's console back into it.
	pub fn tty_raw(tty: &str) -> Self {
		Self::new("stty", ["-F", &format!("/dev/{tty}"), "raw", "-echo"])
	}
	/// `timeout <secs> cat /dev/<tty>`, a bounded read of the kernel's
	/// console.
	pub fn tty_read(tty: &str, secs: u64) -> Self {
		Self::new("timeout", [
			&secs.to_string(),
			"cat",
			&format!("/dev/{tty}"),
		])
	}

	fn new<'a>(program: &str, args: impl IntoIterator<Item = &'a str>) -> Self {
		Self {
			program: program.into(),
			args: args.into_iter().map(SmolStr::new).collect(),
		}
	}

	/// Refuses anything but the allowlisted invocations.
	pub fn check(&self) -> Result<()> {
		let args = self.args.iter().map(SmolStr::as_str).collect::<Vec<_>>();
		let allowed = match (self.program.as_str(), args.as_slice()) {
			("adb", ["-t", id, "reboot", "loader"]) => is_number(id),
			("rkdeveloptool", ["ld"]) | ("rkdeveloptool", ["rd", "3"]) => true,
			("rkdeveloptool", ["db", file]) | ("fastboot", ["boot", file]) => {
				is_file_arg(file)
			}
			("stty", ["-F", tty, "raw", "-echo"]) => is_acm_tty(tty),
			("timeout", [secs, "cat", tty]) => {
				is_number(secs) && is_acm_tty(tty)
			}
			_ => false,
		};
		if !allowed {
			bevybail!(
				"refused `{self}`: not an allowlisted stage walk command"
			);
		}
		Ok(())
	}

	/// The checked process.
	pub fn into_process(self) -> Result<ChildProcess> {
		self.check()?;
		ChildProcess::new(self.program).with_args(self.args).xok()
	}

	/// Runs the checked process, killing it if it has not exited within
	/// `limit`, since `rkdeveloptool` waits on the board without a timeout.
	pub async fn run_bounded(self, limit: Duration) -> Result<()> {
		let display = self.to_string();
		let mut command = self.into_process()?.into_command_async();
		command.kill_on_drop(true);
		let output = async_ext::timeout(limit, command.output())
			.await
			.map_err(|_| {
				bevyhow!(
					"`{display}` did not finish within {}s",
					limit.as_secs()
				)
			})??;
		if !output.status.success() {
			// rkdeveloptool reports its failures on stdout
			bevybail!(
				"`{display}` failed with {}: {} {}",
				output.status,
				String::from_utf8_lossy(&output.stdout).trim(),
				String::from_utf8_lossy(&output.stderr).trim()
			);
		}
		Ok(())
	}
}

impl core::fmt::Display for WalkCommand {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		write!(f, "{}", self.program)?;
		for arg in &self.args {
			write!(f, " {arg}")?;
		}
		Ok(())
	}
}

fn is_number(text: &str) -> bool {
	!text.is_empty() && text.chars().all(|ch| ch.is_ascii_digit())
}

/// A path argument that can never be read as an option.
fn is_file_arg(text: &str) -> bool {
	!text.is_empty() && !text.starts_with('-')
}

fn is_acm_tty(path: &str) -> bool {
	path.strip_prefix("/dev/ttyACM").is_some_and(is_number)
}

/// One step of the RAM boot: a command run from one stage, expected to reach
/// the next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WalkStep {
	/// Stock Android to the vendor loader.
	RebootLoader,
	/// The vendor loader to maskrom.
	ResetToMaskrom,
	/// Maskrom to our U-Boot, from RAM.
	DownloadBoot,
	/// Our U-Boot to our kernel, from RAM.
	FastbootBoot,
}

impl WalkStep {
	/// Every step, in walk order.
	pub const ALL: [Self; 4] = [
		Self::RebootLoader,
		Self::ResetToMaskrom,
		Self::DownloadBoot,
		Self::FastbootBoot,
	];

	/// The stage the step runs from.
	pub fn from(&self) -> UsbStage {
		match self {
			Self::RebootLoader => UsbStage::AndroidAdb,
			Self::ResetToMaskrom => UsbStage::Loader,
			Self::DownloadBoot => UsbStage::Maskrom,
			Self::FastbootBoot => UsbStage::Fastboot,
		}
	}

	/// The stage the step must reach.
	pub fn to(&self) -> UsbStage {
		match self {
			Self::RebootLoader => UsbStage::Loader,
			Self::ResetToMaskrom => UsbStage::Maskrom,
			Self::DownloadBoot => UsbStage::Fastboot,
			Self::FastbootBoot => UsbStage::Kernel,
		}
	}

	/// How many times the step's command may run before the walk fails. The
	/// vendor loader enumerates a moment before it answers rockusb, so a
	/// `rd 3` sent at once is refused, and refused harmlessly.
	pub fn attempts(&self) -> usize {
		match self {
			Self::ResetToMaskrom => 3,
			_ => 1,
		}
	}

	/// The step's command for `plan`. Only the reboot addresses the board's
	/// ADB transport, refusing without one.
	pub fn command(
		&self,
		plan: &RamBootPlan,
		transport: Option<&AdbTransport>,
	) -> Result<WalkCommand> {
		match self {
			Self::RebootLoader => match transport {
				Some(transport) => WalkCommand::reboot_loader(transport),
				None => bevybail!(
					"rebooting to the loader needs the board's ADB transport"
				),
			},
			Self::ResetToMaskrom => WalkCommand::rk_reset_maskrom(),
			Self::DownloadBoot => {
				WalkCommand::rk_download_boot(&plan.loader_path)
			}
			Self::FastbootBoot => WalkCommand::fastboot_boot(&plan.boot_image),
		}
		.xok()
	}

	/// The wait for the step's stage, allowing only its own stage and an
	/// empty bus while the board re-enumerates.
	pub fn wait(&self, timeout: Duration) -> StageWait {
		StageWait::new(self.to(), timeout)
			.with_allowed([self.from(), UsbStage::Absent])
	}
}

/// Follows a board toward one stage, logging each new stage it shows.
#[derive(Debug, Clone)]
pub struct StageWait {
	target: UsbStage,
	/// Stages allowed on the way, `None` allowing every known stage.
	allowed: Option<Vec<UsbStage>>,
	timeout: Duration,
	last: Option<UsbStage>,
	log: String,
}

/// Whether a [`StageWait`] is done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitState {
	/// Still on the way.
	Waiting,
	/// The target stage showed.
	Reached,
}

impl StageWait {
	/// A wait for `target` that allows every known stage on the way.
	pub fn new(target: UsbStage, timeout: Duration) -> Self {
		Self {
			target,
			allowed: None,
			timeout,
			last: None,
			log: String::new(),
		}
	}

	/// Only `allowed` may show on the way, any other known stage failing the
	/// wait at once.
	pub fn with_allowed(
		mut self,
		allowed: impl IntoIterator<Item = UsbStage>,
	) -> Self {
		self.allowed = Some(allowed.into_iter().collect());
		self
	}

	/// Each new stage with the seconds it showed at.
	pub fn log(&self) -> &str { &self.log }

	/// Takes one observation `elapsed` into the wait, failing on an
	/// unexpected identity, a stage off the way or the timeout, each naming
	/// the last stage seen.
	pub fn observe(
		&mut self,
		observed: Result<UsbStage>,
		elapsed: Duration,
	) -> Result<WaitState> {
		let stage = match observed {
			Ok(stage) => stage,
			Err(err) => bevybail!(
				"{}stopped at an unexpected identity after {:.1}s: {err}",
				self.log,
				elapsed.as_secs_f32()
			),
		};
		if self.last != Some(stage) {
			self.log.push_str(&format!(
				"{:>6.1}s {stage:?}\n",
				elapsed.as_secs_f32()
			));
			self.last = Some(stage);
		}
		if stage == self.target {
			return WaitState::Reached.xok();
		}
		if let Some(allowed) = &self.allowed
			&& !allowed.contains(&stage)
		{
			bevybail!(
				"{}left the walk at {stage:?} while waiting for {:?}",
				self.log,
				self.target
			);
		}
		if elapsed > self.timeout {
			bevybail!(
				"{}timeout after {}s waiting for {:?}, last stage {stage:?}",
				self.log,
				self.timeout.as_secs(),
				self.target
			);
		}
		WaitState::Waiting.xok()
	}

	/// Polls the board each second until the wait ends, answering its log
	/// and the bus the target showed on.
	pub async fn run(
		mut self,
		stock: &StockAndroid,
	) -> Result<(String, UsbBus)> {
		let start = Instant::now();
		loop {
			let observed = UsbStage::current(stock).await;
			let bus = observed.as_ref().ok().map(|(_, bus)| bus.clone());
			let state = self
				.observe(observed.map(|(stage, _)| stage), start.elapsed())?;
			if state == WaitState::Reached {
				return (self.log, bus.unwrap_or_default()).xok();
			}
			time_ext::sleep(Duration::from_secs(1)).await;
		}
	}
}

/// What one RAM boot sends and expects, with the bounds on each wait.
#[derive(Debug, Clone)]
pub struct RamBootPlan {
	/// U-Boot's `usb471` and `usb472` images, merged for the board's SoC.
	pub loader: RkBootLoader,
	/// Where the merged loader is written for `rkdeveloptool db` to read.
	pub loader_path: PathBuf,
	/// The boot image `fastboot boot` sends.
	pub boot_image: PathBuf,
	/// The build marker our U-Boot and kernel must both report.
	pub marker: SmolStr,
	/// Bound on each stage transition.
	pub stage_timeout: Duration,
	/// Bound on reading the kernel's console for the marker.
	pub marker_timeout: Duration,
	/// Bound on the operator's power cycle back to Android.
	pub return_timeout: Duration,
}

impl RamBootPlan {
	/// The console line our kernel prints, followed by the build marker.
	pub const MARKER_PREFIX: &str = "BEET_MARKER ";
	/// The most console lines kept in the record.
	const MAX_LOG_LINES: usize = 200;

	/// The plan for `board`'s last build: its U-Boot images merged for its
	/// SoC, its boot image and its build marker, with the default bounds.
	/// Refuses a board without a SoC, or a build that is missing, for
	/// another board or carries a malformed marker.
	pub fn from_build(board: &Board) -> Result<Self> {
		let Some(soc) = &board.soc else {
			bevybail!("board `{}` declares no `soc`", board.name);
		};
		let images = board.images_dir()?.into_abs();
		let read = |name: &str| -> Result<Vec<u8>> {
			fs_ext::read(images.join(name)).map_err(|err| {
				bevyhow!(
					"{err}, build it first with `just cli {}/build`",
					board.name
				)
			})
		};
		let build = String::from_utf8(read("beet-build")?)?;
		let field = |key: &str| {
			build.lines().find_map(|line| {
				line.strip_prefix(key)?.strip_prefix('=').map(SmolStr::new)
			})
		};
		if field("BEET_BOARD").as_deref() != Some(board.name.as_str()) {
			bevybail!("the build in {images} is not for `{}`", board.name);
		}
		let marker = field("BEET_BUILD").unwrap_or_default();
		Self::check_marker(&marker)?;
		Self {
			loader: RkBootLoader::merge_u_boot(
				soc,
				&read("u-boot-rockchip-usb471.bin")?,
				&read("u-boot-rockchip-usb472.bin")?,
			)?,
			loader_path: board
				.build_dir()?
				.try_join("ram-boot/loader.bin")?
				.into_abs()
				.into(),
			boot_image: images.join("boot.img").into(),
			marker,
			stage_timeout: Duration::from_secs(60),
			marker_timeout: Duration::from_secs(30),
			return_timeout: Duration::from_secs(900),
		}
		.xok()
	}

	/// Refuses a marker a product string or console line could not carry.
	pub fn check_marker(marker: &str) -> Result<()> {
		if marker.is_empty()
			|| marker.len() > 64
			|| !marker
				.chars()
				.all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
		{
			bevybail!(
				"the build marker `{marker}` must be 1 to 64 ascii letters, digits or `-`"
			);
		}
		Ok(())
	}

	/// Refuses a gadget whose product string carries another build's marker.
	pub fn check_gadget(&self, bus: &UsbBus) -> Result<()> {
		let device = bus
			.matching(&[BeetGadget::USB_ID])
			.into_iter()
			.next()
			.ok_or_else(|| {
				bevyhow!("no {} gadget on the bus", BeetGadget::USB_ID)
			})?;
		match BeetGadget::marker(device) {
			Some(marker) if marker == self.marker => Ok(()),
			other => bevybail!(
				"wrong build marker: `{}` reports {other:?}, expected `{}`",
				device.product,
				self.marker
			),
		}
	}

	/// The console text, bounded and redacted, once it shows this build's
	/// marker line, refusing another build's marker or none.
	pub fn read_marker(&self, console: &str) -> Result<String> {
		let lines = console
			.lines()
			.take(Self::MAX_LOG_LINES)
			.map(redact_line)
			.collect::<Vec<_>>();
		let markers = lines
			.iter()
			.filter_map(|line| line.trim().strip_prefix(Self::MARKER_PREFIX))
			.map(str::trim)
			.collect::<Vec<_>>();
		if markers.iter().any(|marker| *marker == self.marker) {
			return lines.join("\n").xok();
		}
		match markers.first() {
			Some(other) => bevybail!(
				"wrong build marker on the console: `{other}`, expected `{}`",
				self.marker
			),
			None => bevybail!(
				"no `{}` line in {} console lines",
				Self::MARKER_PREFIX.trim(),
				lines.len()
			),
		}
	}

	/// The return test: the board back on stock Android, matching its
	/// profile, with a boot count past `before`.
	pub fn check_return(
		stock: &StockAndroid,
		capture: &Capture,
		before: u64,
	) -> Result<String> {
		let mismatches = stock.evaluate(capture);
		if !mismatches.is_empty() {
			bevybail!(
				"returned to Android but it does not match its stock profile:\n{}",
				mismatches.join("\n")
			);
		}
		let after = capture
			.get("android.boot_count")
			.and_then(|count| count.parse::<u64>().ok())
			.ok_or_else(|| bevyhow!("the capture has no boot count"))?;
		if after <= before {
			bevybail!(
				"the boot count did not advance: {before} before, {after} after"
			);
		}
		format!(
			"returned to stock Android, boot count {before} to {after}, match\n"
		)
		.xok()
	}

	/// What the walk would run and send, without running or sending it.
	pub fn dry_run(&self, transport: Option<&AdbTransport>) -> String {
		let mut out = String::from("dry run, nothing is run or sent:\n");
		for step in WalkStep::ALL {
			let command = step.command(self, transport).map_or_else(
				// no board on ADB now: the walk selects it as `inspect` does
				|_| "adb -t <transport> reboot loader".to_string(),
				|command| command.to_string(),
			);
			out.push_str(&format!(
				"{:?} -> run `{command}`, expect {:?} within {}s\n",
				step.from(),
				step.to(),
				self.stage_timeout.as_secs()
			));
		}
		let loader = self.loader.to_bytes();
		out.push_str(&format!(
			"write loader {}: {} bytes for rk{}, sha256 {}\n",
			self.loader_path.display(),
			loader.len(),
			self.loader.chip(),
			digest_ext::hex::<sha2::Sha256>(&loader)
		));
		for entry in self.loader.to_string().lines() {
			out.push_str(&format!("  {entry}\n"));
		}
		out.push_str(&format!(
			"send boot image {}: {}\n",
			self.boot_image.display(),
			describe_file(&self.boot_image)
		));
		out.push_str(&format!(
			"Kernel -> read the ACM console for {}s, expect `{}{}`\n",
			self.marker_timeout.as_secs(),
			Self::MARKER_PREFIX,
			self.marker
		));
		out.push_str(&format!(
			"then the operator power cycles the board, and within {}s `inspect` must match with an advanced boot count\n",
			self.return_timeout.as_secs()
		));
		out
	}
}

/// A file's size and sha256, or why it cannot be sent.
fn describe_file(path: &Path) -> String {
	match (
		fs_ext::file_size(path),
		digest_ext::hex_file::<sha2::Sha256>(path),
	) {
		(Ok(size), Ok(hash)) => format!("{size} bytes, sha256 {hash}"),
		_ => "missing, the walk refuses to run without it".into(),
	}
}

/// A console line with MAC addresses and serial numbers replaced.
fn redact_line(line: &str) -> String {
	line.split(' ')
		.map(|token| {
			let lower = token.to_lowercase();
			if Capture::is_mac(
				token.trim_matches(|ch: char| {
					!ch.is_ascii_hexdigit() && ch != ':'
				}),
			) {
				"<mac>".to_string()
			} else if lower.contains("serial")
				&& (token.contains('=') || token.contains(':'))
			{
				let key = token.split(['=', ':']).next().unwrap_or_default();
				format!("{key}=<redacted>")
			} else {
				token.to_string()
			}
		})
		.collect::<Vec<_>>()
		.join(" ")
}

#[cfg(test)]
mod test {
	use super::*;

	macro_rules! fixture {
		($name:literal) => {
			include_str!(concat!("../../boards/pidgeot/fixtures/", $name))
		};
	}

	fn plan() -> RamBootPlan {
		RamBootPlan {
			loader: RkBootLoader::merge_u_boot("rk3326", &[1; 100], &[2; 100])
				.unwrap(),
			loader_path: "out/pidgeot/loader.bin".into(),
			boot_image: "out/pidgeot/boot.img".into(),
			marker: "f1x7ure0".into(),
			stage_timeout: Duration::from_secs(30),
			marker_timeout: Duration::from_secs(20),
			return_timeout: Duration::from_secs(600),
		}
	}

	fn secs(secs: u64) -> Duration { Duration::from_secs(secs) }

	fn transport() -> AdbTransport {
		let (stock, _) = StockAndroid::pidgeot_fixture();
		let bus = UsbBus::parse(fixture!("bus_adb.txt")).unwrap();
		AdbTransport::select(&stock, fixture!("adb_one.txt"), &bus).unwrap()
	}

	#[beet::test]
	fn every_walk_command_is_allowed() {
		for step in WalkStep::ALL {
			step.command(&plan(), Some(&transport()))
				.unwrap()
				.check()
				.unwrap();
		}
		WalkStep::RebootLoader
			.command(&plan(), None)
			.unwrap_err()
			.to_string()
			.xpect_contains("needs the board's ADB transport");
		for command in [
			WalkCommand::rk_list(),
			WalkCommand::tty_raw("ttyACM0"),
			WalkCommand::tty_read("ttyACM0", 20),
		] {
			command.check().unwrap();
		}
	}

	#[beet::test]
	fn refuses_forbidden_verbs() {
		for (program, args) in [
			("rkdeveloptool", vec!["wl", "0", "boot.img"]),
			("rkdeveloptool", vec!["ef"]),
			("rkdeveloptool", vec!["ul", "loader.bin"]),
			("rkdeveloptool", vec!["rd"]),
			("fastboot", vec!["flash", "boot", "boot.img"]),
			("fastboot", vec!["erase", "misc"]),
			("fastboot", vec!["oem", "unlock"]),
			("fastboot", vec!["flashing", "unlock"]),
			("fastboot", vec!["set_active", "a"]),
			("fastboot", vec!["boot", "--slot=all"]),
			("adb", vec!["-t", "2", "reboot", "bootloader"]),
			("adb", vec!["-t", "2", "reboot", "fastboot"]),
			("adb", vec!["shell", "reboot"]),
			("stty", vec!["-F", "/dev/sda", "raw", "-echo"]),
			("timeout", vec!["5", "cat", "/dev/mmcblk0"]),
			("sh", vec!["-c", "true"]),
		] {
			WalkCommand::new(program, args)
				.into_process()
				.unwrap_err()
				.to_string()
				.xpect_contains("not an allowlisted");
		}
	}

	#[beet::test]
	fn walks_each_stage() {
		for step in WalkStep::ALL {
			let mut wait = step.wait(secs(30));
			wait.observe(Ok(step.from()), secs(0))
				.unwrap()
				.xpect_eq(WaitState::Waiting);
			wait.observe(Ok(UsbStage::Absent), secs(1))
				.unwrap()
				.xpect_eq(WaitState::Waiting);
			wait.observe(Ok(step.to()), secs(3))
				.unwrap()
				.xpect_eq(WaitState::Reached);
			wait.log().xpect_contains("3.0s");
		}
	}

	#[beet::test]
	fn a_stalled_stage_times_out_naming_it() {
		let mut wait = WalkStep::DownloadBoot.wait(secs(30));
		wait.observe(Ok(UsbStage::Maskrom), secs(0)).unwrap();
		wait.observe(Ok(UsbStage::Absent), secs(2)).unwrap();
		wait.observe(Ok(UsbStage::Absent), secs(31))
			.unwrap_err()
			.to_string()
			.xpect_contains(
				"timeout after 30s waiting for Fastboot, last stage Absent",
			);
	}

	#[beet::test]
	fn stops_off_the_walk() {
		let (stock, _) = StockAndroid::pidgeot_fixture();
		let mut wait = WalkStep::DownloadBoot.wait(secs(30));
		wait.observe(Ok(UsbStage::Maskrom), secs(0)).unwrap();
		// the board fell back to Android instead of our U-Boot
		wait.observe(Ok(UsbStage::AndroidAdb), secs(9))
			.unwrap_err()
			.to_string()
			.xpect_contains("left the walk at AndroidAdb");
		let recovery = UsbBus::parse(fixture!("bus_recovery.txt")).unwrap();
		let mut wait = WalkStep::FastbootBoot.wait(secs(30));
		wait.observe(UsbStage::classify(&stock, &recovery, ""), secs(1))
			.unwrap_err()
			.to_string()
			.xpect_contains("unexpected identity");
	}

	#[beet::test]
	fn checks_the_gadget_marker() {
		let fastboot = UsbBus::parse(fixture!("bus_fastboot.txt")).unwrap();
		plan().check_gadget(&fastboot).unwrap();
		RamBootPlan {
			marker: "0ther000".into(),
			..plan()
		}
		.check_gadget(&fastboot)
		.unwrap_err()
		.to_string()
		.xpect_contains("wrong build marker");
		RamBootPlan::check_marker("f1x7ure0").unwrap();
		RamBootPlan::check_marker("bad marker; rm").unwrap_err();
	}

	#[beet::test]
	fn reads_the_console_marker_redacted() {
		let log = plan().read_marker(fixture!("acm_marker.txt")).unwrap();
		log.xpect_contains("BEET_MARKER f1x7ure0")
			.xpect_contains("wlan0 <mac>")
			.xpect_contains("androidboot.serialno=<redacted>")
			.xnot()
			.xpect_contains("ABCDEF123456");
		plan()
			.read_marker(fixture!("acm_wrong_marker.txt"))
			.unwrap_err()
			.to_string()
			.xpect_contains("wrong build marker on the console");
		plan()
			.read_marker(fixture!("acm_no_marker.txt"))
			.unwrap_err()
			.to_string()
			.xpect_contains("no `BEET_MARKER` line");
	}

	#[beet::test]
	fn the_return_test_needs_an_advanced_boot_count() {
		let (stock, capture) = StockAndroid::pidgeot_fixture();
		RamBootPlan::check_return(&stock, &capture, 161)
			.unwrap()
			.xpect_contains("161 to 162");
		RamBootPlan::check_return(&stock, &capture, 162)
			.unwrap_err()
			.to_string()
			.xpect_contains("did not advance");
	}

	#[beet::test]
	fn a_dry_run_sends_nothing() {
		plan()
			.dry_run(Some(&transport()))
			.xpect_contains("adb -t 2 reboot loader");
		let out = plan().dry_run(None);
		out.xpect_contains("dry run, nothing is run or sent")
			.xpect_contains("adb -t <transport> reboot loader")
			.xpect_contains("rkdeveloptool rd 3")
			.xpect_contains("rkdeveloptool db out/pidgeot/loader.bin")
			.xpect_contains("471 usb471 2048 bytes, 1 ms")
			.xpect_contains("fastboot boot out/pidgeot/boot.img")
			.xpect_contains("missing, the walk refuses to run without it")
			.xpect_contains("BEET_MARKER f1x7ure0");
	}
}
