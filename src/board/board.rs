use beet::prelude::*;

/// A machine an image targets, physical or virtual. A board selects an
/// existing Beet runtime [`Platform`], never a platform of its own, and
/// varies from other boards only in how it boots and what it boots.
///
/// Its [`ImageSource`] children are its board inputs, joined by those of
/// the [`Userspace`] above it:
///
/// ```bsx
/// <Board name="virt" platform="linux-arm64" boot="QemuDirect" ram_mib=1024 console="ttyAMA0">
/// 	<ImageSource role="Kernel" url="https://gitlab.com/buildroot.org/buildroot" rev="2025.02.x" license="GPL-2.0-only"/>
/// 	<Manifest/>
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

/// An input a build fetches: a repository at a revision, or one file of it
/// pinned by digest.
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

	/// The files a build produces, each with what it is.
	pub fn outputs(&self) -> &'static [(&'static str, &'static str)] {
		match self {
			Self::QemuDirect => &[
				("Image", "the kernel QEMU loads directly"),
				("rootfs.squashfs", "the shared userspace, read only"),
			],
			Self::RockchipMaskrom => &[
				("usb471.bin", "DDR init, the BootROM's first download"),
				("usb472.bin", "SPL, BL31 and U-Boot, the second download"),
				(
					"boot.img",
					"kernel, device tree and initramfs, sent by fastboot boot",
				),
				("rootfs.squashfs", "the shared userspace, read only on SD"),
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
	/// Whether a build fetches exactly this input every time: a full commit
	/// or a file digest.
	pub fn is_pinned(&self) -> bool {
		self.sha256.is_some() || is_hex(&self.rev, 40)
	}

	/// Refuses a malformed source: an insecure url, an empty revision or a
	/// digest that is not sha256.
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
		Ok(())
	}
}

/// Whether `text` is `len` lowercase hex digits.
fn is_hex(text: &str, len: usize) -> bool {
	text.len() == len
		&& text.chars().all(|ch| matches!(ch, '0'..='9' | 'a'..='f'))
}
