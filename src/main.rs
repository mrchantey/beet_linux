//! This repo's beet binary: the stock runner plus [`LinuxPlugin`].
//!
//! The stock `beet` binary serves any entry whose tags it can resolve, which is
//! every type beet itself registers. A tag defined in THIS crate is one no beet
//! build can know, so the crate that defines it builds the binary that runs it.
//!
//! Run it through the justfile, which threads the feature flag:
//!
//! ```sh
//! just cli --help
//! ```
use beet::prelude::*;
use beet_linux::prelude::*;

fn main() -> AppExit {
	let plugins = BeetPlugins.build();
	#[cfg(all(feature = "gpu_screen", target_os = "linux"))]
	let plugins = plugins.add_after::<LogPlugin>(GpuScreenPlugin);
	App::new()
		.add_plugins((
			plugins,
			LinuxPlugin,
			LaunchPlugin,
			// this binary's compiled surface, spawned before the entry loads so
			// its `<RequireCfg/>` verifies against it
			|app: &mut App| {
				app.world_mut()
					.spawn(crate_registration!().with_skip_prefix());
			},
		))
		.run()
}
