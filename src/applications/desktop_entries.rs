//! [`DesktopEntries`], the applications of this machine as routes.
use super::*;
use crate::prelude::*;
use beet::prelude::*;

/// Mounts beneath its route a route for each application whoever this process
/// runs as may open, by their desktop entries ([`DesktopEntryFolders`]), and
/// again as those change.
///
/// ```bsx
/// <Route path="application">
/// 	<DesktopEntries page="/wayland-window" terminal_page="/terminal"/>
/// </Route>
/// ```
///
/// One with windows of its own is a [`WaylandLauncher`] and one worked in a
/// terminal a [`Shell`], each at the entry's id, so both answer the person of
/// the process alone and run in the environment this is declared beneath. None
/// is on a workspace's own menu, being many: an [`ApplicationList`] offers them.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_add = hook_ext::entity_hook(|entity| {
	entity.queue(DesktopEntries::refresh);
}))]
pub struct DesktopEntries {
	/// The url of the page showing a window by its key, which comes after it.
	pub page: SmolStr,
	/// The url of the page showing a terminal by its key, which comes after
	/// it.
	pub terminal_page: SmolStr,
	/// What keeps an application worked in a terminal running.
	pub held: ShellHeld,
	/// The folders read, the first deciding, those of whoever this process
	/// runs as unless given ([`DesktopEntryFolders::of_process`]).
	pub folders: Vec<AbsPath>,
}

/// The watch on one folder of a [`DesktopEntries`].
#[derive(Debug, Clone, PartialEq, Eq, Component)]
struct WatchesEntries(AbsPath);

impl DesktopEntries {
	/// How long a change to its folders is let settle, a package manager
	/// writing the files of one application over a while.
	const SETTLES: Duration = Duration::from_millis(500);

	/// Reads the entries again: a route goes with one that did, one that
	/// changed is mounted anew and any other is left as it is, what it opened
	/// with it.
	pub fn refresh(mut entity: EntityWorldMut) -> Result {
		let Some(declared) = entity.get::<Self>().cloned() else {
			return OK;
		};
		let folders = match declared.folders.is_empty() {
			true => DesktopEntryFolders::of_process(),
			false => DesktopEntryFolders::new(
				declared.folders.iter().cloned().map(Into::into),
			),
		};
		let mut entries = folders.read(&DesktopEntryReader::of_process());
		let id = entity.id();
		entity.world_scope(|world| {
			// 1. those there are still are left, and the rest go
			let mounted = world
				.query::<(Entity, &DesktopEntry, &ChildOf)>()
				.iter(world)
				.filter(|(.., parent)| parent.parent() == id)
				.map(|(entity, entry, _)| (entity, entry.clone()))
				.collect::<Vec<_>>();
			for (entity, entry) in mounted {
				let count = entries.len();
				entries.retain(|other| *other != entry);
				if entries.len() == count {
					world.entity_mut(entity).despawn();
				}
			}
			// 2. those there were not are mounted, in one batch
			WorldBatch::scoped(world, |world| {
				entries
					.into_iter()
					.try_for_each(|entry| declared.mount(world, id, entry))
			})?;
			// 3. a folder made since is watched
			let watched = world
				.query::<(&WatchesEntries, &ChildOf)>()
				.iter(world)
				.filter(|(_, parent)| parent.parent() == id)
				.map(|(watch, _)| watch.0.clone())
				.collect::<Vec<_>>();
			for folder in folders.existing() {
				let folder = AbsPath::new(folder)?;
				if !watched.contains(&folder) {
					world.spawn(Self::watch(id, folder));
				}
			}
			OK
		})
	}

	/// The watch on `folder` for `entries`, which reads them again.
	fn watch(entries: Entity, folder: AbsPath) -> impl Bundle {
		(
			ChildOf(entries),
			WatchesEntries(folder.clone()),
			OnSpawn::observe(move |_: On<DirEvent>, mut commands: Commands| {
				commands.entity(entries).queue(Self::refresh);
			}),
			FsWatcher::new(folder)
				.with_filter(GlobFilter::default().with_include("*.desktop"))
				.with_debounce(Self::SETTLES),
		)
	}

	/// Mounts the route opening `entry` beneath `entries`.
	fn mount(
		&self,
		world: &mut World,
		entries: Entity,
		entry: DesktopEntry,
	) -> Result {
		let DesktopEntry {
			id,
			name,
			command,
			args,
			cwd,
			terminal,
		} = entry.clone();
		// what a path is made of, whatever its file is called
		let path = id
			.chars()
			.map(
				|ch| match ch.is_ascii_alphanumeric() || "-_.".contains(ch) {
					true => ch,
					false => '_',
				},
			)
			.collect::<String>();
		let route = (ChildOf(entries), entry, PathPartial::new(path));
		match terminal {
			true => {
				let (page, held) = (self.terminal_page.clone(), self.held);
				world.spawn_template(Snippet::from_bundle((route, rsx! {
					<Shell
						command=command
						args=args
						cwd=cwd
						page=page
						label=name
						listed=false
						held=held
					/>
				})))
			}
			false => {
				let page = self.page.clone();
				world.spawn_template(Snippet::from_bundle((route, rsx! {
					<WaylandLauncher
						command=command
						args=args
						cwd=cwd
						page=page
						label=name
						listed=false
					/>
				})))
			}
		}?;
		OK
	}
}
