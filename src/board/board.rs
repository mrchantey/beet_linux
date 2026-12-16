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
/// <Board name="virt" platform="linux-arm64" boot="QemuDirect" ram_mib=1024 console="ttyAMA0" data_device="/dev/vdb">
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
	/// The block device the writable `/data` partition is mounted from, ie
	/// `/dev/vdb`. A board without one cannot be built.
	#[reflect(default)]
	pub data_device: Option<SmolStr>,
}

/// The userspace every board beneath shares, its [`ImageSource`] children
/// the build system's inputs.
#[derive(Debug, Clone, PartialEq, Component, Reflect)]
#[reflect(Component)]
pub struct Userspace {
	/// The C library, ie `glibc`, matching the runtime's target triple.
	pub libc: SmolStr,
	/// The init system, ie `systemd`.
	pub init: SmolStr,
}

/// The container every image builds and boots in, pinned so a later build
/// resolves the same tools: its base image by digest, its packages by a
/// snapshot.debian.org timestamp.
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
	/// The snapshot.debian.org timestamp apt resolves against, ie
	/// `20261215T000000Z`.
	pub snapshot: SmolStr,
}

impl BuildContainer {
	/// The base image pinned by digest, ie `docker.io/library/debian@sha256:..`.
	pub fn base(&self) -> String { format!("{}@{}", self.image, self.digest) }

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
	/// The Rockchip BootROM's USB download: DDR init, then SPL, BL31 and
	/// U-Boot, every stage into RAM, the kernel sent by `fastboot boot`.
	RockchipMaskrom,
}

/// What an [`ImageSource`] provides to a build.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Reflect)]
pub enum SourceRole {
	/// The build system and the shared userspace it assembles.
	Userspace,
	/// The Linux kernel.
	Kernel,
	/// The bootloader, ie U-Boot.
	Bootloader,
	/// The vendor DDR initialization blob the BootROM runs first.
	DdrInit,
	/// The secure monitor, ARM trusted firmware's BL31.
	Bl31,
}

/// An input a build fetches: a repository at a revision, one file of it, or
/// a release tarball whose `rev` is the version its url names, pinned by a
/// full commit or a digest.
#[derive(Debug, Clone, PartialEq, Component, Reflect)]
#[reflect(Component)]
pub struct ImageSource {
	/// What it provides.
	pub role: SourceRole,
	/// The https url it is fetched from.
	pub url: SmolStr,
	/// The branch, tag or commit; anything but a full commit is unpinned.
	pub rev: SmolStr,
	/// The file within the repository, for a blob.
	#[reflect(default)]
	pub path: Option<SmolStr>,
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
			Self::QemuDirect | Self::RockchipMaskrom => &[Platform::LinuxArm64],
		}
	}

	/// The inputs a build for this boot method needs, each exactly once.
	pub fn roles(&self) -> &'static [SourceRole] {
		match self {
			Self::QemuDirect => &[SourceRole::Userspace, SourceRole::Kernel],
			Self::RockchipMaskrom => &[
				SourceRole::Userspace,
				SourceRole::Kernel,
				SourceRole::Bootloader,
				SourceRole::DdrInit,
				SourceRole::Bl31,
			],
		}
	}

	/// The files a build produces under `out/buildroot/<board>/images`, each
	/// with what it is.
	pub fn outputs(&self) -> &'static [(&'static str, &'static str)] {
		match self {
			Self::QemuDirect => &[
				("Image", "the kernel QEMU loads directly"),
				("rootfs.ext4", "the shared userspace, mounted read only"),
			],
			Self::RockchipMaskrom => &[
				("usb471.bin", "DDR init, the BootROM's first download"),
				("usb472.bin", "SPL, BL31 and U-Boot, the second download"),
				(
					"boot.img",
					"kernel, device tree and initramfs, sent by fastboot boot",
				),
				("rootfs.ext4", "the shared userspace, read only on SD"),
			],
		}
	}

	/// The audits a build must pass before anything reaches the board.
	pub fn checks(&self) -> &'static [&'static str] {
		match self {
			Self::QemuDirect => &[
				"every input hash verified before the build",
				"the guest has no network device",
			],
			Self::RockchipMaskrom => &[
				"every input hash verified before the build",
				"kernel config without RK_NAND, RK_FLASH or MTD_NAND_ROCKCHIP",
				"device tree with the NAND controller disabled and no unique identifier",
				"U-Boot with ENV_IS_NOWHERE and without CMD_SAVEENV, ums or fastboot flash",
			],
		}
	}

	/// What booting writes, the boot's risk to the board.
	pub fn writes(&self) -> &'static str {
		match self {
			Self::QemuDirect => {
				"nothing: the guest runs over a disposable overlay"
			}
			Self::RockchipMaskrom => {
				"nothing: every stage runs from RAM, NAND is never opened, and a DC power cycle returns to stock"
			}
		}
	}
}

impl ImageSource {
	/// Whether the url is a release tarball, its `rev` the version it names.
	pub fn is_tarball(&self) -> bool {
		[".tar.xz", ".tar.gz", ".tar.bz2"]
			.iter()
			.any(|ext| self.url.ends_with(ext))
	}

	/// Whether a build fetches exactly this input every time: a full commit
	/// or a digest.
	pub fn is_pinned(&self) -> bool {
		self.sha256.is_some() || is_hex(&self.rev, 40)
	}

	/// Refuses a malformed source: an insecure url, an empty revision, a
	/// tarball whose url does not name its revision, or a digest that is not
	/// sha256.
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
		if self.is_tarball() && !self.url.contains(self.rev.as_str()) {
			bevybail!(
				"{:?} tarball `{}` does not name its version `{}`",
				self.role,
				self.url,
				self.rev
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
		Ok(())
	}
}

/// Whether `text` is `len` lowercase hex digits.
fn is_hex(text: &str, len: usize) -> bool {
	text.len() == len
		&& text.chars().all(|ch| matches!(ch, '0'..='9' | 'a'..='f'))
}
