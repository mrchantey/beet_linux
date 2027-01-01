use crate::prelude::*;
use beet::exports::futures_lite::AsyncBufReadExt;
use beet::exports::futures_lite::future;
use beet::exports::futures_lite::io::BufReader;
use beet::prelude::*;

/// Fills the board's TFTP root with its last build and follows the boot
/// until the board answers with that build, printing each lease, each file
/// its firmware asks for and its kernel's log: the boot's progress with no
/// serial console. A board already running another build is rebooted into
/// this one, and a timeout with no answer is refused. An image with a package
/// passes only once its runtime answers this machine with the build too. Refused
/// while the server forwards what arrives on the board's adapter.
///
/// The TFTP root takes exactly the [`NetbootSet`]: every other file is
/// removed, and a folder is refused rather than removed. The board's serial,
/// the folder its firmware asks for first, and MAC addresses are redacted.
#[action(exchange)]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
pub async fn NetbootServe(
	/// Seconds to wait for the build's answer, defaults to waiting until
	/// interrupted.
	#[param]
	timeout: Option<u64>,
	/// The image served, defaults to `base`.
	#[param]
	image: Option<SmolStr>,
	/// Open a root shell on the board's serial console, for a boot that
	/// cannot be read otherwise. The next serve without it closes it.
	#[param]
	recovery: bool,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let manifest = BoardManifest::of(&cx.caller, image.as_deref()).await?;
	let server = NetbootServer::of(&cx.caller).await?;
	let board = manifest.board();
	let build = BuildMarker::of(&manifest)?;
	let link = NetbootLink::new(&server)?.with_recovery(recovery);
	server.refuse_forwarding().await?;
	let staged = NetbootSet::plan(&manifest, &link)?
		.stage(
			std::path::Path::new(server.tftp_root.as_str()),
			server.largest_file,
		)
		.await?;
	cross_log!("{staged}");
	let unit = NetbootServer::unit(board);
	let state = NetbootServer::unit_state(board).await?;
	if state != "active" {
		bevybail!(
			"{unit} is {state}: plug in the adapter, and run the command `{}/setup` prints if it is not installed",
			board.name
		);
	}
	info!("waiting for build {build}, power the board on if it is off");
	let trace = NetbootTrace::new(server.tftp_root.clone());
	let proof = async {
		let mut report = link.prove(&build).await?;
		if manifest.image().package.is_some() {
			report.push_str(&link.prove_runtime(&build).await?);
		}
		report.xok()
	};
	// neither log ends by itself but by failing, so the proof ends the boot
	let boot = future::or(proof, async {
		future::or(trace.follow(&unit), link.follow_log())
			.await
			.and_then(|_| {
				bevybail!("the boot's log ended before its build answered")
			})
	});
	match timeout {
		Some(secs) => async_ext::timeout(Duration::from_secs(secs), boot)
			.await
			.map_err(|_| {
				bevyhow!("no board answered with build {build} within {secs}s")
			})?,
		None => boot.await,
	}
}

/// The files a netboot board's TFTP root holds: its pinned firmware, its
/// kernel command line and the last build's outputs.
#[derive(Debug, Clone, PartialEq)]
pub struct NetbootSet {
	files: Vec<NetbootFile>,
}

/// One file of a [`NetbootSet`], by the name the board asks for.
#[derive(Debug, Clone, PartialEq)]
pub struct NetbootFile {
	/// The name the board requests, ie `start.elf`.
	pub name: SmolStr,
	/// Where its bytes come from.
	pub origin: NetbootOrigin,
}

/// Where a [`NetbootFile`]'s bytes come from.
#[derive(Debug, Clone, PartialEq)]
pub enum NetbootOrigin {
	/// A pinned input, fetched and verified.
	Source(ImageSource),
	/// An output of the last build, ie `out/buildroot/rpi3/base/images/Image`.
	Build(WsPath),
	/// Text composed from the board's declaration, ie its command line.
	Text(String),
}

impl NetbootSet {
	/// The firmware roles served, in the order the board asks for them.
	const FIRMWARE: [SourceRole; 3] = [
		SourceRole::Bootcode,
		SourceRole::GpuFirmware,
		SourceRole::GpuFixup,
	];

	/// The set `manifest`'s board serves over `link`, refusing a board that
	/// pins none of its firmware.
	pub fn plan(manifest: &BoardManifest, link: &NetbootLink) -> Result<Self> {
		let board = manifest.board();
		let mut files = Vec::new();
		for role in Self::FIRMWARE {
			let Some(source) = manifest.source(role) else {
				bevybail!("board `{}` pins no {role:?} source", board.name);
			};
			files.push(NetbootFile {
				name: source.file_name()?.into(),
				origin: NetbootOrigin::Source(source.clone()),
			});
		}
		files.push(NetbootFile {
			name: "cmdline.txt".into(),
			origin: NetbootOrigin::Text(link.command_line(board)),
		});
		let images = manifest.images_dir()?;
		for (name, _) in board.outputs() {
			files.push(NetbootFile {
				origin: NetbootOrigin::Build(images.try_join(&name)?),
				name,
			});
		}
		Self { files }.xok()
	}

	/// Every name the set serves.
	pub fn names(&self) -> Vec<&str> {
		self.files.iter().map(|file| file.name.as_str()).collect()
	}

	/// Copies the set into `root`, removing every other file and refusing a
	/// folder, then lists what it holds with each sha256. A file over
	/// `largest_file` bytes is refused with `root` as it was, see
	/// [`NetbootServer::largest_file`].
	pub async fn stage(
		&self,
		root: &std::path::Path,
		largest_file: Option<u64>,
	) -> Result<String> {
		// 1. resolve every file before touching the root
		let mut resolved = Vec::new();
		for file in &self.files {
			let bytes = match &file.origin {
				NetbootOrigin::Source(source) => {
					fs_ext::read(source.fetch().await?)?
				}
				NetbootOrigin::Build(path) => {
					let path = path.into_abs();
					if !fs_ext::exists(&path)? {
						bevybail!(
							"{} serves {path}, which does not exist",
							file.name
						);
					}
					fs_ext::read(&path)?
				}
				NetbootOrigin::Text(text) => text.clone().into_bytes(),
			};
			if let Some(largest) = largest_file
				&& bytes.len() as u64 > largest
			{
				bevybail!(
					"refused: {} is {} bytes, over the {largest} the board's firmware is known to load",
					file.name,
					bytes.len()
				);
			}
			resolved.push((file.name.clone(), bytes));
		}
		if !fs_ext::is_dir(root) {
			bevybail!(
				"the TFTP root {} does not exist: run the command `setup` prints",
				root.display()
			);
		}
		// 2. prune what the set does not hold
		for entry in ReadDir::all(root)? {
			let name = entry.file_name().unwrap_or_default().to_string_lossy();
			if fs_ext::is_dir(&entry) {
				bevybail!(
					"refused: the TFTP root holds the folder {name}, remove it by hand"
				);
			}
			if !self.names().contains(&name.as_ref()) {
				fs_ext::remove(&entry)?;
			}
		}
		// 3. write each file, listing it
		let mut listing = format!("serving {}\n", root.display());
		for (name, bytes) in resolved {
			let target = root.join(name.as_str());
			fs_ext::write(&target, &bytes)?;
			listing.push_str(&format!(
				"  {name:<20} sha256 {}\n",
				digest_ext::hex_file::<sha2::Sha256>(&target)?
			));
		}
		listing.xok()
	}
}

/// dnsmasq's log read as a board's boot: each lease and each file asked
/// for, redacting the board's serial and every MAC address.
#[derive(Debug, Clone, PartialEq)]
pub struct NetbootTrace {
	root: SmolStr,
}

impl NetbootTrace {
	/// A trace of the TFTP root `root`.
	pub fn new(root: impl Into<SmolStr>) -> Self { Self { root: root.into() } }

	/// Follows `unit`'s journal from now, printing each trace line as it
	/// comes, until dropped or the journal ends.
	pub async fn follow(&self, unit: &str) -> Result<()> {
		let mut child = Self::journal(unit).spawn_piped()?;
		let stdout = child
			.take_stdout()
			.ok_or_else(|| bevyhow!("journalctl has no stdout"))?;
		let mut lines = BufReader::new(stdout).lines();
		while let Some(line) = lines.next().await {
			if let Some(trace) = self.line(&line?) {
				cross_log!("{trace}");
			}
		}
		Ok(())
	}

	/// `unit`'s journal from now on, each entry its message alone.
	fn journal(unit: &str) -> ChildProcess {
		ChildProcess::new("journalctl").with_args([
			"--unit", unit, "--follow", "--lines", "0", "--output", "cat",
		])
	}

	/// One dnsmasq log line as a boot event, or `None` for a line that is
	/// not one.
	pub fn line(&self, line: &str) -> Option<String> {
		let line = line.trim();
		let root = format!("{}/", self.root.trim_end_matches('/'));
		if let Some(rest) = line.strip_prefix("sent ") {
			let path = rest.split(" to ").next()?.strip_prefix(&root)?;
			return format!("sent     {}", redact_serial(path)).into();
		}
		// `file <path> not found`, newer releases adding ` for <address>`
		if let Some((rest, _)) = line
			.strip_prefix("file ")
			.and_then(|rest| rest.split_once(" not found"))
		{
			let path = rest.strip_prefix(&root)?;
			return format!("missing  {}", redact_serial(path)).into();
		}
		// `DHCPACK(enp0s20f0u1u2) 10.53.14.100 <mac> <hostname>`, never the
		// startup's `DHCP, IP range ..`
		if let Some((verb, _)) = line
			.split_whitespace()
			.next()
			.filter(|word| word.starts_with("DHCP"))
			.and_then(|word| word.split_once('('))
		{
			let mut words = line.split_whitespace().skip(1);
			let address = words.next().filter(|word| !mac_ext::is_mac(word));
			return [Some(verb.to_lowercase().as_str()), address]
				.into_iter()
				.flatten()
				.collect::<Vec<_>>()
				.join(" ")
				.into();
		}
		if line.contains("error") || line.contains("failed") {
			return super::netboot_link::redact(line).into();
		}
		None
	}
}

/// `path` with a leading serial number folder, eight hex digits, redacted.
fn redact_serial(path: &str) -> String {
	match path.split_once('/') {
		Some((folder, rest))
			if folder.len() == 8
				&& folder.chars().all(|ch| ch.is_ascii_hexdigit()) =>
		{
			format!("<serial>/{rest}")
		}
		_ => path.to_string(),
	}
}

#[cfg(test)]
mod test {
	use super::super::test_fixture;
	use crate::prelude::*;
	use beet::prelude::*;

	/// What `config.txt` tells the firmware to load by name.
	fn configured(config: &str) -> Vec<&str> {
		config
			.lines()
			.filter_map(|line| {
				line.strip_prefix("kernel=")
					.or_else(|| line.strip_prefix("device_tree="))
					.or_else(|| {
						line.strip_prefix("initramfs ")?.split(' ').next()
					})
			})
			.collect()
	}

	#[beet::test]
	fn serves_what_the_firmware_asks_for() {
		let link = NetbootLink::new(&test_fixture::server()).unwrap();
		let set = NetbootSet::plan(&test_fixture::manifest(), &link).unwrap();
		let config = test_fixture::read("boards/rpi3/config.txt");
		let configured = configured(&config);
		configured.len().xpect_eq(3);
		// what the firmware asks for by its own names, then by its config's
		let mut asked = [
			"bootcode.bin",
			"start.elf",
			"fixup.dat",
			"config.txt",
			"cmdline.txt",
		]
		.into_iter()
		.chain(configured)
		.collect::<Vec<_>>();
		asked.sort();
		let mut served = set.names();
		served.sort();
		served.xpect_eq(asked);
	}

	#[beet::test]
	async fn refuses_a_file_over_the_firmwares_largest() {
		let root = TempDir::new().unwrap();
		let served = root.path().join("served");
		fs_ext::write(&served, "the last build").unwrap();
		let set = NetbootSet {
			files: vec![NetbootFile {
				name: "cmdline.txt".into(),
				origin: NetbootOrigin::Text("quiet".into()),
			}],
		};
		set.stage(root.as_ref(), Some(4))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("cmdline.txt is 5 bytes");
		fs_ext::read_to_string(&served)
			.unwrap()
			.xpect_eq("the last build");
		set.stage(root.as_ref(), Some(5)).await.unwrap();
		fs_ext::read_to_string(root.path().join("cmdline.txt"))
			.unwrap()
			.xpect_eq("quiet");
	}

	#[beet::test]
	fn builds_and_serves_one_device_tree() {
		let device_tree = test_fixture::board().device_tree.unwrap();
		test_fixture::read("boards/rpi3/board.bsx")
			.xpect_contains(&format!("device_tree=\"{device_tree}\""));
		test_fixture::read("boards/rpi3/config.txt")
			.xpect_contains(&format!("\ndevice_tree={device_tree}\n"));
		let stem = device_tree.trim_end_matches(".dtb");
		test_fixture::read("boards/rpi3/buildroot.config")
			.xpect_contains(&format!("INTREE_DTS_NAME=\"broadcom/{stem}\"\n"));
	}

	#[beet::test]
	fn traces_a_boot_redacted() {
		let trace = NetbootTrace::new("/srv/tftp/rpi3/");
		let log = "\
DHCPDISCOVER(enp0s20f0u1u2) b8:27:eb:12:34:56
DHCPOFFER(enp0s20f0u1u2) 10.53.14.150 b8:27:eb:12:34:56
DHCPACK(enp0s20f0u1u2) 10.53.14.150 b8:27:eb:12:34:56
file /srv/tftp/rpi3/bootsig.bin not found
file /srv/tftp/rpi3/1a2b3c4d/start.elf not found for 10.53.14.150
DHCP, IP range 10.53.14.100 -- 10.53.14.199, lease time 1h
sent /srv/tftp/rpi3/start.elf to 10.53.14.150
sent /srv/tftp/rpi3/config.txt to 10.53.14.150
error 0 Early terminate received from 10.53.14.150 b8:27:eb:12:34:56
started, version 2.93 DNS disabled
";
		log.lines()
			.filter_map(|line| trace.line(line))
			.collect::<Vec<_>>()
			.join("\n")
			.xpect_eq(
				"\
dhcpdiscover
dhcpoffer 10.53.14.150
dhcpack 10.53.14.150
missing  bootsig.bin
missing  <serial>/start.elf
sent     start.elf
sent     config.txt
error 0 Early terminate received from 10.53.14.150 <mac>",
			);
	}

	#[beet::test]
	fn follows_the_units_journal_from_now() {
		NetbootTrace::journal("beet-rpi3-netboot.service")
			.to_string()
			.xpect_eq(
				"journalctl --unit beet-rpi3-netboot.service --follow --lines 0 --output cat",
			);
	}
}
