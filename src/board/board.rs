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
	/// The system on chip, ie `rk3326`, for the tools that address it by
	/// name, ie the Rockchip boot loader. A virtual board has none.
	#[reflect(default)]
	pub soc: Option<SmolStr>,
}

impl Board {
	/// The board's build directory, refusing a name that is not a path
	/// below `out/buildroot`.
	pub fn build_dir(&self) -> Result<WsPath> {
		WsPath::new("out/buildroot")?.try_join(&self.name)
	}

	/// The directory a build's outputs land in.
	pub fn images_dir(&self) -> Result<WsPath> {
		self.build_dir()?.try_join("images")
	}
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
	/// The Raspberry Pi BootROM's SD boot of `bootcode.bin` alone, which
	/// loads the VideoCore firmware and everything after it from the host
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
	/// The bootloader, ie U-Boot.
	Bootloader,
	/// The vendor DDR initialization blob the BootROM runs first.
	DdrInit,
	/// The secure monitor, ARM trusted firmware's BL31.
	Bl31,
	/// The Raspberry Pi's second stage, `bootcode.bin`, which the BootROM
	/// loads from the card.
	BootCode,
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
			Self::Bootloader => "BEET_BOOTLOADER",
			Self::DdrInit => "BEET_DDR_INIT",
			Self::Bl31 => "BEET_BL31",
			Self::BootCode => "BEET_BOOTCODE",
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
/// <ImageSource role="Bl31"
/// 	url="https://raw.githubusercontent.com/rockchip-linux/rkbin/0403f3de768c5913475edcc5befc273e2243db78/bin/rk33/rk3326_bl31_v1.37.elf"
/// 	rev="0403f3de768c5913475edcc5befc273e2243db78"
/// 	sha256="1174a89ad30b7e4fb21d3f3794f23946f659c45de8e0414c9dbf717199f43b7b"
/// 	license="LicenseRef-rkbin: redistributable binary, no reverse engineering"/>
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
			Self::QemuDirect | Self::RockchipMaskrom | Self::RpiNetboot => {
				&[Platform::LinuxArm64]
			}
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
			Self::RpiNetboot => &[
				SourceRole::Userspace,
				SourceRole::BootCode,
				SourceRole::GpuFirmware,
				SourceRole::GpuFixup,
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
				(
					"u-boot-rockchip-usb471.bin",
					"DDR init, the 471 entry of the loader ram-boot merges",
				),
				(
					"u-boot-rockchip-usb472.bin",
					"SPL, BL31 and U-Boot, the loader's 472 entry",
				),
				(
					"boot.img",
					"FIT of kernel, device tree and marker initramfs, sent by fastboot boot",
				),
				("beet-build", "the build marker both gadgets report"),
				("rootfs.ext4", "the shared userspace, read only on SD"),
			],
			// served beside the pinned firmware and the board's config.txt
			Self::RpiNetboot => &[],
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
				"kernel config without MTD, RK_NAND, RK_FLASH, mass storage or DDR frequency scaling",
				"device trees with the NAND controller disabled and no unique identifier",
				"U-Boot with ENV_IS_NOWHERE and without MMC, NAND, SPI flash, USB host, CMD_SAVEENV, ums, rockusb or fastboot flash",
				"nothing bootable written until the audit passes",
			],
			Self::RpiNetboot => &[
				"every input hash verified before it is written or served",
				"the card takes bootcode.bin alone, refused on a fixed disk, several partitions or any other file",
				"DHCP and TFTP on the adapter alone, with no router, DNS or forwarding",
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

	/// The file on this host, fetched once into `out/sources/<sha256>/` and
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
fn is_hex(text: &str, len: usize) -> bool {
	text.len() == len
		&& text.chars().all(|ch| matches!(ch, '0'..='9' | 'a'..='f'))
}
