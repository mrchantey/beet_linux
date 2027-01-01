use beet::prelude::*;

/// A machine an image targets, physical or virtual. A board selects an
/// existing Beet runtime [`Platform`], never a platform of its own, and
/// varies from other boards only in how it boots and what it boots.
///
/// Its [`ImageSource`] children are its board inputs, joined by those of
/// the [`Userspace`] above it. Each board is authored once, in
/// `boards/<name>/board.bsx`, its verbs slotted in by the entry:
///
/// ```bsx
/// <Board name="virt" platform="linux-arm64" boot="QemuDirect" ram_mib=1024 console="ttyAMA0" data_source="/dev/vdb">
/// 	<ImageSource role="Kernel" url="https://cdn.kernel.org/pub/linux/kernel/v6.x/linux-6.12.117.tar.xz" rev="6.12.117" sha256="74e99aa5e60e242e0a165fed8cb2ea0d054bf7a401f01861d403d75733456613" license="GPL-2.0-only"/>
/// 	<slot/>
/// </Board>
/// ```
#[derive(Debug, Clone, PartialEq, Component, Reflect)]
#[reflect(Component)]
pub struct Board {
	/// The board's name, its folder under `boards/` and `out/`.
	pub name: SmolStr,
	/// The Beet runtime platform the board runs.
	pub platform: Platform,
	/// How the board loads an image.
	pub boot: BootMethod,
	/// The RAM the board carries, or a VM is given, in MiB.
	pub ram_mib: u32,
	/// The kernel console, ie `ttyAMA0`.
	pub console: SmolStr,
	/// What the writable `/data` is mounted from: a block device, ie
	/// `/dev/vdb`, or `tmpfs` to hold it in RAM, gone with each boot. A board
	/// without one cannot be built.
	#[reflect(default)]
	pub data_source: Option<SmolStr>,
	/// The kernel's device tree, a file its build produces, ie
	/// `bcm2837-rpi-3-b.dtb`. A netboot board names one, a guest's is QEMU's.
	#[reflect(default)]
	pub device_tree: Option<SmolStr>,
}

impl Board {
	/// The kernel command line wherever the image boots, on the board or in
	/// QEMU: its console, its root and what it turns off.
	pub fn command_line(&self) -> String {
		let console = &self.console;
		match self.boot {
			BootMethod::QemuDirect => {
				format!("root=/dev/vda ro console={console}")
			}
			BootMethod::RpiNetboot => {
				format!("console={console},115200 net.ifnames=0 ipv6.disable=1")
			}
		}
	}

	/// The files a build produces under `out/buildroot/<board>/<image>/images`,
	/// each with what it is.
	pub fn outputs(&self) -> Vec<(SmolStr, &'static str)> {
		let mut outputs = self
			.boot
			.outputs()
			.iter()
			.map(|(name, about)| (SmolStr::from(*name), *about))
			.collect::<Vec<_>>();
		if let Some(device_tree) = &self.device_tree {
			outputs.push((device_tree.clone(), "the kernel's device tree"));
		}
		outputs
	}

	/// Refuses a netboot board with no device tree, or one that is no file's
	/// name.
	pub fn validate(&self) -> Result<()> {
		match (&self.device_tree, self.boot) {
			(None, BootMethod::RpiNetboot) => bevybail!(
				"board `{}` boots by {:?} and names no device tree",
				self.name,
				self.boot
			),
			(Some(name), _)
				if !name.ends_with(".dtb") || name.contains('/') =>
			{
				bevybail!(
					"board `{}` names the device tree `{name}`, expected a `.dtb` file",
					self.name
				)
			}
			_ => Ok(()),
		}
	}
}

/// The userspace every board beneath shares, its [`ImageSource`] children
/// the build system's inputs and its [`ImageFragment`] children what an image may
/// add.
#[derive(Debug, Clone, PartialEq, Component, Reflect)]
#[reflect(Component)]
pub struct Userspace {
	/// The C library, ie `glibc`, matching the runtime's target triple.
	pub libc: SmolStr,
	/// The init system, ie `systemd`.
	pub init: SmolStr,
}

/// The container every image builds and boots in, pinned so a later build
/// resolves the same tools: its base image by digest, its packages by the
/// moment of its distribution's archive they come from.
///
/// ```bsx
/// <BuildContainer image="docker.io/library/debian" digest="sha256:ab3b3c8c5159eebfca4376430132d53c4d425f869c765ecbe47177a030da575d" snapshot="20261215T000000Z"/>
/// ```
#[derive(Debug, Clone, PartialEq, Component, Reflect)]
#[reflect(Component)]
pub struct BuildContainer {
	/// The base image's repository, ie `docker.io/library/debian`.
	pub image: SmolStr,
	/// The base image's `sha256:` digest.
	pub digest: SmolStr,
	/// The moment its packages resolve against, ie `20261215T000000Z`: a
	/// snapshot.debian.org timestamp, or a day of archive.archlinux.org.
	pub snapshot: SmolStr,
}

impl BuildContainer {
	/// The base image pinned by digest, ie `docker.io/library/debian@sha256:..`.
	pub fn base(&self) -> String { format!("{}@{}", self.image, self.digest) }

	/// The container `holder` declares by its one child of `containers`, `None`
	/// where it has none, refusing several and one not pinned.
	pub fn declared(
		holder: &str,
		mut containers: Vec<Self>,
	) -> Result<Option<Self>> {
		if containers.len() > 1 {
			bevybail!(
				"{holder} declares {} build containers, expected one",
				containers.len()
			);
		}
		let container = containers.pop();
		if let Some(container) = &container {
			container.validate()?;
		}
		container.xok()
	}

	/// The container `holder` [declares](Self::declared), refusing none too.
	pub fn required(holder: &str, containers: Vec<Self>) -> Result<Self> {
		Self::declared(holder, containers)?.ok_or_else(|| {
			bevyhow!("{holder} declares 0 build containers, expected one")
		})
	}

	/// Refuses a base not pinned by a sha256 digest or a malformed snapshot.
	pub fn validate(&self) -> Result<()> {
		let digest = self.digest.strip_prefix("sha256:").unwrap_or_default();
		if !is_hex(digest, 64) {
			bevybail!(
				"build container `{}` is not pinned by a sha256 digest",
				self.image
			);
		}
		let snapshot = self.snapshot.as_bytes();
		let well_formed = snapshot.len() == 16
			&& snapshot[8] == b'T'
			&& snapshot[15] == b'Z'
			&& snapshot[..8]
				.iter()
				.chain(&snapshot[9..15])
				.all(u8::is_ascii_digit);
		if !well_formed {
			bevybail!(
				"build container snapshot `{}` is not a timestamp like `20261215T000000Z`",
				self.snapshot
			);
		}
		Ok(())
	}
}

/// How a board loads an image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Reflect)]
pub enum BootMethod {
	/// QEMU `virt`'s direct kernel boot over a disposable overlay.
	QemuDirect,
	/// The Raspberry Pi BootROM's SD boot of `bootcode.bin` alone, which
	/// loads the VideoCore firmware and everything after it from the server
	/// over DHCP and TFTP, every stage into RAM, so the card is written once.
	RpiNetboot,
}

/// What an [`ImageSource`] provides to a build.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Reflect)]
pub enum SourceRole {
	/// The build system and the shared userspace it assembles.
	Userspace,
	/// The Linux kernel.
	Kernel,
	/// The Raspberry Pi's second stage, `bootcode.bin`, which the BootROM
	/// loads from the card.
	Bootcode,
	/// The VideoCore firmware, ie `start.elf`, which reads `config.txt` and
	/// loads the kernel.
	GpuFirmware,
	/// The linker fixup matching [`SourceRole::GpuFirmware`], ie
	/// `fixup.dat`.
	GpuFixup,
	/// The Gradle distribution an Android build runs.
	Gradle,
	/// The Android SDK platform an APK compiles against.
	AndroidPlatform,
	/// The Android SDK build tools, ie `aapt2`, `d8` and `apksigner`.
	AndroidBuildTools,
}

impl SourceRole {
	/// The prefix of the variables passing this input to a build script,
	/// each followed by `_URL`, `_VERSION`, `_SHA256` and `_LICENSE`.
	pub fn env_prefix(&self) -> &'static str {
		match self {
			Self::Userspace => "BUILDROOT",
			Self::Kernel => "BEET_KERNEL",
			Self::Bootcode => "BEET_BOOTCODE",
			Self::GpuFirmware => "BEET_GPU_FIRMWARE",
			Self::GpuFixup => "BEET_GPU_FIXUP",
			Self::Gradle => "GRADLE",
			Self::AndroidPlatform => "ANDROID_PLATFORM",
			Self::AndroidBuildTools => "ANDROID_BUILD_TOOLS",
		}
	}
}

/// An input a build fetches: a file pinned by its sha256, whose url names its
/// `rev` (a release tarball, a commit's archive, a blob at a commit), or a
/// repository at a revision, pinned only by a full commit. The image scripts
/// take only pinned files.
///
/// ```bsx
/// <ImageSource role="Bootcode"
/// 	url="https://raw.githubusercontent.com/raspberrypi/firmware/12eeaa12865869b07db760f4bbb7507ec6f1976c/boot/bootcode.bin"
/// 	rev="12eeaa12865869b07db760f4bbb7507ec6f1976c"
/// 	sha256="e8b59fe10a4daa3cd2b127479f40b9856cfe3677154e8f24ae2aa70e3bb7c8eb"
/// 	license="LicenseRef-raspberrypi-firmware: Broadcom's redistributable binary, for Raspberry Pi devices only"/>
/// ```
#[derive(Debug, Clone, PartialEq, Component, Reflect)]
#[reflect(Component)]
pub struct ImageSource {
	/// What it provides.
	pub role: SourceRole,
	/// The https url it is fetched from.
	pub url: SmolStr,
	/// The version, tag or commit a file's url names, or a repository's
	/// branch, tag or commit.
	pub rev: SmolStr,
	/// The file's sha256, pinning it whatever the revision.
	#[reflect(default)]
	pub sha256: Option<SmolStr>,
	/// Its license, an SPDX expression or a short note for a blob.
	pub license: SmolStr,
}

impl BootMethod {
	/// The platforms this boot method supports.
	pub fn platforms(&self) -> &'static [Platform] {
		match self {
			Self::QemuDirect | Self::RpiNetboot => &[Platform::LinuxArm64],
		}
	}

	/// The inputs a build for this boot method needs, each exactly once.
	pub fn roles(&self) -> &'static [SourceRole] {
		match self {
			Self::QemuDirect => &[SourceRole::Userspace, SourceRole::Kernel],
			Self::RpiNetboot => &[
				SourceRole::Userspace,
				SourceRole::Kernel,
				SourceRole::Bootcode,
				SourceRole::GpuFirmware,
				SourceRole::GpuFixup,
			],
		}
	}

	/// The files every board of this boot method builds, each with what it is.
	fn outputs(&self) -> &'static [(&'static str, &'static str)] {
		match self {
			Self::QemuDirect => &[
				("Image", "the kernel QEMU loads directly"),
				("rootfs.ext4", "the root filesystem, mounted read only"),
			],
			// served beside the pinned firmware and the board's command line
			Self::RpiNetboot => &[
				(
					"config.txt",
					"the firmware's configuration, naming the rest",
				),
				("Image", "the kernel"),
				("rootfs.cpio.zst", "the root filesystem, unpacked into RAM"),
			],
		}
	}

	/// What a build passes before anything of it boots.
	pub fn build_checks(&self) -> &'static [&'static str] {
		match self {
			Self::QemuDirect => &[
				"every input hash verified before the build",
				"the image offers no login and adds no package, driver, unit, account, setuid file or library its layers do not declare",
			],
			Self::RpiNetboot => &[
				"every input hash verified before the build",
				"the image offers no login and adds no package, driver, unit, account, setuid file or library its layers do not declare",
				"the kernel holds no storage, radio, bridge or NAT driver, and nothing turns forwarding on",
			],
		}
	}

	/// What holds at each boot, which no build can show.
	pub fn boot_checks(&self) -> &'static [&'static str] {
		match self {
			Self::QemuDirect => &["the guest has no network device"],
			Self::RpiNetboot => &[
				"the card takes bootcode.bin alone, refused on a fixed disk, several partitions or any other file",
				"the firmware's hashes verified before it is written or served",
				"DHCP and TFTP on the adapter alone, with no router, DNS or forwarding",
				"the boot is proven by the build marker it answers the server with",
			],
		}
	}

	/// What booting writes, the boot's risk to the board.
	pub fn writes(&self) -> &'static str {
		match self {
			Self::QemuDirect => {
				"nothing: the guest runs over a disposable overlay"
			}
			Self::RpiNetboot => {
				"bootcode.bin once to the card's FAT partition, by `netboot-card --execute`; every boot after runs from RAM"
			}
		}
	}
}

impl ImageSource {
	/// Whether a build fetches exactly this input every time: a file pinned
	/// by its digest, or a repository at a full commit.
	pub fn is_pinned(&self) -> bool {
		self.sha256.is_some() || is_hex(&self.rev, 40)
	}

	/// Refuses a malformed source: an insecure url, an empty revision, a
	/// digest that is not sha256, or a pinned file whose url does not name
	/// its revision.
	pub fn validate(&self) -> Result<()> {
		if !self.url.starts_with("https://") {
			bevybail!(
				"{:?} source `{}` is not fetched over https",
				self.role,
				self.url
			);
		}
		if self.rev.is_empty() {
			bevybail!(
				"{:?} source `{}` names no revision",
				self.role,
				self.url
			);
		}
		if let Some(sha256) = &self.sha256
			&& !is_hex(sha256, 64)
		{
			bevybail!(
				"{:?} source `{}` has a malformed sha256",
				self.role,
				self.url
			);
		}
		if self.sha256.is_some() && !self.url.contains(self.rev.as_str()) {
			bevybail!(
				"{:?} file `{}` does not name its revision `{}`",
				self.role,
				self.url,
				self.rev
			);
		}
		Ok(())
	}

	/// The file's name, the last segment of its url, ie `bootcode.bin`.
	pub fn file_name(&self) -> Result<&str> {
		self.url
			.rsplit('/')
			.next()
			.filter(|name| {
				!name.is_empty() && !name.contains(['?', '#']) && *name != ".."
			})
			.ok_or_else(|| {
				bevyhow!("{:?} source `{}` names no file", self.role, self.url)
			})
	}

	/// Refuses `bytes` unless they hash to the pinned sha256.
	pub fn verify(&self, bytes: &[u8]) -> Result<()> {
		let Some(pinned) = &self.sha256 else {
			bevybail!(
				"{:?} source `{}` is not pinned by sha256",
				self.role,
				self.url
			);
		};
		let actual = digest_ext::hex::<sha2::Sha256>(bytes);
		if actual != pinned.as_str() {
			bevybail!(
				"{:?} source `{}` hashes to {actual}, pinned {pinned}",
				self.role,
				self.url
			);
		}
		Ok(())
	}

	/// The file on this machine, fetched once into `out/sources/<sha256>/` and
	/// verified against its pin on every call, refusing an unpinned source.
	pub async fn fetch(&self) -> Result<AbsPath> {
		self.validate()?;
		let Some(sha256) = &self.sha256 else {
			bevybail!(
				"{:?} source `{}` is not pinned by sha256, the only form fetched",
				self.role,
				self.url
			);
		};
		let path = WsPath::new("out/sources")?
			.try_join(sha256)?
			.try_join(self.file_name()?)?
			.into_abs();
		if fs_ext::exists(&path)? {
			self.verify(&fs_ext::read(&path)?)?;
			return path.xok();
		}
		let bytes = Request::get(self.url.as_str())
			.send()
			.await?
			.into_result()
			.await?
			.bytes()
			.await?;
		self.verify(&bytes)?;
		fs_ext::write(&path, &bytes)?;
		path.xok()
	}
}

/// Whether `text` is `len` lowercase hex digits.
pub(crate) fn is_hex(text: &str, len: usize) -> bool {
	text.len() == len
		&& text.chars().all(|ch| matches!(ch, '0'..='9' | 'a'..='f'))
}
