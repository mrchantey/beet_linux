//! The plugin registering every route action and reflect type this crate
//! defines, so `main.bsx` resolves them by tag.
use crate::prelude::*;
use beet::prelude::*;

/// This crate's types, registered so an entry resolves them by tag: a page on
/// a machine's screen ([`DisplayPlugin`]), with the `wayland` feature Wayland
/// clients in a page, and with `tools` what builds an image and drives a board.
#[derive(Default)]
pub struct LinuxPlugin;

impl Plugin for LinuxPlugin {
	fn build(&self, app: &mut App) {
		app.add_plugins(DisplayPlugin);
		#[cfg(all(feature = "wayland", target_os = "linux"))]
		app.install_types::<WaylandPlugin>();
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
			.register_type::<ArchPackage>()
			.register_type::<PinArchPackage>()
			.register_type::<BuildArchPackage>()
			.register_type::<TestArchPackage>()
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
			.register_type::<NetbootHost>()
			.register_type::<NetbootInspect>()
			.register_type::<NetbootCard>()
			.register_type::<NetbootSetup>()
			.register_type::<NetbootServe>()
			.register_type::<NetbootAsk>()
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
		const DOCUMENT: &str = "<Instance document=\"";
		let mut app = App::new();
		app.add_plugins((BeetPlugins, LinuxPlugin));
		let world = app.world_mut();
		let def_ids = world.get_resource_or_init::<DefIds>().clone();
		// the entry, then each document it or another holds
		let mut documents = vec!["main.bsx".to_string()];
		let mut unregistered = Vec::new();
		let mut i = 0;
		while let Some(document) = documents.get(i).cloned() {
			let path = WsPath::new(&document).unwrap().into_abs();
			let markup = fs_ext::read_to_string(path).unwrap();
			let body = BsxParser::body(world, &markup).unwrap();
			let registry = world.resource::<AppTypeRegistry>().read();
			unregistered.extend(
				body.entities
					.values()
					.flat_map(|entity| entity.keys())
					.filter(|name| {
						def_ids.resolve_key(&registry, name).unwrap().is_none()
					})
					.map(|name| format!("{document}: {name}")),
			);
			documents.extend(
				markup
					.split(DOCUMENT)
					.skip(1)
					.filter_map(|rest| rest.split('"').next())
					.map(str::to_string),
			);
			i += 1;
		}
		documents
			.contains(&"boards/rpi3/board.bsx".into())
			.xpect_true();
		unregistered.xpect_eq(Vec::<String>::new());
	}
}
