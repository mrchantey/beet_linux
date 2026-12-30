use crate::prelude::*;
use beet::prelude::*;

/// A page on this machine's own screen: a facet on its entity's [`RunningSet`]
/// whose `--server=screen` boots the router's pages there, the bare machine's
/// twin of `TuiServer` and `WindowServer`.
///
/// Its entity is the [`Seat`] the page is shown on. Its surface is a page
/// painted in pixels, the size and scale of the screen, worked by the seat's
/// keyboard and pointer, its theme its `SessionTheme` as a terminal's is. It holds
/// the seat until it is shut down or its process ends, however it ends.
///
/// Registered in every build so an entry keeps its shape wherever it loads, it
/// refuses to boot in one without the `display` feature.
///
/// ```sh
/// beet-linux --server=screen --color-scheme=dark
/// ```
///
/// A gpu or the cpu shows it, as `--screen-driver` says ([`ScreenDriver`]).
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Default, Component)]
#[require(Seat)]
#[component(on_add = hook_ext::component_hook(ScreenServer::add_facet))]
pub struct ScreenServer {
	/// Whether a launch naming no server boots this one, `false` by default
	/// since a desktop's login session already holds its seat. An image whose screen
	/// is its page's sets it.
	pub default_boot: bool,
	/// The connector of the screen it shows on, ie `HDMI-A-1`, the first with a
	/// screen where empty.
	pub connector: SmolStr,
}

impl ScreenServer {
	/// The facet name a launch selects this server by.
	pub const LABEL: &'static str = "screen";

	fn add_facet(&self) -> impl FnOnce(&mut EntityCommands) + use<> {
		let declared = self.clone();
		move |entity: &mut EntityCommands| {
			cfg_if! {
				if #[cfg(all(feature = "display", target_os = "linux"))] {
					LocalSurface::add_server(
						entity,
						Self::LABEL,
						declared.default_boot,
						move |world, server, request| {
							Self::spawn_surface(
								world, server, request, &declared.connector,
							)
						},
					);
				} else {
					RunningSet::<Request, Response>::add(
						entity,
						Self::LABEL,
						move |request: &Request| {
							ServerFilter::selects(
								request.params(),
								Self::LABEL,
								declared.default_boot,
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
	fn spawn_surface(
		world: &mut World,
		server: Entity,
		request: &RequestParts,
		connector: &str,
	) -> Result<Entity> {
		world
			.spawn((
				PageHost::bundle(Screen::buffer()),
				Screen::named(connector),
				ScreenDriver::of_request(request)?,
				SeatRef(server),
			))
			.id()
			.xok()
	}
}

#[cfg(all(test, feature = "display", target_os = "linux"))]
mod test {
	use beet::exports::bevy::input::keyboard::Key;
	use beet::prelude::*;

	/// The screen image's page counts a press in the package's record, by the
	/// pointer and by the keyboard.
	#[beet::test(timeout_ms = 120_000)]
	async fn an_images_page_counts() {
		let store = ExampleStore::disk("images/packages/screen");
		let mut host = PixelHost::boot(
			BlobStore::new(store),
			"main.bsx",
			UVec2::new(1920, 1080),
		)
		.await;
		host.wait_for("Presses 0").await;
		host.click_text("Count").await;
		host.wait_for("Presses 1").await;
		// the click left it focused
		host.press(Key::Enter).await;
		host.wait_for("Presses 2").await;
		host.close().await;
	}
}
