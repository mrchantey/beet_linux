use crate::prelude::*;
use beet::prelude::*;

/// A board's build described before anything is fetched, built or written:
/// its inputs, outputs, checks and risk, refused when the board cannot be
/// built as declared.
#[derive(Debug, Clone, PartialEq)]
pub struct BoardManifest {
	board: Board,
	userspace: Userspace,
	/// The container the image builds in, if declared.
	container: Option<BuildContainer>,
	/// The board's own inputs and the shared userspace's, sorted by role.
	sources: Vec<ImageSource>,
}

impl BoardManifest {
	/// Validates `board` with `userspace`, their build `containers` and
	/// `sources`, refusing an unsupported platform, a malformed source or
	/// container, a role missing or declared twice, or two containers.
	pub fn new(
		board: Board,
		userspace: Userspace,
		mut containers: Vec<BuildContainer>,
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
		for source in &sources {
			source.validate()?;
		}
		if containers.len() > 1 {
			bevybail!(
				"board `{}` declares {} build containers",
				board.name,
				containers.len()
			);
		}
		let container = containers.pop();
		if let Some(container) = &container {
			container.validate()?;
		}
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
			container,
			sources,
		}
		.xok()
	}

	/// The manifest of the board `entity` is authored under, its sources and
	/// build container the board's children and those of the nearest
	/// [`Userspace`].
	pub async fn of(entity: &AsyncEntity) -> Result<Self> {
		entity
			.with_state::<(
				AncestorQuery<&Board>,
				AncestorQuery<&Userspace>,
				Query<&Children>,
				Query<&ImageSource>,
				Query<&BuildContainer>,
			), _>(
				|entity,
				 (boards, userspaces, children, sources, containers)| {
					let board_entity = boards.get_entity(entity)?;
					let userspace_entity = userspaces.get_entity(entity)?;
					let inputs = [board_entity, userspace_entity]
						.into_iter()
						.flat_map(|parent| {
							children.get(parent).into_iter().flatten()
						})
						.copied()
						.collect::<Vec<_>>();
					Self::new(
						boards.get(entity)?.clone(),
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
					)
				},
			)
			.await?
	}

	/// The board this manifest builds.
	pub fn board(&self) -> &Board { &self.board }

	/// The source declared for `role`, one per role once validated.
	pub fn source(&self, role: SourceRole) -> Option<&ImageSource> {
		self.sources.iter().find(|source| source.role == role)
	}

	/// The environment `images/build.sh`, `vm.sh` and `test.sh` read, every
	/// pin taken from the board's declaration: the board, its boot method and
	/// data device, the container, and each input's url, version, sha256 and
	/// license under its role's [`SourceRole::env_prefix`]. Refuses a board
	/// with an unpinned input, no build container or no data device, since a
	/// build that fetches whatever is current cannot be rebuilt.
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
		let Some(data_device) = &self.board.data_device else {
			bevybail!("board `{}` declares no data device", self.board.name);
		};
		let mut env = vec![
			("BEET_BOARD".into(), self.board.name.clone()),
			("BEET_BOOT".into(), format!("{:?}", self.board.boot).into()),
			("BEET_DATA_DEVICE".into(), data_device.clone()),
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
			"board      {}\nplatform   {} ({})\nboot       {:?}\nram        {} MiB\nconsole    {}\ndata       {}\nuserspace  {}, {}\nwrites     {}\n\nsources\n",
			board.name,
			board.platform,
			board.platform.triple(),
			boot,
			board.ram_mib,
			board.console,
			board.data_device.as_deref().unwrap_or("undeclared"),
			self.userspace.libc,
			self.userspace.init,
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
		let images = board
			.images_dir()
			.map_or_else(|err| err.to_string(), |dir| dir.to_string());
		if boot.outputs().is_empty() {
			out.push_str("  none, the board boots its pinned inputs alone\n");
		}
		for (name, about) in boot.outputs() {
			out.push_str(&format!(
				"  {:<45}{about}\n",
				format!("{images}/{name}")
			));
		}
		out.push_str("\nchecks\n");
		for check in boot.checks() {
			out.push_str(&format!("  {check}\n"));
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
#[action(route = "manifest")]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
pub async fn Manifest(cx: ActionContext<RequestParts>) -> Result<String> {
	BoardManifest::of(&cx.caller).await?.render().xok()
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
			data_device: Some("/dev/vdb".into()),
			soc: None,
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
			board("pidgeot", boot),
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
		let pidgeot = manifest(BootMethod::RockchipMaskrom).unwrap().render();
		virt.clone()
			.xpect_contains("Userspace")
			.xpect_contains("images/rootfs.ext4")
			.xnot()
			.xpect_contains("usb471");
		pidgeot
			.xpect_contains("Userspace")
			.xpect_contains("images/rootfs.ext4")
			.xpect_contains(
				"out/buildroot/pidgeot/images/u-boot-rockchip-usb472.bin",
			)
			.xpect_contains("NAND is never opened")
			.xpect_contains("RK_NAND");
	}

	#[beet::test]
	fn refuses_a_missing_or_doubled_input() {
		let boot = BootMethod::RockchipMaskrom;
		let mut missing = sources(boot);
		missing.retain(|source| source.role != SourceRole::DdrInit);
		BoardManifest::new(
			board("pidgeot", boot),
			userspace(),
			vec![container()],
			missing,
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("missing its DdrInit");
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
		let mut host = board("pidgeot", BootMethod::RockchipMaskrom);
		host.platform = Platform::LinuxX64;
		BoardManifest::new(
			host,
			userspace(),
			vec![container()],
			sources(BootMethod::RockchipMaskrom),
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("does not support linux-x64");
		let mut extra = sources(BootMethod::QemuDirect);
		extra.push(source(SourceRole::Bl31, "https://example.org/rkbin"));
		virt(extra)
			.unwrap_err()
			.to_string()
			.xpect_contains("takes no Bl31");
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
		env_value(&env, "BEET_DATA_DEVICE").xpect_eq("/dev/vdb");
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
	fn image_env_carries_the_rockchip_stages() {
		let boot = BootMethod::RockchipMaskrom;
		let mut sources = pinned_sources();
		sources.extend([
			tarball(SourceRole::Bootloader, "u-boot", "2026.07"),
			tarball(SourceRole::DdrInit, "rk3326_ddr", "v2.12"),
			tarball(SourceRole::Bl31, "rk3326_bl31", "v1.37"),
		]);
		let env = BoardManifest::new(
			board("pidgeot", boot),
			userspace(),
			vec![container()],
			sources,
		)
		.unwrap()
		.image_env()
		.unwrap();
		env_value(&env, "BEET_BOOT").xpect_eq("RockchipMaskrom");
		env_value(&env, "BEET_BOOTLOADER_VERSION").xpect_eq("2026.07");
		env_value(&env, "BEET_DDR_INIT_URL")
			.xpect_eq("https://example.org/rk3326_ddr-v2.12.tar.xz");
		env_value(&env, "BEET_BL31_SHA256").xpect_eq(DIGEST);
		env_value(&env, "BEET_BL31_LICENSE").xpect_eq("GPL-2.0-only");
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
		manifest(BootMethod::RockchipMaskrom)
			.unwrap()
			.image_env()
			.unwrap_err()
			.to_string()
			.xpect_contains("unpinned inputs");
		let mut no_data = board("virt", BootMethod::QemuDirect);
		no_data.data_device = None;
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
		.xpect_contains("no data device");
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
