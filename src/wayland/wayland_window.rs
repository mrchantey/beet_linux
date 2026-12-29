//! [`WaylandWindow`], a client's window as a [`Subject`], and the systems
//! passing between it and its client.
use super::*;
use beet::exports::bevy::math::IVec2;
use beet::exports::bevy::math::UVec2;
use beet::prelude::*;

/// A top level window of a [`WaylandClient`], a child of it and the
/// [`Subject`] a [`WaylandView`] shows.
///
/// Its [`PixelFrame`] is what its client last committed, popups and all, cut
/// to what the client calls the window. The box of the view holding its lease
/// is the size it is told to be, and it has the client's keyboard while that
/// view has [`Focus`].
#[derive(Debug, Default, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct WaylandWindow {
	/// What it calls itself, ie the file it has open. Its client's words,
	/// which may say anything.
	pub title: SmolStr,
	/// The program it says it is of, ie `org.example.Editor`.
	pub app_id: SmolStr,
}

/// A menu or the like open on a [`WaylandWindow`], a child of it as a menu
/// opened from another is too, stacked above whatever opened it.
///
/// It is painted in its window's own frame and never past its edge, so a
/// client draws nowhere but in its view.
#[derive(Debug, Default, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct WaylandPopup {
	/// Its top left from the window's, in the pixels of its frame.
	pub position: IVec2,
	/// How large it is, whatever of it the window's edge cuts off.
	pub size: UVec2,
}

/// A view of a [`WaylandWindow`], by its key.
///
/// ```bsx
/// <WaylandView {View{subject:"3kabc"}}>This window has closed.</WaylandView>
/// ```
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default, ElementAttributes)]
#[require(View)]
pub struct WaylandView;

impl ElementAttributes for WaylandView {
	const ATTRIBUTES: &'static [&'static str] = View::ATTRIBUTES;
}

/// System: answers what `client` has said and shows what it changed.
pub(super) fn serve_client(
	client: In<Entity>,
	mut clients: Query<(&mut WaylandClient, &mut ClientDisplay)>,
	mut windows: Query<(&mut WaylandWindow, &mut PixelFrame, &Subject)>,
	mut popups: Query<&mut WaylandPopup>,
	mut commands: Commands,
) -> Result {
	let client = *client;
	let Ok((mut owner, mut display)) = clients.get_mut(client) else {
		return OK;
	};
	if let Err(err) = display.dispatch() {
		warn!("a Wayland client is served no longer: {err}");
		commands.entity(client).try_despawn();
		return OK;
	}
	// 1. what closed goes
	for closed in display.take_closed() {
		commands.entity(closed).try_despawn();
	}
	// 2. each window is named and painted
	let activated = display.take_activated();
	let activates = display.activates();
	for index in 0..display.window_count() {
		let [title, app_id] = display.window_names(index);
		let named = WaylandWindow { title, app_id };
		let tokens = activated
			.iter()
			.filter(|(_, window)| *window == index)
			.map(|(token, _)| token.clone())
			.collect::<Vec<_>>();
		let key = match *display.window_entity(index) {
			Some(entity) => {
				let (mut window, frame, subject) = windows.get_mut(entity)?;
				window.set_if_neq(named);
				display.paint(index, frame)?;
				subject.key.clone()
			}
			None => {
				let mut frame = PixelFrame::filled(UVec2::ZERO, [0; 4]);
				display.paint(index, &mut frame)?;
				let key = owner.open_window(match (&*tokens, activates) {
					([], false) => LaunchGuess::Oldest,
					([], true) => LaunchGuess::Only,
					_ => LaunchGuess::Never,
				});
				let entity = commands
					.spawn((
						ChildOf(client),
						named,
						Subject::new(key.clone()),
						SubjectOwner(owner.owner().clone()),
						frame,
					))
					.id();
				*display.window_entity(index) = Some(entity);
				key
			}
		};
		for token in tokens {
			let (owner, key) = (owner.owner().clone(), key.clone());
			commands.queue(move |world: &mut World| {
				WaylandClient::activate(world, &owner, &token, &key);
			});
		}
	}
	// 3. each popup is where it is
	for (index, parent, rect) in display.popups() {
		let placed = WaylandPopup {
			position: rect.min,
			size: rect.size().as_uvec2(),
		};
		match display.popup_entity(index) {
			Some(entity) => {
				popups.get_mut(*entity)?.set_if_neq(placed);
			}
			entity @ None => {
				*entity = Some(commands.spawn((ChildOf(parent), placed)).id());
			}
		}
	}
	display.flush();
	OK
}

/// Observer: a window's client is handed what a user did in its view.
pub(super) fn hand_input(
	ev: On<SubjectInput>,
	windows: Query<&ChildOf, With<WaylandWindow>>,
	mut displays: Query<&mut ClientDisplay>,
) {
	if let Ok(client) = windows.get(ev.subject)
		&& let Ok(mut display) = displays.get_mut(client.parent())
	{
		display.input(ev.subject, &ev.input);
	}
}

/// Observer: a window's client is asked to close it.
pub(super) fn ask_to_close(
	ev: On<EndSubject>,
	windows: Query<&ChildOf, With<WaylandWindow>>,
	mut displays: Query<&mut ClientDisplay>,
) {
	if let Ok(client) = windows.get(ev.subject)
		&& let Ok(mut display) = displays.get_mut(client.parent())
	{
		display.close(ev.subject);
	}
}

/// System: tells each window the size and the scale it was offered, asking
/// for another update where that alone changed what it shows.
pub(super) fn resize_windows(
	mut windows: Populated<
		(
			Entity,
			&ChildOf,
			&mut PixelFrame,
			&OfferedSize,
			&OfferedScale,
		),
		(
			With<WaylandWindow>,
			Or<(Changed<OfferedSize>, Changed<OfferedScale>)>,
		),
	>,
	mut displays: Query<&mut ClientDisplay>,
	mut frames: MessageWriter<RequestFrame>,
) -> Result {
	for (window, client, frame, size, scale) in windows.iter_mut() {
		if let Ok(mut display) = displays.get_mut(client.parent()) {
			// the protocol has whole scales alone
			let scale = scale.0.round().max(1.) as u32;
			if display.rescale(window, scale, frame)? {
				frames.write(RequestFrame);
			}
			display.resize(window, size.0);
		}
	}
	OK
}

/// System: gives each client's keyboard to its window in the focused view
/// holding the lease, keeping the one that has it where two do, each on a
/// surface of its own.
pub(super) fn focus_windows(
	windows: Query<(Entity, &ChildOf, &LeaseHolder), With<WaylandWindow>>,
	focused: Query<(), With<Focus>>,
	mut displays: Populated<(Entity, &mut ClientDisplay)>,
) {
	for (client, mut display) in displays.iter_mut() {
		let mut focused = windows
			.iter()
			.filter(|(_, parent, holder)| {
				parent.parent() == client && focused.contains(holder.view())
			})
			.map(|(window, ..)| window);
		let current = display.focused();
		let next = match focused.clone().find(|window| Some(*window) == current)
		{
			Some(current) => Some(current),
			None => focused.next(),
		};
		display.focus(next);
	}
}

/// System: tells each client the frames its views have been given and all
/// else it is to be told, asking for another update where a frame is too soon
/// after the last. A window nobody views is told of none, so its client
/// draws none.
pub(super) fn flush_clients(
	windows: Query<
		(Entity, &ChildOf),
		(With<WaylandWindow>, With<SubjectRefs>),
	>,
	mut displays: Populated<&mut ClientDisplay>,
	mut frames: MessageWriter<RequestFrame>,
) {
	for (window, client) in windows.iter() {
		if let Ok(mut display) = displays.get_mut(client.parent())
			&& display.defers_frame(window)
		{
			frames.write(RequestFrame);
		}
	}
	for mut display in displays.iter_mut() {
		display.flush();
	}
}
