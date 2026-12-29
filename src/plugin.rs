//! The plugin registering every route action and reflect type this crate
//! defines, so `main.bsx` resolves them by tag.
use crate::prelude::*;
use beet::prelude::*;

/// This crate's types, registered so an entry resolves them by tag: a page on
/// a machine's screen ([`DisplayPlugin`]), with the `wayland` feature Wayland
/// clients in a page, with `applications` those its person has installed, and
/// with `tools` what builds an image and drives a board.
#[derive(Default)]
pub struct LinuxPlugin;

impl Plugin for LinuxPlugin {
	fn build(&self, app: &mut App) {
		app.add_plugins(DisplayPlugin);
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
			.register_type::<NetbootHost>()
			.register_type::<NetbootInspect>()
			.register_type::<NetbootCard>()
			.register_type::<NetbootSetup>()
			.register_type::<NetbootServe>()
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
