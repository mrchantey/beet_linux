use crate::prelude::*;
use beet::prelude::*;

/// A page on this machine's own screen: a facet on its entity's [`RunningSet`]
/// whose `--server=screen` boots the router's pages there, the bare machine's
/// twin of `TuiServer` and `WindowServer`.
///
/// Its entity is the [`Seat`] the page is shown on. Its surface is a page
/// painted in pixels, the size and scale of the screen, worked by the seat's
/// keyboard and pointer, its theme the session's as a terminal's is. It holds
/// the seat until it is shut down or its process ends, however it ends.
///
/// Registered in every build so an entry keeps its shape wherever it loads, it
/// refuses to boot in one without the `display` feature.
///
/// ```sh
/// beet-linux --server=screen --color-scheme=dark
/// ```
///
/// A gpu or the cpu shows it, as `--screen-output` says ([`ScreenOutput`]).
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Default, Component)]
#[require(Seat)]
#[component(on_add = hook_ext::component_hook(ScreenServer::add_facet))]
pub struct ScreenServer {
	/// Whether a launch naming no server boots this one, `false` by default
	/// since a desktop's session already holds its seat. An image whose screen
	/// is its page's sets it.
	pub default_boot: bool,
}

impl ScreenServer {
	/// The facet name a launch selects this server by.
	pub const LABEL: &'static str = "screen";

	fn add_facet(&self) -> impl FnOnce(&mut EntityCommands) + use<> {
		let default_boot = self.default_boot;
		move |entity: &mut EntityCommands| {
			cfg_if! {
				if #[cfg(all(feature = "display", target_os = "linux"))] {
					LocalSurface::add_server(
						entity,
						Self::LABEL,
						default_boot,
						Self::spawn_surface,
					);
				} else {
					RunningSet::<Request, Response>::add(
						entity,
						Self::LABEL,
						move |request: &Request| {
							ServerFilter::selects(
								request.params(),
								Self::LABEL,
								default_boot,
							)
						},
						|_entity, _request, _shutdown| {
							Box::pin(async {
								bevybail!(
									"`--server=screen` shows a page on this \
									 machine's screen, which this runtime \
									 cannot: build it for linux with the \
									 `display` feature"
								)
							})
						},
					);
				}
			}
		}
	}

	/// The page's surface, sized to the screen as that opens.
	#[cfg(all(feature = "display", target_os = "linux"))]
	fn spawn_surface(world: &mut World, server: Entity) -> Result<Entity> {
		world
			.spawn((
				PageHost::bundle(Screen::buffer()),
				Screen::default(),
				ScreenOutput::of_launch()?,
				SeatRef(server),
			))
			.id()
			.xok()
	}
}
