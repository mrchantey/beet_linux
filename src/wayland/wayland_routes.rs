//! The routes launching, listing, closing and killing Wayland clients, each
//! answering the caller who launched them alone.
use super::*;
use beet::prelude::*;

/// Launch a program that draws its own windows, answering the key its first
/// is shown by.
///
/// It runs in the environment its route is declared beneath, bounded by what
/// that declares:
///
/// ```bsx
/// <Environment name="editor" {HakoniwaEngine}>
/// 	<Route path="editor" {LaunchWaylandClient{command:"foot"}}/>
/// </Environment>
/// ```
#[action]
#[derive(Debug, Clone, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn LaunchWaylandClient(
	/// The program.
	#[field(required)]
	command: SmolStr,
	/// What it is given.
	#[field]
	args: Vec<SmolStr>,
	/// Who may launch one beside the process's own person, as [`OpenedTo`]
	/// reads it, ie `members`.
	#[field]
	open: Option<SmolStr>,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let caller = OpenedTo::parse(open.as_deref())?
		.admit(&cx.caller, &cx.input)
		.await?;
	let process = ChildProcess::new(command).with_args(args);
	WaylandClient::launch(&cx.caller, caller, process)
		.await?
		.xmap(|client| Response::with_json(&client))
}

/// Every Wayland client you launched and its windows, the oldest first.
#[action]
#[derive(Debug, Clone, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn ListWaylandClients(
	/// Who may ask, as [`LaunchWaylandClient::open`].
	#[field]
	open: Option<SmolStr>,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let caller = OpenedTo::parse(open.as_deref())?
		.admit(&cx.caller, &cx.input)
		.await?;
	let clients = cx
		.caller
		.with_state::<WaylandClientQuery, _>(move |_, clients| {
			clients.list(&caller)
		})
		.await?;
	Response::with_json(&clients)
}

/// Ask a window of yours to close, which its program may answer with a
/// question of its own.
#[action]
#[derive(Debug, Clone, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn CloseWaylandWindow(
	/// Who may ask, as [`LaunchWaylandClient::open`].
	#[field]
	open: Option<SmolStr>,
	/// The window's key.
	#[param(path)]
	key: SmolStr,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let caller = OpenedTo::parse(open.as_deref())?
		.admit(&cx.caller, &cx.input)
		.await?;
	let key = Rkey::parse(&key)?;
	cx.caller
		.with_state::<WaylandClientQuery, _>(move |_, mut clients| {
			clients.close(&caller, &key)
		})
		.await??;
	Response::ok().xok()
}

/// Kill a program of yours, whatever its windows hold unsaved.
#[action]
#[derive(Debug, Clone, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn KillWaylandClient(
	/// Who may, as [`LaunchWaylandClient::open`].
	#[field]
	open: Option<SmolStr>,
	/// The client's key.
	#[param(path)]
	key: SmolStr,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let caller = OpenedTo::parse(open.as_deref())?
		.admit(&cx.caller, &cx.input)
		.await?;
	let key = Rkey::parse(&key)?;
	cx.caller
		.with_state::<WaylandClientQuery, _>(move |_, mut clients| {
			clients.kill(&caller, &key)
		})
		.await??;
	Response::ok().xok()
}
