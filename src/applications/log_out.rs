//! [`LogOut`], the way out of a login session this runtime is the desktop of.
use beet::prelude::*;

/// Ends this runtime as it is activated, and with it the login session it is
/// the desktop of: a control of a page saying what goes.
///
/// ```bsx
/// <Button {LogOut}>Log out</Button>
/// ```
#[derive(Debug, Default, Clone, Copy, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_add = hook_ext::observe(LogOut::on_activate))]
pub struct LogOut;

impl LogOut {
	/// Observer: an activated control ends the runtime, having done as asked.
	fn on_activate(_: On<PointerUp>, mut exits: MessageWriter<AppExit>) {
		exits.write(AppExit::Success);
	}
}
