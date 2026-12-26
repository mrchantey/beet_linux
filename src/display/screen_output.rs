use beet::prelude::*;

/// What shows the page on a [`Screen`](crate::prelude::Screen), chosen as a
/// runtime launches: `--screen-output=gpu`.
///
/// The seat, its input and the page's layout are the same whichever does.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Default, Component)]
pub enum ScreenOutput {
	/// The gpu where one can show this screen, and the cpu where none can or it
	/// is refused, a software one included: that is the cpu the longer way.
	#[default]
	Auto,
	/// The gpu alone, refusing the screen where it cannot, so a page shown is
	/// proof of it. A software one will do.
	Gpu,
	/// The cpu, starting no renderer.
	Cpu,
}

/// The params a [`ScreenServer`](crate::prelude::ScreenServer) reads as its
/// runtime launches.
#[derive(Debug, Default, Clone, PartialEq, Reflect)]
pub struct ScreenParams {
	/// What shows the page: `auto`, `gpu` or `cpu`.
	pub screen_output: Option<ScreenOutput>,
}

impl ScreenOutput {
	/// The output this process was launched with.
	///
	/// ## Errors
	/// Errors where the launch names one there is not.
	pub fn of_launch() -> Result<Self> { Self::of(LaunchParams::from_env()) }

	fn of(params: LaunchParams) -> Result<Self> {
		let mut parts = RequestParts::get("/");
		parts.params_mut().extend(params.0.iter().cloned());
		parts
			.parse_params::<ScreenParams>()?
			.screen_output
			.unwrap_or_default()
			.xok()
	}
}

#[cfg(test)]
mod test {
	use super::*;

	#[beet::test]
	fn is_chosen_by_the_launch() {
		let output = |args| ScreenOutput::of(LaunchParams::parse(args));
		output("--server=screen")
			.unwrap()
			.xpect_eq(ScreenOutput::Auto);
		output("--server=screen --screen-output=gpu")
			.unwrap()
			.xpect_eq(ScreenOutput::Gpu);
		output("--screen-output=cpu")
			.unwrap()
			.xpect_eq(ScreenOutput::Cpu);
		output("--screen-output=paper").xpect_err();
	}
}
