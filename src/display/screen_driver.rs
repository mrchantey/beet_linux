use beet::prelude::*;

/// What shows the page on a [`Screen`](crate::prelude::Screen), chosen as a
/// runtime launches: `--screen-driver=gpu`.
///
/// The seat, its input and the page's layout are the same whichever does.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Default, Component)]
pub enum ScreenDriver {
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
	pub screen_driver: Option<ScreenDriver>,
}

impl ScreenDriver {
	/// The driver this process was launched with.
	///
	/// ## Errors
	/// Errors where the launch names one there is not.
	pub fn of_launch() -> Result<Self> { Self::of(LaunchParams::from_env()) }

	fn of(params: LaunchParams) -> Result<Self> {
		let mut request = RequestParts::get("/");
		request.params_mut().extend(params.0.iter().cloned());
		Self::of_request(&request)
	}

	/// The driver `request` asks for.
	///
	/// ## Errors
	/// Errors where it names one there is not.
	pub fn of_request(request: &RequestParts) -> Result<Self> {
		request
			.parse_params::<ScreenParams>()?
			.screen_driver
			.unwrap_or_default()
			.xok()
	}
}

#[cfg(test)]
mod test {
	use super::*;

	#[beet::test]
	fn is_chosen_by_the_launch() {
		let driver = |args| ScreenDriver::of(LaunchParams::parse(args));
		driver("--server=screen")
			.unwrap()
			.xpect_eq(ScreenDriver::Auto);
		driver("--server=screen --screen-driver=gpu")
			.unwrap()
			.xpect_eq(ScreenDriver::Gpu);
		driver("--screen-driver=cpu")
			.unwrap()
			.xpect_eq(ScreenDriver::Cpu);
		driver("--screen-driver=paper").xpect_err();
	}
}
