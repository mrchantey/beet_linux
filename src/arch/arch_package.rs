use crate::prelude::*;
use beet::prelude::*;

/// A Pacman package, its folder under `arch/`, authored once in
/// `arch/arch.bsx` around its verbs, which resolve it by ancestry. Its one
/// [`BuildContainer`] child is what it builds and is proved in, whose
/// snapshot is a day of archive.archlinux.org.
///
/// ```bsx
/// <ArchPackage name="beet-bin">
/// 	<BuildContainer image="docker.io/archlinux/archlinux" digest="sha256:613150716391086bf7646b7d88e1db59ce11b4f608cb9f78c5b0ea1a77431181" snapshot="20261225T000000Z"/>
/// 	<slot/>
/// </ArchPackage>
/// ```
#[derive(Debug, Clone, PartialEq, Component, Reflect)]
#[reflect(Component)]
pub struct ArchPackage {
	/// The package's name and its folder's, ie `beet-bin`.
	pub name: SmolStr,
}

impl ArchPackage {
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
		let [container] = containers.as_slice() else {
			bevybail!(
				"package `{}` declares {} build containers, expected one",
				package.name,
				containers.len()
			);
		};
		ImageRun::with_env(
			ImageScript::ArchPackage,
			[verb.into(), package.name].into_iter().chain(args),
			Self::env(container)?,
		)
		.xok()
	}

	/// The environment `arch/package.sh` reads: the base image, and the day
	/// its packages are archived under, ie `2026/12/25`.
	fn env(container: &BuildContainer) -> Result<Vec<(SmolStr, SmolStr)>> {
		container.validate()?;
		let day = &container.snapshot;
		vec![
			("ARCH_BASE".into(), container.base().into()),
			(
				"ARCH_DAY".into(),
				format!("{}/{}/{}", &day[..4], &day[4..6], &day[6..8]).into(),
			),
		]
		.xok()
	}
}

/// Moves the package to a night's released beet: fetches it, writes its
/// version and checksums into the `PKGBUILD` for review, and refuses a night
/// that released nothing.
#[action(exchange)]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
pub async fn PinArchPackage(
	/// The night whose release the package wraps, ie `2026-12-27`.
	#[param]
	night: String,
	/// Print the command and its pinned environment without running it.
	#[param]
	dry_run: bool,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	ArchPackage::run(&cx.caller, "pin", [night.into()])
		.await?
		.dispatch(dry_run)
		.await
}

/// Builds the package as pinned into `out/arch/packages`, rootless in its
/// pinned container, keeping each night built for a rollback.
#[action(exchange)]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
pub async fn BuildArchPackage(
	/// Print the command and its pinned environment without running it.
	#[param]
	dry_run: bool,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	ArchPackage::run(&cx.caller, "build", [])
		.await?
		.dispatch(dry_run)
		.await
}

/// Proves the two newest packages built in a disposable Arch guest: install,
/// upgrade, rollback and removal, each refusal between them, and the page
/// opening in its terminal, with the machine's own files and its user's
/// compared after each.
#[action(exchange)]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
pub async fn TestArchPackage(
	/// A beet built on this machine, to stand for two nights in place of the
	/// packages built, ie `../beet/target/release/beet`.
	#[param]
	beet: Option<String>,
	/// Print the command and its pinned environment without running it.
	#[param]
	dry_run: bool,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	ArchPackage::run(&cx.caller, "test", beet.map(SmolStr::from))
		.await?
		.dispatch(dry_run)
		.await
}

/// Proves a page on a disposable Arch guest's own screen, shown by a virtual
/// gpu that is a program on this machine: refused, worked by keyboard and
/// pointer, left for another terminal and returned to, ended and run again.
/// What each case showed is kept as a picture under `out/arch/logs`.
#[action(exchange)]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
pub async fn TestArchScreen(
	/// A beet-linux built on this machine with the `gpu_screen` feature, ie
	/// `target/release/beet-linux`.
	#[param]
	beet: String,
	/// Print the command and its pinned environment without running it.
	#[param]
	dry_run: bool,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	ArchPackage::run(&cx.caller, "screen", [beet.into()])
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
		let env = ArchPackage::env(&container("20261225T000000Z")).unwrap();
		env[1]
			.clone()
			.xpect_eq(("ARCH_DAY".into(), "2026/12/25".into()));
		ArchPackage::env(&container("2026-12-25")).xpect_err();
	}
}
