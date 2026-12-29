//! A desktop's entry booted on a surface of pixels in memory, two of them to
//! the css px, a scripted program in place of each it opens.
use super::*;
use crate::applications::*;

const ENTRY: &str = "main.bsx";
/// In css px.
const SIZE: UVec2 = UVec2::new(900, 360);

/// The entry of `directory` booted, in memory alone, `documents` what its store
/// holds and `replaced` what it says otherwise.
pub async fn boot<T: AsRef<str>>(
	directory: FwdPath,
	documents: &[&str],
	replaced: &[(&str, T)],
) -> PixelHost {
	let store = ExampleStore::seeded("..", documents)
		.await
		.with_subfolder(directory)
		.xmap(BlobStore::new);
	let entry = FwdPath::new(ENTRY).unwrap();
	let mut text =
		String::from_utf8(store.get(&entry).await.unwrap().to_vec()).unwrap();
	for (declared, replaced) in replaced {
		text.matches(declared).count().xpect_eq(1);
		text = text.replace(declared, replaced.as_ref());
	}
	store.insert(&entry, text).await.unwrap();
	PixelHost::boot_with(store, ENTRY, SIZE, linux_plugin).await
}

/// What this repo's binary adds to beet's own, its server up.
fn linux_plugin(app: &mut App) {
	app.install_types::<ApplicationsPlugin>()
		.register_type::<Environment>()
		.register_type::<TestEngine>();
	let world = app.world_mut();
	world.spawn(crate_registration!().with_skip_prefix());
	world
		.spawn(WaylandServer::default())
		.run_async_local(async |server| {
			server.call::<Request, Response>(Request::get("/")).await?;
			OK
		});
}

/// Opens a program by the control `text`, once its window is the size of its
/// pane.
pub async fn open_scripted(host: &mut PixelHost, text: &str) -> TestClient {
	host.click_text(text).await;
	let client = poll(host, "the program starts", |host| {
		host.app
			.world_mut()
			.query::<&TestEngine>()
			.iter(host.app.world())
			.find_map(TestEngine::take_client)
	})
	.await;
	hear(host, &client, |heard| {
		matches!(heard, Heard::Configured { size, is_active: true } if size.y > 100)
	})
	.await;
	client
}

/// Steps `host` until `func` answers.
pub async fn poll<Out>(
	host: &mut PixelHost,
	waiting: &str,
	mut func: impl FnMut(&mut PixelHost) -> Option<Out>,
) -> Out {
	let started = Instant::now();
	loop {
		if let Some(out) = func(host) {
			return out;
		}
		if started.elapsed() > Duration::from_secs(10) {
			panic!("never came to pass: {waiting}, frame:\n{}", host.frame());
		}
		AsyncRunner::step(&mut host.app).await;
	}
}

/// All `client` hears until something `is_last`.
pub async fn hear(
	host: &mut PixelHost,
	client: &TestClient,
	is_last: impl Fn(&Heard) -> bool,
) -> Vec<Heard> {
	let mut all = Vec::new();
	poll(host, "the client hears", |_| {
		client.hear_until(&mut all, &is_last).then_some(())
	})
	.await;
	all
}

/// Tells `client` to do `order`, returning all it heard until it had.
pub async fn order(
	host: &mut PixelHost,
	client: &TestClient,
	order: Order,
) -> Vec<Heard> {
	client.order(order);
	hear(host, client, |heard| heard == &Heard::Done).await
}
