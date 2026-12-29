//! [`DesktopEntries`], the applications of this machine as routes.
use super::*;
use crate::prelude::*;
use beet::prelude::*;

/// Mounts beneath its route a route for each application whoever this process
/// runs as may open, by their desktop entries ([`DesktopEntryDirectories`]), and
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
	/// The directories read, the first deciding, those of whoever this process
	/// runs as unless given ([`DesktopEntryDirectories::of_process`]).
	pub directories: Vec<AbsPath>,
}

/// Beneath a [`DesktopEntries`], the watch on one of its directories.
#[derive(Debug, Clone, PartialEq, Eq, Component)]
struct WatchesEntries(AbsPath);

impl DesktopEntries {
	/// How long a change to its directories is let settle, a package manager
	/// writing the files of one application over a while.
	const SETTLES: Duration = Duration::from_millis(500);

	/// Reads the entries again: a route goes with one that did, one that
	/// changed is mounted anew and any other is left as it is, what it opened
	/// with it.
	pub fn refresh(mut entity: EntityWorldMut) -> Result {
		let Some(declared) = entity.get::<Self>().cloned() else {
			return OK;
		};
		let directories = match declared.directories.is_empty() {
			true => DesktopEntryDirectories::of_process(),
			false => DesktopEntryDirectories::new(declared.directories.clone()),
		};
		let mut entries = directories.read(&DesktopEntryReader::of_process());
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
			// 3. each directory is watched, there or not
			let watched = world
				.query::<(&WatchesEntries, &ChildOf)>()
				.iter(world)
				.filter(|(_, parent)| parent.parent() == id)
				.map(|(watch, _)| watch.0.clone())
				.collect::<Vec<_>>();
			for directory in directories
				.iter()
				.filter(|directory| !watched.contains(directory))
			{
				world.spawn(Self::watch(id, directory.clone()));
			}
			OK
		})
	}

	/// The watch on `directory` for `entries`, which reads them again.
	fn watch(entries: Entity, directory: AbsPath) -> impl Bundle {
		(
			ChildOf(entries),
			WatchesEntries(directory.clone()),
			OnSpawn::observe(move |_: On<DirEvent>, mut commands: Commands| {
				commands.entity(entries).queue(Self::refresh);
			}),
			FsWatcher::new(directory)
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
