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
	/// Who may launch one beside the process's own person, as [`OpenedTo`]
	/// reads it, ie `members`.
	#[prop(default)]
	open: Option<SmolStr>,
) -> Result<impl Bundle> {
	let launcher = LauncherDecl {
		opened_to: OpenedTo::parse(open.as_deref())?,
		command,
		args,
	};
	children![
		(PathPartial::new("launch"), LaunchClient, launcher.clone()),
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

/// Launch the program, answering the key its first window is shown by.
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
async fn LaunchClient(cx: ActionContext<Request>) -> Result<Response> {
	let caller = LauncherDecl::admit(&cx.caller, &cx.input).await?;
	let LauncherDecl { command, args, .. } = cx.caller.get_cloned().await?;
	let process = ChildProcess::new(command).with_args(args);
	let client = WaylandClient::launch(&cx.caller, caller, process).await?;
	Response::with_json(&client)?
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
