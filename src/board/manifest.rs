use crate::prelude::*;
use beet::prelude::*;

/// A board's build described before anything is fetched, built or written:
/// its inputs, outputs, checks and risk, refused when the board cannot be
/// built as declared.
#[derive(Debug, Clone, PartialEq)]
pub struct BoardManifest {
	board: Board,
	userspace: Userspace,
	/// The board's own inputs and the shared userspace's, sorted by role.
	sources: Vec<ImageSource>,
}

impl BoardManifest {
	/// Validates `board` with `userspace` and their `sources`, refusing an
	/// unsupported platform, a malformed source, or a role missing or
	/// declared twice.
	pub fn new(
		board: Board,
		userspace: Userspace,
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
			sources,
		}
		.xok()
	}

	/// The manifest of the board `entity` is authored under, its sources
	/// the board's children and those of the nearest [`Userspace`].
	pub async fn of(entity: &AsyncEntity) -> Result<Self> {
		entity
			.with_state::<(
				AncestorQuery<&Board>,
				AncestorQuery<&Userspace>,
				Query<&Children>,
				Query<&ImageSource>,
			), _>(|entity, (boards, userspaces, children, sources)| {
				let board_entity = boards.get_entity(entity)?;
				let userspace_entity = userspaces.get_entity(entity)?;
				let sources = [board_entity, userspace_entity]
					.into_iter()
					.flat_map(|parent| {
						children.get(parent).into_iter().flatten()
					})
					.filter_map(|child| sources.get(*child).ok().cloned())
					.collect();
				Self::new(
					boards.get(entity)?.clone(),
					userspaces.get(entity)?.clone(),
					sources,
				)
			})
			.await?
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
			"board      {}\nplatform   {} ({})\nboot       {:?}\nram        {} MiB\nconsole    {}\nuserspace  {}, {}\nwrites     {}\n\nsources\n",
			board.name,
			board.platform,
			board.platform.triple(),
			boot,
			board.ram_mib,
			board.console,
			self.userspace.libc,
			self.userspace.init,
			boot.writes(),
		);
		for source in &self.sources {
			let file = source
				.path
				.as_ref()
				.map(|path| format!(" {path}"))
				.unwrap_or_default();
			let pin = if source.is_pinned() {
				"pinned"
			} else {
				"unpinned"
			};
			out.push_str(&format!(
				"  {:<11} {}{file} @ {} ({pin}, {})\n",
				format!("{:?}", source.role),
				source.url,
				source.rev,
				source.license
			));
		}
		out.push_str("\noutputs\n");
		for (name, about) in boot.outputs() {
			out.push_str(&format!(
				"  {:<30}{about}\n",
				format!("out/{}/{name}", board.name)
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
mod test {
	use crate::prelude::*;
	use beet::prelude::*;

	fn source(role: SourceRole, url: &str) -> ImageSource {
		ImageSource {
			role,
			url: url.into(),
			rev: "main".into(),
			path: None,
			sha256: None,
			license: "GPL-2.0-only".into(),
		}
	}

	fn board(name: &str, boot: BootMethod) -> Board {
		Board {
			name: name.into(),
			platform: Platform::LinuxArm64,
			boot,
			ram_mib: 1024,
			console: "ttyAMA0".into(),
		}
	}

	fn userspace() -> Userspace {
		Userspace {
			libc: "glibc".into(),
			init: "systemd".into(),
		}
	}

	/// Every source `boot` needs, one per role.
	fn sources(boot: BootMethod) -> Vec<ImageSource> {
		boot.roles()
			.iter()
			.map(|role| source(*role, "https://example.org/repo"))
			.collect()
	}

	fn manifest(boot: BootMethod) -> Result<BoardManifest> {
		BoardManifest::new(board("pidgeot", boot), userspace(), sources(boot))
	}

	#[beet::test]
	fn boards_differ_only_where_boot_does() {
		let virt = manifest(BootMethod::QemuDirect).unwrap().render();
		let pidgeot = manifest(BootMethod::RockchipMaskrom).unwrap().render();
		virt.clone()
			.xpect_contains("Userspace")
			.xpect_contains("out/pidgeot/rootfs.squashfs")
			.xnot()
			.xpect_contains("usb471.bin");
		pidgeot
			.xpect_contains("Userspace")
			.xpect_contains("out/pidgeot/rootfs.squashfs")
			.xpect_contains("out/pidgeot/usb471.bin")
			.xpect_contains("NAND is never opened")
			.xpect_contains("RK_NAND");
	}

	#[beet::test]
	fn refuses_a_missing_or_doubled_input() {
		let boot = BootMethod::RockchipMaskrom;
		let mut missing = sources(boot);
		missing.retain(|source| source.role != SourceRole::DdrInit);
		BoardManifest::new(board("pidgeot", boot), userspace(), missing)
			.unwrap_err()
			.to_string()
			.xpect_contains("missing its DdrInit");
		let mut doubled = sources(boot);
		doubled.push(source(SourceRole::Kernel, "https://example.org/other"));
		BoardManifest::new(board("pidgeot", boot), userspace(), doubled)
			.unwrap_err()
			.to_string()
			.xpect_contains("2 Kernel");
	}

	#[beet::test]
	fn refuses_an_unsupported_combination() {
		let mut host = board("pidgeot", BootMethod::RockchipMaskrom);
		host.platform = Platform::LinuxX64;
		BoardManifest::new(
			host,
			userspace(),
			sources(BootMethod::RockchipMaskrom),
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("does not support linux-x64");
		let mut extra = sources(BootMethod::QemuDirect);
		extra.push(source(SourceRole::Bl31, "https://example.org/rkbin"));
		BoardManifest::new(
			board("virt", BootMethod::QemuDirect),
			userspace(),
			extra,
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("takes no Bl31");
	}

	#[beet::test]
	fn refuses_a_malformed_source() {
		let mut insecure = sources(BootMethod::QemuDirect);
		insecure[0].url = "http://example.org/repo".into();
		BoardManifest::new(
			board("virt", BootMethod::QemuDirect),
			userspace(),
			insecure,
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("https");
		let mut digest = sources(BootMethod::QemuDirect);
		digest[0].sha256 = Some("abc".into());
		BoardManifest::new(
			board("virt", BootMethod::QemuDirect),
			userspace(),
			digest,
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("sha256");
	}

	#[beet::test]
	fn flags_unpinned_inputs() {
		let mut sources = sources(BootMethod::QemuDirect);
		sources[0].rev = "0123456789abcdef0123456789abcdef01234567".into();
		BoardManifest::new(
			board("virt", BootMethod::QemuDirect),
			userspace(),
			sources,
		)
		.unwrap()
		.render()
		.xpect_contains(
			"unpinned inputs, pinned before the first build: Kernel",
		);
	}
}
