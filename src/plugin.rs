//! The plugin registering every route action and reflect type this crate
//! defines, so `main.bsx` resolves them by tag.
use crate::prelude::*;
use beet::prelude::*;

/// This crate's types, registered so an entry resolves them by tag.
#[derive(Default)]
pub struct LinuxPlugin;

impl Plugin for LinuxPlugin {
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
		#[cfg(all(feature = "wayland", target_os = "linux"))]
		app.install_types::<WaylandPlugin>();
	}
}
