use crate::prelude::*;
use beet::prelude::*;

/// A Pacman package, its folder under `arch/`, authored in
/// `arch/arch.bsx` around its verbs, which resolve it by ancestry. Its one
/// [`BuildContainer`] child is what it builds and is proved in, whose
/// snapshot is a day of archive.archlinux.org.
///
/// ```bsx
/// <PacmanPackage name="beet-bin">
/// 	<BuildContainer image="docker.io/archlinux/archlinux" digest="sha256:613150716391086bf7646b7d88e1db59ce11b4f608cb9f78c5b0ea1a77431181" snapshot="20261225T000000Z"/>
/// 	<slot/>
/// </PacmanPackage>
/// ```
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct PacmanPackage {
	/// The package's name and its folder's, ie `beet-bin`, which
	/// `arch/package.sh` refuses to go without.
	pub name: SmolStr,
}

impl PacmanPackage {
	/// The run of `verb` for the package `entity` is authored under, refusing
	/// no container or several.
	async fn run(
		entity: &AsyncEntity,
		verb: &str,
		args: impl IntoIterator<Item = SmolStr>,
	) -> Result<ImageRun> {
		let (package, containers) = entity
			.with_state::<(
				AncestorQuery<&Self>,
				Query<&Children>,
				Query<&BuildContainer>,
			), _>(|entity, (packages, children, containers)| -> Result<_> {
				let package = packages.get(entity)?.clone();
				let containers = children
					.get(packages.get_entity(entity)?)
					.into_iter()
					.flatten()
					.filter_map(|child| containers.get(*child).ok())
					.cloned()
					.collect::<Vec<_>>();
				(package, containers).xok()
			})
			.await??;
		let container = BuildContainer::required(
			&format!("package `{}`", package.name),
			containers,
		)?;
		ImageRun::with_env(
			ImageScript::PacmanPackage,
			[verb.into(), package.name].into_iter().chain(args),
			Self::env(&container),
		)
		.xok()
	}

	/// The environment `arch/package.sh` reads: the base image, and the day
	/// its packages are archived under, ie `2026/12/25`.
	fn env(container: &BuildContainer) -> Vec<(SmolStr, SmolStr)> {
		let day = &container.snapshot;
		vec![
			("ARCH_BASE".into(), container.base().into()),
			(
				"ARCH_DAY".into(),
				format!("{}/{}/{}", &day[..4], &day[4..6], &day[6..8]).into(),
			),
		]
	}
}

/// Moves the package to a night's release of its runtime: fetches that and the
/// sources of the night, writes Beet's version, the night and each checksum
/// into the `PKGBUILD` for review, and refuses a night that released nothing.
#[action(exchange)]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
pub async fn PinPacmanPackage(
	/// The night whose release the package wraps, ie `2026-12-27`.
	#[param]
	night: String,
	/// Print the command and its pinned environment without running it.
	#[param]
	dry_run: bool,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	PacmanPackage::run(&cx.caller, "pin", [night.into()])
		.await?
		.dispatch(dry_run)
		.await
}

/// Builds the package as pinned into `out/arch/packages`, rootless in its
/// pinned container, keeping each night built for a rollback.
#[action(exchange)]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
pub async fn BuildPacmanPackage(
	/// Print the command and its pinned environment without running it.
	#[param]
	dry_run: bool,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	PacmanPackage::run(&cx.caller, "build", [])
		.await?
		.dispatch(dry_run)
		.await
}

/// Proves the two newest packages built in a disposable Arch guest: installed,
/// upgraded, removed and used between, as each package is, with the machine's
/// own files and its user's compared.
#[action(exchange)]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
pub async fn TestPacmanPackage(
	/// The runtime the package holds, built on this machine to stand for two
	/// nights in place of the packages built, ie
	/// `../beet/target/release/beet`.
	#[param]
	runtime: Option<String>,
	/// Print the command and its pinned environment without running it.
	#[param]
	dry_run: bool,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	PacmanPackage::run(&cx.caller, "test", runtime.map(SmolStr::from))
		.await?
		.dispatch(dry_run)
		.await
}

/// Proves a page on a disposable Arch guest's own screen, shown by a
/// software gpu: refused, worked by keyboard and
/// pointer, left for another terminal and returned to, ended and run again.
/// What each case showed is kept as a picture under `out/arch/logs`.
#[action(exchange)]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
pub async fn TestArchScreen(
	/// A beet-linux built on this machine with the `gpu_screen` feature, ie
	/// `target/release/beet-linux`.
	#[param]
	runtime: String,
	/// Print the command and its pinned environment without running it.
	#[param]
	dry_run: bool,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	PacmanPackage::run(&cx.caller, "screen", [runtime.into()])
		.await?
		.dispatch(dry_run)
		.await
}

#[cfg(test)]
mod test {
	use super::*;

	fn container(snapshot: &str) -> BuildContainer {
		BuildContainer {
			image: "docker.io/archlinux/archlinux".into(),
			digest: format!("sha256:{}", "a".repeat(64)).into(),
			snapshot: snapshot.into(),
		}
	}

	#[beet::test]
	fn the_snapshot_is_a_day_of_the_archive() {
		PacmanPackage::env(&container("20261225T000000Z"))[1]
			.clone()
			.xpect_eq(("ARCH_DAY".into(), "2026/12/25".into()));
	}

	#[beet::test]
	fn a_container_is_one_and_pinned() {
		let pinned = || container("20261225T000000Z");
		for (containers, fault) in [
			(vec![], "0 build containers"),
			(vec![pinned(), pinned()], "2 build containers"),
			(vec![container("2026-12-25")], "not a timestamp"),
		] {
			BuildContainer::required("package `beet-bin`", containers)
				.unwrap_err()
				.to_string()
				.xpect_contains(fault);
		}
	}

	/// Each package `main.bsx` declares is the one declaration, given a name.
	#[beet::test]
	async fn one_declaration_is_every_package() {
		let source = BlobStore::new(FsStore::new(
			AbsPath::new(env!("CARGO_MANIFEST_DIR")).unwrap(),
		));
		for name in ["beet-bin", "beet-desktop-bin"] {
			let mut app = App::new();
			app.add_plugins((
				AsyncPlugin,
				RecordPlugin,
				SceneStorePlugin,
				crate::plugin::LinuxPlugin,
			));
			let world = app.world_mut();
			let entry = BlobStore::temp();
			for (path, text) in [
				(
					"main.bsx",
					format!(
						r#"<Instance document="arch.bsx" props={{package:"{name}"}}><Entity/></Instance>"#
					),
				),
				(
					"arch.bsx",
					source
						.get(&fwd_path!("arch/arch.bsx"))
						.await
						.unwrap()
						.to_vec()
						.xmap(String::from_utf8)
						.unwrap(),
				),
			] {
				entry
					.insert(&FwdPath::new(path).unwrap(), text)
					.await
					.unwrap();
			}
			let root = world.spawn_empty().id();
			world
				.run_async_local_then(async move |world| {
					LinkedPackage::compile(
						&world,
						&entry,
						&fwd_path!("main.bsx"),
						BlobCache::new(BlobStore::temp()),
					)
					.await?
					.build_entry(&world, root)
					.await
				})
				.await
				.unwrap();
			AsyncRunner::settle_async_tasks(world).await;
			world.update_local();
			world
				.query::<&PacmanPackage>()
				.single(world)
				.unwrap()
				.name
				.as_str()
				.xpect_eq(name);
		}
	}
}
