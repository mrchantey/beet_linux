use crate::prelude::*;
use beet::exports::futures_lite::future;
use beet::prelude::*;
use std::net::Ipv4Addr;
use std::net::SocketAddr;

/// The Ethernet between this host and a board running its own kernel: the
/// command line that addresses it, the kernel log it sends, the build it
/// answers with and the runtime serving its package.
///
/// This host opens both conversations, so its firewall needs no rule for
/// either: a board's packets are only ever replies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NetbootLink {
	host_address: Ipv4Addr,
	board_address: Ipv4Addr,
	/// Whether the board is served a boot with a root shell on its console.
	recovery: bool,
}

impl NetbootLink {
	/// The board's interface, the kernel's own name for its one Ethernet.
	const INTERFACE: &str = "eth0";
	/// The port the board sends its kernel log from.
	const LOG_SOURCE_PORT: u16 = 6665;
	/// The port this host reads the board's kernel log on.
	const LOG_TARGET_PORT: u16 = 6666;
	/// The port `beet-boot-report.socket` answers on.
	const REPORT_PORT: u16 = 7341;
	/// The most this host takes of a runtime's answer.
	const RUNTIME_BOUNDS: AnswerBounds = AnswerBounds {
		max_bytes: 16 * 1024 * 1024,
		timeout: Duration::from_secs(30),
	};
	/// How long a board on another boot is given to leave the network.
	const REBOOT_WAIT: Duration = Duration::from_secs(20);
	/// How long a report may take, past the two minutes the board gives its
	/// startup and the two its runtime.
	const REPORT_WAIT: Duration = Duration::from_secs(300);
	/// The questions in a row a board may take with no marker answered, ie
	/// while it shuts down.
	const UNANSWERED: usize = 60;

	/// The link `host` declares.
	pub fn new(host: &NetbootHost) -> Result<Self> {
		Self {
			host_address: host.ipv4()?,
			board_address: host.board_ipv4()?,
			recovery: false,
		}
		.xok()
	}

	/// Serves a boot with a root shell on the board's console, or without.
	pub fn with_recovery(mut self, recovery: bool) -> Self {
		self.recovery = recovery;
		self
	}

	/// The kernel command line `board` is served: its console, its address
	/// with no gateway, so it reaches this host alone, and where its log
	/// goes. A [recovery](Self::with_recovery) boot's root shell is asked for
	/// here and nowhere else.
	pub fn command_line(&self, board: &Board) -> String {
		let Self {
			host_address,
			board_address,
			..
		} = self;
		let interface = Self::INTERFACE;
		[
			format!("console={},115200", board.console),
			format!(
				"ip={board_address}:{host_address}::255.255.255.0:beet:{interface}:off"
			),
			"net.ifnames=0".into(),
			"ipv6.disable=1".into(),
			format!(
				"netconsole.netconsole={}@{board_address}/{interface},{}@{host_address}/",
				Self::LOG_SOURCE_PORT,
				Self::LOG_TARGET_PORT
			),
		]
		.into_iter()
		.chain(
			self.recovery
				.then(|| format!("systemd.debug_shell={}", board.console)),
		)
		.collect::<Vec<_>>()
		.join(" ")
		.xmap(|line| format!("{line}\n"))
	}

	/// Prints the board's kernel log, redacted, until dropped.
	///
	/// The log arrives in answer to the datagram this sends every second,
	/// which is what lets it through a firewall that drops the uninvited.
	pub async fn follow_log(&self) -> Result<()> {
		let socket = AsyncIoUdpEndpoint
			.bind(SocketAddr::from((self.host_address, Self::LOG_TARGET_PORT)))
			.await?;
		let board =
			SocketAddr::from((self.board_address, Self::LOG_SOURCE_PORT));
		future::or(
			Self::invite_log(&socket, board),
			Self::print_log(&socket, board),
		)
		.await
	}

	/// Sends `board` an empty datagram every second.
	async fn invite_log(
		socket: &AsyncIoUdpSocket,
		board: SocketAddr,
	) -> Result<()> {
		loop {
			// refused while no board holds the address
			socket.send_to(&[], board).await.ok();
			time_ext::sleep(Duration::from_secs(1)).await;
		}
	}

	/// Prints each line `board` sends, a long one arriving in fragments.
	async fn print_log(
		socket: &AsyncIoUdpSocket,
		board: SocketAddr,
	) -> Result<()> {
		let mut buf = [0u8; 2048];
		let mut partial = String::new();
		loop {
			let (len, sender) = socket.recv_from(&mut buf).await?;
			if sender != board {
				continue;
			}
			partial.push_str(&String::from_utf8_lossy(&buf[..len]));
			while let Some(end) = partial.find('\n') {
				let line = partial.drain(..=end).collect::<String>();
				cross_log!("kernel   {}", redact(line.trim_end()));
			}
		}
	}

	/// Asks the board which boot it runs until it proves `build`, answering
	/// its report. A board on another build, or with a recovery shell where
	/// none is served or the reverse, reboots into the boot served, once: one
	/// that comes back to another again is refused, as are a failed boot and a
	/// board that goes on taking the question with no marker answered.
	pub async fn prove(&self, build: &BuildMarker) -> Result<String> {
		let mut rebooted = false;
		let mut unanswered = 0;
		loop {
			// nothing listens until the board's userspace is up
			let Some(stream) = self.connect().await else {
				time_ext::sleep(Duration::from_secs(1)).await;
				continue;
			};
			let report = self.request_report(stream, build).await;
			match BootAnswer::parse(&report, build)? {
				BootAnswer::Ready => return redact(&report).xok(),
				BootAnswer::OtherBoot(running) => {
					let difference = self.difference(&running, build);
					if rebooted {
						bevybail!("after a reboot, {difference}");
					}
					cross_log!("reboot   {difference}");
					rebooted = true;
					unanswered = 0;
					time_ext::sleep(Self::REBOOT_WAIT).await;
				}
				BootAnswer::None => {
					unanswered += 1;
					if unanswered == Self::UNANSWERED {
						bevybail!(
							"the board took the question {unanswered} times and answered no marker"
						);
					}
					time_ext::sleep(Duration::from_secs(1)).await
				}
			}
		}
	}

	/// How the boot of build `running` differs from the one served.
	fn difference(&self, running: &str, build: &BuildMarker) -> String {
		match (running == build.0, self.recovery) {
			(false, _) => {
				format!("the board runs build {running}, not {build}")
			}
			(true, true) => format!(
				"the board runs build {build} without the recovery shell served"
			),
			(true, false) => format!(
				"the board runs build {build} with a recovery shell, and none is served"
			),
		}
	}

	/// What the board is asked, the boot served: its build, then `recovery`
	/// where it opens a shell.
	fn question(&self, build: &BuildMarker) -> String {
		match self.recovery {
			true => format!("{build} recovery\n"),
			false => format!("{build}\n"),
		}
	}

	/// A connection to the board's report, `None` where nothing listens.
	async fn connect(&self) -> Option<AsyncIoStream> {
		let addr = SocketAddr::from((self.board_address, Self::REPORT_PORT));
		async_ext::timeout(Duration::from_secs(5), AsyncIoStream::connect(addr))
			.await
			.ok()?
			.ok()
	}

	/// The board's report of the boot it runs, empty where it hung up or took
	/// too long.
	async fn request_report(
		&self,
		mut stream: AsyncIoStream,
		build: &BuildMarker,
	) -> String {
		let answer = async {
			stream.write_all(self.question(build).as_bytes()).await?;
			stream.read_to_end().await
		};
		match async_ext::timeout(Self::REPORT_WAIT, answer).await {
			Ok(Ok(report)) => String::from_utf8_lossy(&report).into_owned(),
			Ok(Err(_)) => String::new(),
			Err(_) => {
				cross_log!(
					"silent   the board took the question and answered nothing in {}s, asking again",
					Self::REPORT_WAIT.as_secs()
				);
				String::new()
			}
		}
	}

	/// What the board's runtime answers at `path`, ie `image/build`, as text.
	pub async fn get_runtime(&self, path: &str) -> Result<String> {
		Request::get(self.runtime_url(path))
			.with_bounds(Self::RUNTIME_BOUNDS)
			.send()
			.await?
			.into_result()
			.await?
			.text()
			.await
	}

	/// The url of `path` on the board's runtime.
	fn runtime_url(&self, path: &str) -> String {
		format!(
			"http://{}:{DEFAULT_HTTP_PORT}/{}",
			self.board_address,
			path.trim_start_matches('/')
		)
	}

	/// Refuses a board whose runtime does not answer this host with `build`,
	/// answering a line saying it did.
	pub async fn prove_runtime(&self, build: &BuildMarker) -> Result<String> {
		build.check_runtime(&self.get_runtime(BuildMarker::ROUTE).await?)?;
		format!(
			"runtime  {} answers {build}\n",
			self.runtime_url(BuildMarker::ROUTE)
		)
		.xok()
	}
}

/// Answers what the board's runtime does at a path of its package, over the
/// Ethernet to it, ie `rpi3/runtime/image/build` for the build it runs. It needs
/// no login, as nothing but this host is on that network.
#[action(exchange)]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
pub async fn NetbootRuntimeGet(
	/// The path asked for, ie `image/build`.
	#[param(path, rest)]
	path: String,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	NetbootLink::new(&NetbootHost::of(&cx.caller).await?)?
		.get_runtime(&path)
		.await
}

/// A build's content hash, `images/build.sh`'s, which its image answers with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildMarker(SmolStr);

impl std::fmt::Display for BuildMarker {
	fn fmt(&self, fmt: &mut std::fmt::Formatter) -> std::fmt::Result {
		self.0.fmt(fmt)
	}
}

impl BuildMarker {
	/// The route an image's runtime answers its marker on.
	const ROUTE: &'static str = "image/build";

	/// A marker, twelve lowercase hex digits.
	pub fn parse(text: &str) -> Result<Self> {
		let text = text.trim();
		if text.len() != 12
			|| !text.chars().all(|ch| matches!(ch, '0'..='9' | 'a'..='f'))
		{
			bevybail!("`{text}` is not a build marker");
		}
		Self(text.into()).xok()
	}

	/// The marker of the last build of `manifest`'s image.
	pub fn of(manifest: &BoardManifest) -> Result<Self> {
		let path = manifest.images_dir()?.try_join("beet-build")?.into_abs();
		if !fs_ext::exists(&path)? {
			bevybail!(
				"image `{1}` of board `{0}` has no build, run `{0}/build --image={1}` first",
				manifest.board().name,
				manifest.image().name
			);
		}
		Self::parse(&fs_ext::read_to_string(&path)?)
	}

	/// Refuses a runtime's `answer` at [`ROUTE`](Self::ROUTE), its image's
	/// `/etc/beet-build`, unless it names this build.
	fn check_runtime(&self, answer: &str) -> Result<()> {
		match answer
			.lines()
			.find_map(|line| line.strip_prefix("BEET_BUILD="))
		{
			Some(build) if build == self.0 => Ok(()),
			Some(build) => {
				bevybail!(
					"the board's runtime answers build {build}, not {self}"
				)
			}
			None => bevybail!("the board's runtime answers no build marker"),
		}
	}
}

/// What a board's report says of the boot it was asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
enum BootAnswer {
	/// It runs the build, started clean.
	Ready,
	/// It runs another, of the build named, and is rebooting.
	OtherBoot(SmolStr),
	/// It hung up before a marker, ie mid shutdown.
	None,
}

impl BootAnswer {
	/// Reads the marker line of `report`, refusing a failed boot, a question
	/// the board refused and a ready boot of any build but `build`.
	fn parse(report: &str, build: &BuildMarker) -> Result<Self> {
		let Some((verdict, rest)) = report
			.lines()
			.filter_map(|line| line.split_once(' '))
			.rfind(|(verdict, _)| {
				["BEET_READY", "BEET_FAILED", "BEET_STALE", "BEET_REFUSED"]
					.contains(verdict)
			})
		else {
			return Self::None.xok();
		};
		match verdict {
			"BEET_READY" if rest == build.0 => Self::Ready.xok(),
			"BEET_STALE" => Self::OtherBoot(rest.into()).xok(),
			"BEET_REFUSED" => {
				bevybail!("the board refused the question: {rest}")
			}
			"BEET_READY" => bevybail!(
				"the board answered ready as build {rest}, not {build}"
			),
			_ => bevybail!("the board's boot failed:\n{}", redact(report)),
		}
	}
}

/// `text` with every MAC address and board serial number redacted, wherever
/// they sit in a word, ie `smsc95xx.macaddr=B8:27:EB:00:00:00`.
pub(super) fn redact(text: &str) -> String {
	const MAC: usize = 17;
	let is_mac = |bytes: &[u8]| {
		bytes.iter().enumerate().all(|(i, byte)| match i % 3 {
			2 => *byte == b':',
			_ => byte.is_ascii_hexdigit(),
		})
	};
	let mut out = String::with_capacity(text.len());
	let mut rest = text;
	while let Some(ch) = rest.chars().next() {
		if rest.len() >= MAC && is_mac(&rest.as_bytes()[..MAC]) {
			out.push_str("<mac>");
			rest = &rest[MAC..];
		} else if let Some(value) = rest.strip_prefix("serial=") {
			out.push_str("serial=<serial>");
			rest = value.trim_start_matches(|ch: char| {
				ch.is_ascii_hexdigit() || ch == 'x'
			});
		} else {
			out.push(ch);
			rest = &rest[ch.len_utf8()..];
		}
	}
	out
}

#[cfg(test)]
mod test {
	use super::*;

	fn build() -> BuildMarker { BuildMarker::parse("0123456789ab\n").unwrap() }

	#[beet::test]
	fn addresses_the_board_with_no_gateway() {
		let link = NetbootLink::new(&NetbootHost {
			tftp_root: "/srv/tftp/rpi3".into(),
			address: "10.53.14.1".into(),
			board_address: "10.53.14.2".into(),
		})
		.unwrap();
		let board = Board {
			name: "rpi3".into(),
			platform: Platform::LinuxArm64,
			boot: BootMethod::RpiNetboot,
			ram_mib: 1024,
			console: "ttyS1".into(),
			data_source: None,
		};
		// one build with a shell and without are two boots
		link.difference("ba9876543210", &build())
			.xpect_contains("ba9876543210, not 0123456789ab");
		link.difference("0123456789ab", &build())
			.xpect_contains("with a recovery shell, and none is served");
		link.with_recovery(true)
			.difference("0123456789ab", &build())
			.xpect_contains("without the recovery shell served");
		let line = "console=ttyS1,115200 ip=10.53.14.2:10.53.14.1::255.255.255.0:beet:eth0:off net.ifnames=0 ipv6.disable=1 netconsole.netconsole=6665@10.53.14.2/eth0,6666@10.53.14.1/";
		link.command_line(&board).xpect_eq(format!("{line}\n"));
		link.question(&build()).xpect_eq("0123456789ab\n");
		// a shell only where asked for, on the board's own console
		let recovery = link.with_recovery(true);
		recovery
			.command_line(&board)
			.xpect_eq(format!("{line} systemd.debug_shell=ttyS1\n"));
		recovery
			.question(&build())
			.xpect_eq("0123456789ab recovery\n");
		link.runtime_url("/image/build")
			.xpect_eq("http://10.53.14.2:8337/image/build");
	}

	#[beet::test]
	fn proves_a_runtime_by_its_build() {
		let check = |answer: &str| build().check_runtime(answer);
		check("BEET_BOARD=rpi3\nBEET_BUILD=0123456789ab\n").unwrap();
		check("BEET_BOARD=rpi3\nBEET_BUILD=ba9876543210\n")
			.unwrap_err()
			.to_string()
			.xpect_contains("build ba9876543210, not 0123456789ab");
		check("<h1>Not Found</h1>")
			.unwrap_err()
			.to_string()
			.xpect_contains("no build marker");
	}

	#[beet::test]
	fn proves_a_run_by_its_build() {
		let parse = |report: &str| BootAnswer::parse(report, &build());
		parse("diag root ro\nBEET_READY 0123456789ab\n")
			.unwrap()
			.xpect_eq(BootAnswer::Ready);
		parse("BEET_STALE ba9876543210\n")
			.unwrap()
			.xpect_eq(BootAnswer::OtherBoot("ba9876543210".into()));
		parse("diag root ro\n").unwrap().xpect_eq(BootAnswer::None);
		// a question refused is no failed boot
		parse("BEET_REFUSED expected a build marker\n")
			.unwrap_err()
			.to_string()
			.xpect_contains("refused the question: expected a build marker");
		// another build never passes as ready
		parse("BEET_READY ba9876543210\n")
			.unwrap_err()
			.to_string()
			.xpect_contains("ba9876543210, not 0123456789ab");
		parse("BEET_FAILED 0123456789ab state=degraded units=a.service\n")
			.unwrap_err()
			.to_string()
			.xpect_contains("units=a.service");
	}

	#[beet::test]
	fn refuses_a_malformed_marker() {
		BuildMarker::parse("unbuilt")
			.unwrap_err()
			.to_string()
			.xpect_contains("not a build marker");
	}

	#[beet::test]
	fn redacts_what_names_the_board() {
		redact("eth0: smsc95xx, b8:27:eb:12:34:56, at 1:2 é")
			.xpect_eq("eth0: smsc95xx, <mac>, at 1:2 é");
		redact(
			"smsc95xx.macaddr=B8:27:EB:12:34:56 bcm2709.serial=0x1a2b3c4d a",
		)
		.xpect_eq("smsc95xx.macaddr=<mac> bcm2709.serial=<serial> a");
	}
}
