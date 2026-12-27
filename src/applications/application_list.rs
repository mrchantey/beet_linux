//! [`ApplicationList`], what a person may open of what they have installed.
use super::*;
use beet::prelude::*;

/// The applications a [`DesktopEntries`] of its page's router mounts, a control
/// for each by name, opening it in the place of the pane this is in. It follows
/// them as they are installed and removed, and has them read as it is shown,
/// which finds a folder of them made since.
///
/// ```bsx
/// <ApplicationList aria-label="Applications"/>
/// ```
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default, ElementAttributes)]
#[require(Element = Element::new("nav"), DrawnApplications)]
#[component(on_add = hook_ext::entity_hook(|entity| {
	entity.commands().queue(ApplicationList::refresh);
}))]
pub struct ApplicationList;

impl ElementAttributes for ApplicationList {
	const ATTRIBUTES: &'static [&'static str] = &["class", "id", "aria-label"];
}

/// What an [`ApplicationList`] last drew, the route and the name of each.
#[derive(Debug, Default, Clone, PartialEq, Component)]
pub(super) struct DrawnApplications(Vec<(SmolStr, SmolStr)>);

impl ApplicationList {
	/// Reads the entries of each [`DesktopEntries`] again.
	fn refresh(world: &mut World) -> Result {
		let entries = world
			.query_filtered::<Entity, With<DesktopEntries>>()
			.iter(world)
			.collect::<Vec<_>>();
		entries.into_iter().try_for_each(|entries| {
			DesktopEntries::refresh(world.entity_mut(entries))
		})
	}

	/// System: draws a control for each application where they are not those
	/// last drawn.
	pub(super) fn draw(
		mut lists: Query<(Entity, &mut DrawnApplications), With<Self>>,
		trees: AncestorQuery<&'static RouteTree>,
		openers: Query<(), With<PaneOpener>>,
		entries: Query<&DesktopEntry>,
		parents: Query<&ChildOf>,
		mut commands: Commands,
	) {
		for (list, mut drawn) in lists.iter_mut() {
			let Ok(tree) = trees.get(list) else {
				continue;
			};
			let mut found = tree
				.flatten_nodes()
				.into_iter()
				.filter(|node| openers.contains(node.entity))
				.filter_map(|node| {
					let entry = parents
						.iter_ancestors(node.entity)
						.find_map(|entity| entries.get(entity).ok())?;
					let route = node.path.annotated_path();
					(SmolStr::from(route.as_str()), entry.name.clone()).xsome()
				})
				.collect::<Vec<_>>();
			found.sort_by_cached_key(|(route, name)| {
				(name.to_lowercase(), route.clone())
			});
			if !drawn.set_if_neq(DrawnApplications(found)) {
				continue;
			}
			commands.entity(list).despawn_children();
			for (route, name) in drawn.0.iter().cloned() {
				commands.spawn_template(Snippet::from_bundle((
					ChildOf(list),
					rsx! {
						<Button variant={ButtonVariant::Text}
							{OpenPaneControl { route, in_place: true }}>
							{name}
						</Button>
					},
				)));
			}
		}
	}
}
