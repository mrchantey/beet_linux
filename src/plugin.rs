//! The plugin registering every route action and reflect type this crate
//! defines, so `main.bsx` resolves them by tag.
use crate::prelude::*;
use beet::prelude::*;

/// This crate's types, registered so an entry resolves them by tag: a page on
/// a machine's screen ([`DisplayPlugin`]), the build of the image it is in
/// ([`ImageBuild`]), with the `wayland` feature Wayland
/// clients in a page, with `applications` those its person has installed, and
/// with `tools` what builds an image and drives a board.
#[derive(Default)]
pub struct LinuxPlugin;

impl Plugin for LinuxPlugin {
	fn build(&self, app: &mut App) {
		app.add_plugins(DisplayPlugin).install_types::<ImageBuild>();
		#[cfg(all(feature = "wayland", target_os = "linux"))]
		app.install_types::<WaylandPlugin>();
		#[cfg(all(feature = "applications", target_os = "linux"))]
		app.install_types::<ApplicationsPlugin>();
		#[cfg(feature = "tools")]
		app.add_plugins(ToolsPlugin);
	}
}

/// What runs on the machine building an image or driving a board.
#[cfg(feature = "tools")]
#[derive(Default)]
pub struct ToolsPlugin;

#[cfg(feature = "tools")]
impl Plugin for ToolsPlugin {
	fn build(&self, app: &mut App) {
		app.register_type::<Board>()
			.register_type::<Userspace>()
			.register_type::<Image>()
			.register_type::<ImageFragment>()
			.register_type::<GuestDevice>()
			.register_type::<ImageSource>()
			.register_type::<BuildContainer>()
			.register_type::<BuildImage>()
			.register_type::<BootImage>()
			.register_type::<TestImage>()
			.register_type::<PacmanPackage>()
			.register_type::<PinPacmanPackage>()
			.register_type::<BuildPacmanPackage>()
			.register_type::<TestPacmanPackage>()
			.register_type::<TestArchScreen>()
			.register_type::<BootMethod>()
			.register_type::<SourceRole>()
			.register_type::<StockAndroid>()
			.register_type::<BoxNetwork>()
			.register_type::<UsbStage>()
			.register_type::<Manifest>()
			.register_type::<Inspect>()
			.register_type::<Provision>()
			.register_type::<KioskApk>()
			.register_type::<KioskBuild>()
			.register_type::<KioskProxy>()
			.register_type::<UsbStageCheck>()
			.register_type::<NetbootServer>()
			.register_type::<NetbootInspect>()
			.register_type::<NetbootCardWrite>()
			.register_type::<NetbootSetup>()
			.register_type::<NetbootServe>()
			.register_type::<NetbootRuntimeGet>()
			.register_type::<TizenTv>()
			.register_type::<TvInfo>()
			.register_type::<TvPair>()
			.register_type::<TvPowerOn>()
			.register_type::<TvPowerOff>()
			.register_type::<TvVolume>()
			.register_type::<TvInput>()
			.register_type::<TvPicture>()
			.register_type::<TvPress>()
			.register_type::<TvOpen>()
			.register_type::<TizenKiosk>()
			.register_type::<TizenKioskBuild>()
			.register_type::<TizenKioskInstall>()
			.register_type::<TizenKioskLaunch>()
			.register_type::<TizenKioskCert>();
	}
}

#[cfg(all(test, feature = "cli", feature = "tools"))]
mod test {
	use super::*;

	/// A load is quiet about a name nothing registers, so a verb left out of
	/// [`ToolsPlugin`] is a route that is not found.
	#[beet::test]
	fn registers_every_type_the_entry_names() {
		let mut app = App::new();
		app.add_plugins((BeetPlugins, LinuxPlugin));
		// the entry, then each document it or another instantiates
		let mut documents = vec![FwdPath::new("main.bsx").unwrap()];
		let mut i = 0;
		while let Some(document) = documents.get(i).cloned() {
			let path = AbsPath::workspace_root().join(document.as_str());
			let markup = fs_ext::read_to_string(path).unwrap();
			let template = TemplateLoader::new(app.world_mut())
				.with_path(document.clone())
				.read(&MediaBytes::new_bsx(&markup))
				.unwrap();
			if let Err(error) = template.refuse_unregistered() {
				panic!("{document}: {error}");
			}
			for instance in template.instances().unwrap() {
				if !documents.contains(&instance) {
					documents.push(instance);
				}
			}
			i += 1;
		}
		documents
			.contains(&FwdPath::new("boards/rpi3/board.bsx").unwrap())
			.xpect_true();
	}
}
