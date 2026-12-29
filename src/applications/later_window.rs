//! [`LaterWindow`], what a program opens past its first window, ie a dialog
//! or a browser's next window.
use crate::prelude::*;
use beet::prelude::*;

/// On a [`WaylandWindow`] its program opened after its first, once a pane was
/// asked for it, by the launch that waited for it or else here.
///
/// The pane opens in the workspace of whoever launched the program, beside its
/// first window's or in the place of that one where it has gone, and closes as
/// the window does.
#[derive(Debug, Default, Clone, Copy, Component)]
pub(super) struct LaterWindow;

impl LaterWindow {
	/// System: asks for a pane showing each window that is due one, those
	/// opened while no workspace is on screen as soon as one is.
	pub(super) fn open(
		windows: Populated<
			(Entity, &WaylandWindow, &Subject, &ChildOf),
			(With<WaylandWindow>, Without<Self>),
		>,
		clients: Query<(&WaylandClient, &Children)>,
		subjects: Query<&Subject>,
		workspaces: Query<Entity, With<Panes>>,
		panes: PaneQuery,
		leases: LeaseQuery,
		mut commands: Commands,
	) {
		for (window, named, subject, parent) in windows.iter() {
			let Ok((client, children)) = clients.get(parent.parent()) else {
				continue;
			};
			let Some(page) =
				client.page().filter(|_| &subject.key != client.key())
			else {
				continue;
			};
			let Some(workspace) = workspaces.iter().find(|workspace| {
				leases.caller(*workspace).is_owner(client.owner())
			}) else {
				continue;
			};
			// the page of its first window, and the pane that has shown it
			let first = panes.panes(workspace).find_map(|(entity, pane)| {
				pane.history
					.entries
					.iter()
					.find(|entry| entry.shows(client.key()))
					.map(|entry| (entity, pane, entry))
			});
			let has_first = children
				.iter()
				.filter_map(|window| subjects.get(window).ok())
				.any(|subject| &subject.key == client.key());
			commands.entity(window).try_insert(Self);
			if client.is_awaited(&subject.key) {
				continue;
			}
			commands.trigger(OpenPane {
				entity: workspace,
				route: page.url(&subject.key).into(),
				// as its first is called, else in its own words
				title: first
					.map(|(_, _, entry)| entry.title.clone())
					.or(Some(named.title.clone())),
				opener: first.and_then(|(_, _, entry)| entry.opener.clone()),
				// one its user has gone on from is left where it is
				place: first
					.filter(|(_, pane, entry)| {
						!has_first && pane.history.current() == Some(*entry)
					})
					.map(|(pane, ..)| OpenPlace::Instead(pane))
					.unwrap_or_default(),
			});
		}
	}

	/// Observer: the pane of a window that has gone closes after it, its
	/// program having others.
	pub(super) fn close(
		ev: On<Remove<WaylandWindow>>,
		windows: Query<&SubjectRefs, With<Self>>,
		panes: PaneQuery,
		mut commands: Commands,
	) {
		for pane in windows
			.get(ev.event_target())
			.into_iter()
			.flat_map(|views| views.iter())
			.filter_map(|view| panes.pane_of(view))
		{
			commands.trigger(ArrangePane {
				entity: pane,
				op: PaneOp::Close,
			});
		}
	}
}
