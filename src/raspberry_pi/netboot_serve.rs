use crate::prelude::*;
use beet::exports::futures_lite::AsyncBufReadExt;
use beet::exports::futures_lite::io::BufReader;
use beet::prelude::*;

/// Fills the board's TFTP root with what its netboot serves, then follows
/// dnsmasq's log, printing each lease and each file the board asks for:
/// the boot's progress with no serial console.
///
/// The TFTP root takes exactly the [`NetbootSet`]: every other file is
/// removed, and a folder is refused rather than removed. The board's serial,
/// the folder its firmware asks for first, and MAC addresses are redacted.
#[action(route = "serve")]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
pub async fn NetbootServe(
	/// Seconds to follow the boot, defaults to following until interrupted.
	#[param]
	timeout: Option<u64>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let manifest = BoardManifest::of(&cx.caller).await?;
	let host = NetbootHost::of(&cx.caller).await?;
	let board = manifest.board();
	let staged = NetbootSet::plan(&manifest)?
		.stage(std::path::Path::new(host.tftp_root.as_str()))
		.await?;
	cross_log!("{staged}");
	let unit = NetbootHost::unit(board);
	let state = NetbootHost::unit_state(board).await?;
	if state != "active" {
		bevybail!(
			"{unit} is {state}: plug in the adapter, and run the command `{}/setup` prints if it is not installed",
			board.name
		);
	}
	NetbootTrace::new(host.tftp_root.clone())
		.follow(&unit, timeout.map(Duration::from_secs))
		.await
}

/// The files a netboot board's TFTP root holds: its pinned firmware, its
/// `config.txt` and the last build's outputs.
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
	/// A file in the repository, ie `boards/rpi3/config.txt`.
	Repo(WsPath),
}

impl NetbootSet {
	/// The firmware roles served, in the order the board asks for them.
	const FIRMWARE: [SourceRole; 3] = [
		SourceRole::BootCode,
		SourceRole::GpuFirmware,
		SourceRole::GpuFixup,
	];

	/// The set `manifest`'s board serves, refusing a board that pins none
	/// of its firmware.
	pub fn plan(manifest: &BoardManifest) -> Result<Self> {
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
		let board_dir = WsPath::new("boards")?.try_join(&board.name)?;
		files.push(NetbootFile {
			name: "config.txt".into(),
			origin: NetbootOrigin::Repo(board_dir.try_join("config.txt")?),
		});
		let images = board.images_dir()?;
		for (name, _) in board.boot.outputs() {
			files.push(NetbootFile {
				name: (*name).into(),
				origin: NetbootOrigin::Repo(images.try_join(name)?),
			});
		}
		Self { files }.xok()
	}

	/// Every name the set serves.
	pub fn names(&self) -> Vec<&str> {
		self.files.iter().map(|file| file.name.as_str()).collect()
	}

	/// Copies the set into `root`, removing every other file and refusing a
	/// folder, then lists what it holds with each sha256.
	pub async fn stage(&self, root: &std::path::Path) -> Result<String> {
		// 1. resolve every file before touching the root
		let mut resolved = Vec::new();
		for file in &self.files {
			let path = match &file.origin {
				NetbootOrigin::Source(source) => source.fetch().await?,
				NetbootOrigin::Repo(path) => path.into_abs(),
			};
			if !fs_ext::exists(&path)? {
				bevybail!("{} serves {path}, which does not exist", file.name);
			}
			resolved.push((file.name.clone(), path));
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
		// 3. copy each file, listing it
		let mut listing = format!("serving {}\n", root.display());
		for (name, path) in resolved {
			let target = root.join(name.as_str());
			fs_ext::copy(&path, &target)?;
			listing.push_str(&format!(
				"  {name:<14} sha256 {}\n",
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
	/// comes, until `timeout` or the journal ends.
	pub async fn follow(
		&self,
		unit: &str,
		timeout: Option<Duration>,
	) -> Result<String> {
		let mut child = Self::journal(unit).spawn_piped()?;
		let stdout = child
			.take_stdout()
			.ok_or_else(|| bevyhow!("journalctl has no stdout"))?;
		info!("following {unit}, power the board on");
		let mut count = 0;
		let read = async {
			let mut lines = BufReader::new(stdout).lines();
			while let Some(line) = lines.next().await {
				if let Some(trace) = self.line(&line?) {
					cross_log!("{trace}");
					count += 1;
				}
			}
			Ok::<_, BevyError>(())
		};
		match timeout {
			Some(limit) => {
				// the limit ending the trace is its normal end
				async_ext::timeout(limit, read).await.ok().transpose()?;
			}
			None => read.await?,
		}
		child.kill()?;
		format!("{count} boot events\n").xok()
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
			let address = words.next().filter(|word| !is_mac(word));
			return [Some(verb.to_lowercase().as_str()), address]
				.into_iter()
				.flatten()
				.collect::<Vec<_>>()
				.join(" ")
				.into();
		}
		if line.contains("error") || line.contains("failed") {
			return line
				.split_whitespace()
				.map(|word| if is_mac(word) { "<mac>" } else { word })
				.collect::<Vec<_>>()
				.join(" ")
				.into();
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

/// Whether `word` is a MAC address, ie `b8:27:eb:00:00:00`.
fn is_mac(word: &str) -> bool {
	let parts = word.split(':').collect::<Vec<_>>();
	parts.len() == 6
		&& parts.iter().all(|part| {
			part.len() == 2 && part.chars().all(|ch| ch.is_ascii_hexdigit())
		})
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet::prelude::*;

	const SHA: &str =
		"e8b59fe10a4daa3cd2b127479f40b9856cfe3677154e8f24ae2aa70e3bb7c8eb";

	fn firmware(role: SourceRole, name: &str) -> ImageSource {
		ImageSource {
			role,
			url: format!("https://example.org/firmware/12eeaa1/boot/{name}")
				.into(),
			rev: "12eeaa1".into(),
			sha256: Some(SHA.into()),
			license: "LicenseRef-test".into(),
		}
	}

	fn manifest() -> BoardManifest {
		BoardManifest::new(
			Board {
				name: "rpi3".into(),
				platform: Platform::LinuxArm64,
				boot: BootMethod::RpiNetboot,
				ram_mib: 1024,
				console: "ttyS1".into(),
				data_device: None,
				soc: Some("bcm2837".into()),
			},
			Userspace {
				libc: "glibc".into(),
				init: "systemd".into(),
			},
			vec![],
			vec![
				ImageSource {
					url: "https://example.org/buildroot-2025.02.20.tar.xz"
						.into(),
					rev: "2025.02.20".into(),
					..firmware(SourceRole::Userspace, "")
				},
				firmware(SourceRole::BootCode, "bootcode.bin"),
				firmware(SourceRole::GpuFirmware, "start.elf"),
				firmware(SourceRole::GpuFixup, "fixup.dat"),
			],
		)
		.unwrap()
	}

	#[beet::test]
	fn serves_the_builds_file_list() {
		let manifest = manifest();
		NetbootSet::plan(&manifest).unwrap().names().xpect_eq(
			["bootcode.bin", "start.elf", "fixup.dat", "config.txt"]
				.into_iter()
				.chain(
					manifest
						.board()
						.boot
						.outputs()
						.iter()
						.map(|(name, _)| *name),
				)
				.collect::<Vec<_>>(),
		);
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
