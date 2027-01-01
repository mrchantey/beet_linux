use crate::prelude::*;
use beet::prelude::*;

/// A board's build described before anything is fetched, built or written:
/// its inputs, outputs, checks and risk, refused when the board cannot be
/// built as declared.
#[derive(Debug, Clone, PartialEq)]
pub struct BoardManifest {
	board: Board,
	userspace: Userspace,
	/// The image built, and each fragment it adds, in the order it names them.
	image: Image,
	fragments: Vec<ImageFragment>,
	/// The container the image builds in, if declared.
	container: Option<BuildContainer>,
	/// The board's own inputs and the shared userspace's, sorted by role.
	sources: Vec<ImageSource>,
}

impl BoardManifest {
	/// Validates `board` with `userspace`, their build `containers` and
	/// `sources`, refusing an unsupported platform, a malformed source or
	/// container, a role missing or declared twice, or two containers. Its
	/// image is one named [`Image::BASE`] with no fragment and no package until
	/// [`with_image`](Self::with_image) names another.
	pub fn new(
		board: Board,
		userspace: Userspace,
		containers: Vec<BuildContainer>,
		mut sources: Vec<ImageSource>,
	) -> Result<Self> {
		if !board.boot.platforms().contains(&board.platform) {
			bevybail!(
				"board `{}` boots by {:?}, which does not support {}",
				board.name,
				board.boot,
				board.platform
			);
		}
		board.validate()?;
		for source in &sources {
			source.validate()?;
		}
		let container = BuildContainer::declared(
			&format!("board `{}`", board.name),
			containers,
		)?;
		sources.sort_by_key(|source| source.role);
		for role in board.boot.roles() {
			match sources.iter().filter(|source| source.role == *role).count() {
				1 => {}
				0 => bevybail!(
					"board `{}` is missing its {role:?} source",
					board.name
				),
				count => bevybail!(
					"board `{}` declares {count} {role:?} sources",
					board.name
				),
			}
		}
		if let Some(extra) = sources
			.iter()
			.find(|source| !board.boot.roles().contains(&source.role))
		{
			bevybail!(
				"board `{}` boots by {:?}, which takes no {:?} source",
				board.name,
				board.boot,
				extra.role
			);
		}
		Self {
			board,
			userspace,
			image: Image::default(),
			fragments: Vec::new(),
			container,
			sources,
		}
		.xok()
	}

	/// The manifest building `image`, its fragments resolved among
	/// `declared`, refusing a name that is no folder's, and a fragment named
	/// twice or declared nowhere or twice.
	pub fn with_image(
		mut self,
		image: Image,
		declared: &[ImageFragment],
	) -> Result<Self> {
		self.fragments = image.resolve(declared)?;
		self.image = image;
		self.xok()
	}

	/// The manifest of the board `entity` is authored under, building its
	/// image `name`, [`Image::BASE`] where none is named. Its sources and build
	/// container are the board's children and those of the nearest
	/// [`Userspace`], its images the board's alone and the fragments they name
	/// the userspace's.
	pub async fn of(entity: &AsyncEntity, name: Option<&str>) -> Result<Self> {
		let name = SmolStr::from(name.unwrap_or(Image::BASE));
		entity
			.with_state::<(
				AncestorQuery<&Board>,
				AncestorQuery<&Userspace>,
				Query<&Children>,
				Query<&ImageSource>,
				Query<&BuildContainer>,
				Query<&Image>,
				Query<&ImageFragment>,
			), _>(
				move |entity,
				      (
					boards,
					userspaces,
					children,
					sources,
					containers,
					images,
					fragments,
				)| {
					let board_entity = boards.get_entity(entity)?;
					let userspace_entity = userspaces.get_entity(entity)?;
					let inputs = [board_entity, userspace_entity]
						.into_iter()
						.flat_map(|parent| {
							children.get(parent).into_iter().flatten()
						})
						.copied()
						.collect::<Vec<_>>();
					let board = boards.get(entity)?;
					let images = children
						.get(board_entity)
						.into_iter()
						.flatten()
						.filter_map(|child| images.get(*child).ok())
						.collect::<Vec<_>>();
					let image = Image::named(&board.name, &images, &name)?;
					Self::new(
						board.clone(),
						userspaces.get(entity)?.clone(),
						inputs
							.iter()
							.filter_map(|child| containers.get(*child).ok())
							.cloned()
							.collect(),
						inputs
							.iter()
							.filter_map(|child| sources.get(*child).ok())
							.cloned()
							.collect(),
					)?
					.with_image(
						image.clone(),
						&inputs
							.iter()
							.filter_map(|child| fragments.get(*child).ok())
							.cloned()
							.collect::<Vec<_>>(),
					)
				},
			)
			.await?
	}

	/// The board this manifest builds for.
	pub fn board(&self) -> &Board { &self.board }

	/// The userspace the image shares.
	pub fn userspace(&self) -> &Userspace { &self.userspace }

	/// The image this manifest builds.
	pub fn image(&self) -> &Image { &self.image }

	/// The image's build directory, refusing a name that is not a path below
	/// `out/buildroot`.
	pub fn build_dir(&self) -> Result<WsPath> {
		WsPath::new("out/buildroot")?
			.try_join(&self.board.name)?
			.try_join(&self.image.name)
	}

	/// The directory a build's outputs land in.
	pub fn images_dir(&self) -> Result<WsPath> {
		self.build_dir()?.try_join("images")
	}

	/// The devices the image's fragments ask of a guest, each once.
	pub fn guest_devices(&self) -> Vec<GuestDevice> {
		let mut devices = self
			.fragments
			.iter()
			.flat_map(|fragment| fragment.devices.iter().copied())
			.collect::<Vec<_>>();
		devices.sort();
		devices.dedup();
		devices
	}

	/// The folders the image is built from in this repository, each over the
	/// one before: the shared userspace, its board, then its fragments.
	pub fn layers(&self) -> Vec<String> {
		["images".to_string(), format!("boards/{}", self.board.name)]
			.into_iter()
			.chain(
				self.image
					.fragments
					.iter()
					.map(|name| format!("images/fragments/{name}")),
			)
			.collect()
	}

	/// The source declared for `role`, one per role once validated.
	pub fn source(&self, role: SourceRole) -> Option<&ImageSource> {
		self.sources.iter().find(|source| source.role == role)
	}

	/// The environment `images/build.sh`, `vm.sh` and `test.sh` read, every
	/// pin taken from the board's declaration: the board, its boot method,
	/// console, command line and device tree, the image, its data source, layers, package and guest devices,
	/// the container, and each input's url, version, sha256 and license under
	/// its role's [`SourceRole::env_prefix`]. Refuses a board with an unpinned
	/// input, no build container or no data source, since a build that fetches whatever is current cannot be rebuilt.
	pub fn image_env(&self) -> Result<Vec<(SmolStr, SmolStr)>> {
		let unpinned = self
			.unpinned()
			.map(|source| format!("{:?}", source.role))
			.collect::<Vec<_>>();
		if !unpinned.is_empty() {
			bevybail!(
				"board `{}` has unpinned inputs, pin them before building: {}",
				self.board.name,
				unpinned.join(", ")
			);
		}
		let Some(container) = &self.container else {
			bevybail!(
				"board `{}` declares no build container",
				self.board.name
			);
		};
		let Some(data_source) = &self.board.data_source else {
			bevybail!("board `{}` declares no data source", self.board.name);
		};
		let mut env = vec![
			("BEET_BOARD".into(), self.board.name.clone()),
			("BEET_BOOT".into(), format!("{:?}", self.board.boot).into()),
			("BEET_CONSOLE".into(), self.board.console.clone()),
			("BEET_COMMAND_LINE".into(), self.board.command_line().into()),
			("BEET_DATA_SOURCE".into(), data_source.clone()),
			(
				"BEET_DEVICE_TREE".into(),
				self.board.device_tree.clone().unwrap_or_default(),
			),
			("BEET_IMAGE".into(), self.image.name.clone()),
			("BEET_LAYERS".into(), self.layers().join(" ").into()),
			(
				"BEET_IMAGE_PACKAGE".into(),
				self.image.package.clone().unwrap_or_default(),
			),
			(
				"BEET_GUEST_DEVICES".into(),
				self.guest_devices()
					.iter()
					.map(|device| format!("{device:?}"))
					.collect::<Vec<_>>()
					.join(" ")
					.into(),
			),
			("CONTAINER_BASE".into(), container.base().into()),
			("DEBIAN_SNAPSHOT".into(), container.snapshot.clone()),
		];
		for source in &self.sources {
			let Some(sha256) = &source.sha256 else {
				bevybail!(
					"{:?} source `{}` is not a file pinned by sha256, the only form the image scripts take",
					source.role,
					source.url
				);
			};
			let prefix = source.role.env_prefix();
			env.extend([
				(format!("{prefix}_URL").into(), source.url.clone()),
				(format!("{prefix}_VERSION").into(), source.rev.clone()),
				(format!("{prefix}_SHA256").into(), sha256.clone()),
				(format!("{prefix}_LICENSE").into(), source.license.clone()),
			]);
		}
		env.xok()
	}

	/// The inputs not pinned to a commit or digest.
	pub fn unpinned(&self) -> impl Iterator<Item = &ImageSource> {
		self.sources.iter().filter(|source| !source.is_pinned())
	}

	/// The manifest as aligned text, one section per heading.
	pub fn render(&self) -> String {
		let board = &self.board;
		let boot = board.boot;
		let mut out = format!(
			"board      {}\nplatform   {} ({})\nboot       {:?}\nram        {} MiB\nconsole    {}\ndata       {}\nuserspace  {}, {}\nimage      {}\nfragments  {}\npackage    {}\nwrites     {}\n\nsources\n",
			board.name,
			board.platform,
			board.platform.triple().unwrap_or("no target triple"),
			boot,
			board.ram_mib,
			board.console,
			board.data_source.as_deref().unwrap_or("undeclared"),
			self.userspace.libc,
			self.userspace.init,
			self.image.name,
			match self.image.fragments.as_slice() {
				[] => "none".to_string(),
				fragments => fragments.join(", "),
			},
			self.image.package.as_deref().unwrap_or("none, no runtime"),
			boot.writes(),
		);
		for source in &self.sources {
			let pin = if source.is_pinned() {
				"pinned"
			} else {
				"unpinned"
			};
			out.push_str(&format!(
				"  {:<11} {} @ {} ({pin}, {})\n",
				format!("{:?}", source.role),
				source.url,
				source.rev,
				source.license
			));
		}
		out.push_str(&match &self.container {
			Some(container) => format!(
				"  {:<11} {} @ apt snapshot {} (pinned)\n",
				"Container",
				container.base(),
				container.snapshot
			),
			None => format!("  {:<11} undeclared\n", "Container"),
		});
		out.push_str("\noutputs\n");
		let images = self
			.images_dir()
			.map_or_else(|err| err.to_string(), |dir| dir.to_string());
		for (name, about) in board.outputs() {
			out.push_str(&format!(
				"  {:<50}{about}\n",
				format!("{images}/{name}")
			));
		}
		for (heading, checks) in [
			("a build passes", boot.build_checks()),
			("a boot holds", boot.boot_checks()),
		] {
			out.push_str(&format!("\n{heading}\n"));
			for check in checks {
				out.push_str(&format!("  {check}\n"));
			}
		}
		out.push_str("\nrisk\n");
		let unpinned = self
			.unpinned()
			.map(|source| format!("{:?}", source.role))
			.collect::<Vec<_>>();
		if unpinned.is_empty() {
			out.push_str("  every input pinned\n");
		} else {
			out.push_str(&format!(
				"  unpinned inputs, pinned before the first build: {}\n",
				unpinned.join(", ")
			));
		}
		out
	}
}

/// Describes the board's image build without fetching, building or writing
/// anything: its inputs, outputs, checks and risk. A board that cannot be
/// built as declared is refused.
#[action(exchange)]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
pub async fn Manifest(
	/// The image described, defaults to `base`.
	#[param]
	image: Option<SmolStr>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	BoardManifest::of(&cx.caller, image.as_deref())
		.await?
		.render()
		.xok()
}

#[cfg(test)]
pub(super) mod test {
	use crate::prelude::*;
	use beet::prelude::*;

	const DIGEST: &str =
		"74e99aa5e60e242e0a165fed8cb2ea0d054bf7a401f01861d403d75733456613";

	fn source(role: SourceRole, url: &str) -> ImageSource {
		ImageSource {
			role,
			url: url.into(),
			rev: "main".into(),
			sha256: None,
			license: "GPL-2.0-only".into(),
		}
	}

	/// A release tarball of `name` at `rev`, pinned by `sha256`.
	fn tarball(role: SourceRole, name: &str, rev: &str) -> ImageSource {
		ImageSource {
			rev: rev.into(),
			sha256: Some(DIGEST.into()),
			..source(role, &format!("https://example.org/{name}-{rev}.tar.xz"))
		}
	}

	fn board(name: &str, boot: BootMethod) -> Board {
		Board {
			name: name.into(),
			platform: Platform::LinuxArm64,
			boot,
			ram_mib: 1024,
			console: "ttyAMA0".into(),
			data_source: Some("/dev/vdb".into()),
			device_tree: (boot == BootMethod::RpiNetboot)
				.then(|| "bcm2837-rpi-3-b.dtb".into()),
		}
	}

	fn userspace() -> Userspace {
		Userspace {
			libc: "glibc".into(),
			init: "systemd".into(),
		}
	}

	fn container() -> BuildContainer {
		BuildContainer {
			image: "docker.io/library/debian".into(),
			digest: format!("sha256:{DIGEST}").into(),
			snapshot: "20261215T000000Z".into(),
		}
	}

	/// Every source `boot` needs, one per role.
	pub(crate) fn sources(boot: BootMethod) -> Vec<ImageSource> {
		boot.roles()
			.iter()
			.map(|role| source(*role, "https://example.org/repo"))
			.collect()
	}

	/// The virt board's sources, each a pinned release tarball.
	pub(crate) fn pinned_sources() -> Vec<ImageSource> {
		vec![
			tarball(SourceRole::Userspace, "buildroot", "2025.02.20"),
			tarball(SourceRole::Kernel, "linux", "6.12.117"),
		]
	}

	pub(crate) fn manifest(boot: BootMethod) -> Result<BoardManifest> {
		BoardManifest::new(
			board("rpi3", boot),
			userspace(),
			vec![container()],
			sources(boot),
		)
	}

	pub(crate) fn virt(sources: Vec<ImageSource>) -> Result<BoardManifest> {
		BoardManifest::new(
			board("virt", BootMethod::QemuDirect),
			userspace(),
			vec![container()],
			sources,
		)
	}

	fn env_value(env: &[(SmolStr, SmolStr)], key: &str) -> SmolStr {
		env.iter()
			.find(|(name, _)| name == key)
			.map(|(_, value)| value.clone())
			.unwrap()
	}

	#[beet::test]
	fn boards_differ_only_where_boot_does() {
		let virt = manifest(BootMethod::QemuDirect).unwrap().render();
		let rpi3 = manifest(BootMethod::RpiNetboot).unwrap().render();
		virt.clone()
			.xpect_contains("linux-arm64 (aarch64-unknown-linux-gnu)")
			.xpect_contains("Userspace")
			.xpect_contains("images/rootfs.ext4")
			.xnot()
			.xpect_contains("Bootcode");
		rpi3.xpect_contains("Userspace")
			.xpect_contains("Bootcode")
			.xpect_contains("images/rootfs.cpio.zst")
			.xpect_contains("images/bcm2837-rpi-3-b.dtb")
			.xpect_contains("bootcode.bin once to the card");
	}

	#[beet::test]
	fn refuses_a_missing_or_doubled_input() {
		let boot = BootMethod::RpiNetboot;
		let mut missing = sources(boot);
		missing.retain(|source| source.role != SourceRole::GpuFixup);
		BoardManifest::new(
			board("rpi3", boot),
			userspace(),
			vec![container()],
			missing,
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("missing its GpuFixup");
		// a pin authored in both the board and the userspace
		let mut doubled = pinned_sources();
		doubled.push(tarball(SourceRole::Kernel, "linux", "6.12.118"));
		virt(doubled)
			.unwrap_err()
			.to_string()
			.xpect_contains("2 Kernel");
		BoardManifest::new(
			board("virt", BootMethod::QemuDirect),
			userspace(),
			vec![container(), container()],
			pinned_sources(),
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("2 build containers");
	}

	#[beet::test]
	fn refuses_an_unsupported_combination() {
		let mut host = board("rpi3", BootMethod::RpiNetboot);
		host.platform = Platform::LinuxX64;
		BoardManifest::new(
			host,
			userspace(),
			vec![container()],
			sources(BootMethod::RpiNetboot),
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("does not support linux-x64");
		for (device_tree, refusal) in [
			(None, "names no device tree"),
			(Some("../tree.dtb".into()), "expected a `.dtb` file"),
		] {
			BoardManifest::new(
				Board {
					device_tree,
					..board("rpi3", BootMethod::RpiNetboot)
				},
				userspace(),
				vec![container()],
				sources(BootMethod::RpiNetboot),
			)
			.unwrap_err()
			.to_string()
			.xpect_contains(refusal);
		}
		let mut extra = sources(BootMethod::QemuDirect);
		extra
			.push(source(SourceRole::Bootcode, "https://example.org/firmware"));
		virt(extra)
			.unwrap_err()
			.to_string()
			.xpect_contains("takes no Bootcode");
	}

	#[beet::test]
	fn refuses_a_malformed_source() {
		let mut insecure = sources(BootMethod::QemuDirect);
		insecure[0].url = "http://example.org/repo".into();
		virt(insecure)
			.unwrap_err()
			.to_string()
			.xpect_contains("https");
		let mut digest = sources(BootMethod::QemuDirect);
		digest[0].sha256 = Some("abc".into());
		virt(digest)
			.unwrap_err()
			.to_string()
			.xpect_contains("sha256");
		let mut misnamed = pinned_sources();
		misnamed[1].rev = "6.12.118".into();
		virt(misnamed)
			.unwrap_err()
			.to_string()
			.xpect_contains("does not name its revision `6.12.118`");
	}

	#[beet::test]
	fn refuses_bytes_off_their_pin() {
		let pinned = tarball(SourceRole::Kernel, "linux", "6.12.117");
		pinned
			.verify(b"not the kernel")
			.unwrap_err()
			.to_string()
			.xpect_contains(&format!("pinned {DIGEST}"));
		source(SourceRole::Kernel, "https://example.org/repo")
			.verify(b"")
			.unwrap_err()
			.to_string()
			.xpect_contains("not pinned by sha256");
		pinned
			.file_name()
			.unwrap()
			.xpect_eq("linux-6.12.117.tar.xz");
	}

	#[beet::test]
	fn refuses_a_malformed_container() {
		let unpinned = BuildContainer {
			digest: "latest".into(),
			..container()
		};
		BoardManifest::new(
			board("virt", BootMethod::QemuDirect),
			userspace(),
			vec![unpinned],
			pinned_sources(),
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("not pinned by a sha256 digest");
		let snapshot = BuildContainer {
			snapshot: "2026-12-15".into(),
			..container()
		};
		BoardManifest::new(
			board("virt", BootMethod::QemuDirect),
			userspace(),
			vec![snapshot],
			pinned_sources(),
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("not a timestamp");
	}

	#[beet::test]
	fn flags_unpinned_inputs() {
		let mut sources = sources(BootMethod::QemuDirect);
		sources[0].rev = "0123456789abcdef0123456789abcdef01234567".into();
		virt(sources).unwrap().render().xpect_contains(
			"unpinned inputs, pinned before the first build: Kernel",
		);
	}

	#[beet::test]
	fn image_env_carries_every_pin() {
		let env = virt(pinned_sources()).unwrap().image_env().unwrap();
		env_value(&env, "BEET_BOARD").xpect_eq("virt");
		env_value(&env, "BEET_DATA_SOURCE").xpect_eq("/dev/vdb");
		env_value(&env, "BEET_IMAGE").xpect_eq("base");
		env_value(&env, "BEET_CONSOLE").xpect_eq("ttyAMA0");
		env_value(&env, "BEET_COMMAND_LINE")
			.xpect_eq("root=/dev/vda ro console=ttyAMA0");
		env_value(&env, "BEET_DEVICE_TREE").xpect_eq("");
		env_value(&env, "BEET_LAYERS").xpect_eq("images boards/virt");
		env_value(&env, "DEBIAN_SNAPSHOT").xpect_eq("20261215T000000Z");
		env_value(&env, "CONTAINER_BASE")
			.xpect_eq(format!("docker.io/library/debian@sha256:{DIGEST}"));
		env_value(&env, "BUILDROOT_VERSION").xpect_eq("2025.02.20");
		env_value(&env, "BUILDROOT_SHA256").xpect_eq(DIGEST);
		env_value(&env, "BEET_KERNEL_URL")
			.xpect_eq("https://example.org/linux-6.12.117.tar.xz");
		// a changed pin reaches the build
		let mut bumped = pinned_sources();
		bumped[1] = tarball(SourceRole::Kernel, "linux", "6.12.118");
		virt(bumped)
			.unwrap()
			.image_env()
			.unwrap()
			.xmap(|env| env_value(&env, "BEET_KERNEL_VERSION"))
			.xpect_eq("6.12.118");
	}

	#[beet::test]
	fn an_image_carries_its_fragments() {
		let screen = ImageFragment {
			name: "screen".into(),
			devices: vec![GuestDevice::Keyboard, GuestDevice::Screen],
		};
		let image = Image {
			name: "wall".into(),
			fragments: vec!["screen".into()],
			package: Some("images/packages/base".into()),
		};
		let manifest = virt(pinned_sources())
			.unwrap()
			.with_image(image, &[screen, ImageFragment::new("sound")])
			.unwrap();
		let env = manifest.image_env().unwrap();
		env_value(&env, "BEET_IMAGE").xpect_eq("wall");
		env_value(&env, "BEET_LAYERS")
			.xpect_eq("images boards/virt images/fragments/screen");
		env_value(&env, "BEET_IMAGE_PACKAGE").xpect_eq("images/packages/base");
		env_value(&env, "BEET_GUEST_DEVICES").xpect_eq("Screen Keyboard");
		// each image has a build of its own
		manifest
			.render()
			.xpect_contains("out/buildroot/virt/wall/images/rootfs.ext4");
	}

	#[beet::test]
	fn image_env_refuses_an_unbuildable_board() {
		virt(sources(BootMethod::QemuDirect))
			.unwrap()
			.image_env()
			.unwrap_err()
			.to_string()
			.xpect_contains(
				"unpinned inputs, pin them before building: Userspace, Kernel",
			);
		manifest(BootMethod::RpiNetboot)
			.unwrap()
			.image_env()
			.unwrap_err()
			.to_string()
			.xpect_contains("unpinned inputs");
		let mut no_data = board("virt", BootMethod::QemuDirect);
		no_data.data_source = None;
		BoardManifest::new(
			no_data,
			userspace(),
			vec![container()],
			pinned_sources(),
		)
		.unwrap()
		.image_env()
		.unwrap_err()
		.to_string()
		.xpect_contains("no data source");
		BoardManifest::new(
			board("virt", BootMethod::QemuDirect),
			userspace(),
			vec![],
			pinned_sources(),
		)
		.unwrap()
		.image_env()
		.unwrap_err()
		.to_string()
		.xpect_contains("no build container");
		// pinned to a commit, but not a file the scripts can fetch
		let mut commit = pinned_sources();
		commit[1] = ImageSource {
			rev: "0123456789abcdef0123456789abcdef01234567".into(),
			..source(SourceRole::Kernel, "https://example.org/linux")
		};
		virt(commit)
			.unwrap()
			.image_env()
			.unwrap_err()
			.to_string()
			.xpect_contains("not a file pinned by sha256");
	}
}
