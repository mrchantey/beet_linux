//! [`WaylandLauncher`]: a program with windows of its own that a caller
//! launches, closes and kills over routes.
use super::*;
use beet::prelude::*;

/// A program that draws its own windows, as the routes launching it, each
/// launched its caller's alone. It runs in the environment these are declared
/// beneath, bounded by what that declares.
///
/// ```bsx
/// <Environment name="editor" {HakoniwaEngine}>
/// 	<Route path="editor"><WaylandLauncher command="foot" open="members"/></Route>
/// </Environment>
/// ```
///
/// | Route | Does |
/// | --- | --- |
/// | `editor/launch` | launches one, answering its [`WaylandClientInfo`], whose key its first window is shown by |
/// | `editor/list` | every client the caller launched and its windows, the oldest first |
/// | `editor/close/<key>` | asks a window to close, which its program may answer with a question of its own |
/// | `editor/kill/<key>` | kills a client, whatever its windows hold unsaved |
///
/// A page shows a window with [`WaylandView`], and with `page` naming that
/// page's route `launch` sends its caller there once the first window is open,
/// the key at its end, ending a program that opens none in a minute. One that
/// hands what it was launched for to another of it already running, and exits,
/// sends them to the window that one opens for it, else the last it has. Such a
/// launcher is what a workspace opens in a pane, under its `label`:
///
/// ```bsx
/// <Route path="editor"><WaylandLauncher command="foot" page="/wayland-window"/></Route>
/// <Route path="wayland-window/:key" {ScenePage{document:"WaylandWindow.bsx"}}/>
/// ```
///
/// Who may is refused by default and said as [`Shell`](beet::prelude::Shell)
/// does, by `open`. A caller is told of what they launched alone, by whichever
/// launcher: another's key is a `404`, the same as one that never was.
#[template]
pub fn WaylandLauncher(
	/// The program.
	command: SmolStr,
	/// What it is given.
	#[prop(default)]
	args: Vec<SmolStr>,
	/// Where it starts, its environment's home unless given.
	#[prop(default)]
	cwd: Option<SmolStr>,
	/// Who may launch one beside the process's own person, as [`OpenedTo`]
	/// reads it, ie `members`.
	#[prop(default)]
	open: Option<SmolStr>,
	/// The url `launch` sends its caller to, the key of the first window after
	/// it, in place of answering with it.
	#[prop(default)]
	page: Option<SmolStr>,
	/// What a workspace calls it, its command unless given.
	#[prop(default)]
	label: Option<SmolStr>,
	/// Whether a workspace's menu offers it, rather than a page listing many.
	#[prop(default = true)]
	listed: bool,
) -> Result<impl Bundle> {
	let page = page.map(KeyedPage::new);
	let opener = page.as_ref().map(|page| {
		page.opener(label.unwrap_or_else(|| command.clone()), listed)
	});
	let launcher = LauncherDecl {
		opened_to: OpenedTo::parse(open.as_deref())?,
		command,
		args,
		cwd: cwd.as_deref().map(AbsPath::new).transpose()?,
		page,
	};
	children![
		(
			PathPartial::new("launch"),
			LaunchClient,
			launcher.clone(),
			OnSpawn::insert_option(opener)
		),
		(PathPartial::new("list"), ListClients, launcher.clone()),
		(PathPartial::new("close"), CloseWindow, launcher.clone()),
		(PathPartial::new("kill"), KillClient, launcher),
	]
	.xok()
}

/// On each route of a [`WaylandLauncher`]: what it was declared with.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
struct LauncherDecl {
	opened_to: OpenedTo,
	command: SmolStr,
	args: Vec<SmolStr>,
	cwd: Option<AbsPath>,
	page: Option<KeyedPage>,
}

impl LauncherDecl {
	/// Whoever sends `request` to `route`, as [`OpenedTo::admit`] says.
	async fn admit(route: &AsyncEntity, request: &Request) -> Result<Caller> {
		route
			.get::<Self, _>(|launcher| launcher.opened_to.clone())
			.await?
			.admit(route, request)
			.await
	}

	/// Whoever sends `request` to `route`, and the `key` they name.
	///
	/// # Errors
	/// Errors as [`admit`](Self::admit) does, and with a `400` where `key` is
	/// no key.
	async fn admit_to(
		route: &AsyncEntity,
		request: &Request,
		key: &str,
	) -> Result<(Caller, Rkey)> {
		let caller = Self::admit(route, request).await?;
		let key = Rkey::parse(key)
			.map_err(|err| HttpError::bad_request(err.to_string()))?;
		(caller, key).xok()
	}
}

/// Launch the program, answering the key its first window is shown by or
/// sending you to its page.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
async fn LaunchClient(cx: ActionContext<Request>) -> Result<Response> {
	let caller = LauncherDecl::admit(&cx.caller, &cx.input).await?;
	let LauncherDecl {
		command,
		args,
		cwd,
		page,
		..
	} = cx.caller.get_cloned().await?;
	let process = ChildProcess::new(command).with_args(args);
	let process = match cwd {
		Some(cwd) => process.with_cwd(cwd),
		None => process,
	};
	let client =
		WaylandClient::launch(&cx.caller, caller, process, page.clone())
			.await?;
	match page {
		Some(page) => {
			let window = WaylandClient::until_open(
				cx.caller.world(),
				&client.key,
				WaylandClient::OPENS_WITHIN,
			)
			.await?;
			page.see_other(window)
		}
		None => Response::with_json(&client)?,
	}
	.xmap(CacheHeaders::or_no_store)
	.xok()
}

/// Every Wayland client you launched and its windows, the oldest first.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
async fn ListClients(cx: ActionContext<Request>) -> Result<Response> {
	let caller = LauncherDecl::admit(&cx.caller, &cx.input).await?;
	let clients = cx
		.caller
		.with_state::<WaylandClientQuery, _>(move |_, clients| {
			clients.list(&caller)
		})
		.await?;
	Response::with_json(&clients)?
		.xmap(CacheHeaders::or_no_store)
		.xok()
}

/// Ask a window of yours to close.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
async fn CloseWindow(
	/// What names the window.
	#[param(path)]
	key: SmolStr,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let (caller, key) =
		LauncherDecl::admit_to(&cx.caller, &cx.input, &key).await?;
	cx.caller
		.with_state::<WaylandClientQuery, _>(move |_, mut clients| {
			clients.close_window(&caller, &key)
		})
		.await??;
	Response::ok().xok()
}

/// Kill a program of yours, whatever its windows hold unsaved.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
async fn KillClient(
	/// What names the client.
	#[param(path)]
	key: SmolStr,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let (caller, key) =
		LauncherDecl::admit_to(&cx.caller, &cx.input, &key).await?;
	cx.caller
		.with_state::<WaylandClientQuery, _>(move |_, mut clients| {
			clients.kill_client(&caller, &key)
		})
		.await??;
	Response::ok().xok()
}
