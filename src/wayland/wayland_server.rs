//! [`WaylandServer`], what serves Wayland clients.
use beet::prelude::*;

/// Serves the clients launched on it ([`WaylandClient::launch`]), booting as
/// every server does: one facet on its entity's
/// [`RunningSet`](beet::prelude::RunningSet), started when `--server` selects
/// `wayland` and ending each of its clients as it stops.
///
/// ```bsx
/// <WaylandServer keyboard_layout="us"/>
/// ```
///
/// Each client is given a socket of its own, in a directory only this user
/// enters and the client's environment shares, so whatever connects is that
/// client, and it finds no other's. Such a server serves nobody but the user of
/// the process ([`SoleUser`]).
#[derive(Debug, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_add = hook_ext::component_hook(WaylandServer::add_facet))]
pub struct WaylandServer {
	/// The keyboard layout its clients read keys by, as xkb names it, ie `us`
	/// or `de`. A user types what their own layout says where this one has the
	/// character, so it bounds what they can type and never moves a key.
	pub keyboard_layout: SmolStr,
	/// Whether a bare `beet` (no `--server`) boots it.
	pub default_boot: bool,
}

/// On a [`WaylandServer`] while it takes clients.
#[derive(Component)]
pub(super) struct ServesWayland;

/// The clients of a [`WaylandServer`], despawned with it.
#[derive(Debug, Default, Clone, Deref, Component, Reflect)]
#[reflect(Component)]
#[relationship_target(relationship = WaylandClientOf, linked_spawn)]
pub struct WaylandClients(Vec<Entity>);

/// The [`WaylandServer`] a [`WaylandClient`] is served by.
#[derive(Debug, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Relationship)]
#[relationship(relationship_target = WaylandClients)]
pub struct WaylandClientOf(#[entities] pub Entity);

impl Default for WaylandServer {
	fn default() -> Self {
		Self {
			keyboard_layout: "us".into(),
			default_boot: true,
		}
	}
}

impl WaylandServer {
	/// What `--server` names it.
	pub const NAME: &'static str = "wayland";

	/// This server's [`RunningSet`](beet::prelude::RunningSet) facet.
	fn add_facet(&self) -> impl FnOnce(&mut EntityCommands) + use<> {
		let default_boot = self.default_boot;
		move |entity: &mut EntityCommands| {
			// what connects is a program its own user launched
			OperatorServers::declare(entity, Self::NAME);
			RunningSet::<Request, Response>::add(
				entity,
				Self::NAME,
				move |request: &Request| {
					ServerFilter::selects(
						request.params(),
						Self::NAME,
						default_boot,
					)
				},
				|entity, _request, shutdown| {
					Box::pin(Self::serve(entity, shutdown))
				},
			);
		}
	}

	/// Takes clients until `shutdown`, then ends each.
	async fn serve(entity: AsyncEntity, shutdown: OnceValueRx<()>) -> Result {
		entity.insert(ServesWayland).await?;
		AsyncSpawner::idle(shutdown.wait()).await;
		entity
			.with(|mut entity| {
				entity
					.remove::<ServesWayland>()
					.despawn_related::<WaylandClients>();
			})
			.await
			.ok();
		OK
	}
}
