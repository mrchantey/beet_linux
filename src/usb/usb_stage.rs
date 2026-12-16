use crate::prelude::*;
use beet::prelude::*;

/// The boot stage a board shows on USB, so a host follows it with no display
/// or serial console. Anything else is refused as unexpected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Reflect)]
pub enum UsbStage {
	/// Stock Android with ADB enabled.
	AndroidAdb,
	/// Stock Android in photo transfer mode.
	AndroidPhoto,
	/// The vendor U-Boot's rockusb, entered by `adb reboot loader`.
	Loader,
	/// The BootROM's USB download, entered by `rkdeveloptool rd 3`.
	Maskrom,
	/// No device of the board's vendor on the bus.
	Absent,
}

impl UsbStage {
	/// The USB id the Rockchip loader and maskrom share.
	pub const ROCKUSB: &str = "2207:330d";
	/// Google's vendor id, which Android recovery, fastbootd and U-Boot
	/// fastboot enumerate under, every one of them a stage to stop at.
	const GOOGLE: &str = "18d1";

	/// The stage `lsusb` and `rkdeveloptool ld` show, an error naming any
	/// identity outside the expected stages.
	pub fn classify(
		stock: &StockAndroid,
		lsusb: &str,
		rk_ld: &str,
	) -> Result<Self> {
		let ids = lsusb
			.lines()
			.filter_map(|line| {
				line.split_once(" ID ")?.1.split_whitespace().next()
			})
			.filter(|id| {
				id.starts_with(&format!("{}:", stock.usb_vendor()))
					|| id.starts_with(&format!("{}:", Self::GOOGLE))
			})
			.collect::<Vec<_>>();
		match ids.as_slice() {
			[] => Self::Absent.xok(),
			[id] if *id == stock.adb_usb => Self::AndroidAdb.xok(),
			[id] if *id == stock.photo_usb => Self::AndroidPhoto.xok(),
			[id] if *id == Self::ROCKUSB => Self::rockusb_mode(rk_ld),
			[id] => bevybail!("unexpected USB identity {id}"),
			ids => bevybail!(
				"unexpected USB identities {ids:?}, expected at most one"
			),
		}
	}

	/// Loader or maskrom, from the one device `rkdeveloptool ld` lists.
	fn rockusb_mode(rk_ld: &str) -> Result<Self> {
		let modes = rk_ld
			.lines()
			.filter(|line| line.contains("Vid=0x2207,Pid=0x330d"))
			.filter_map(|line| line.split_whitespace().last())
			.collect::<Vec<_>>();
		match modes.as_slice() {
			["Loader"] => Self::Loader.xok(),
			["Maskrom"] => Self::Maskrom.xok(),
			modes => bevybail!("unexpected rockusb devices {modes:?}"),
		}
	}

	/// The board's stage on this host now. `rkdeveloptool ld` only lists
	/// devices, and runs only when a rockusb device is present.
	pub async fn current(stock: &StockAndroid) -> Result<Self> {
		let lsusb = ChildProcess::new("lsusb").run_async_stdout().await?;
		let rk_ld = if lsusb.contains(Self::ROCKUSB) {
			ChildProcess::new("rkdeveloptool")
				.with_args(["ld"])
				.run_async_unchecked()
				.await?
				.stdout
				.xmap(|stdout| String::from_utf8_lossy(&stdout).to_string())
		} else {
			String::new()
		};
		Self::classify(stock, &lsusb, &rk_ld)
	}
}

/// Reports the board's USB stage, or with `--until` polls each second until
/// it reaches one, stopping early on any unexpected identity.
///
/// Only reads the bus: it never reboots the board or sends to a rockusb
/// device.
#[action(route = "usb-stage")]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
pub async fn UsbStageCheck(
	/// The stage to wait for, ie `Loader` or `Maskrom`.
	#[param]
	until: Option<UsbStage>,
	/// Seconds to wait for `--until`, defaults to 60.
	#[param]
	timeout: Option<u64>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let stock = StockAndroid::of(&cx.caller).await?;
	let Some(target) = until else {
		return format!("{:?}\n", UsbStage::current(&stock).await?).xok();
	};
	let timeout = Duration::from_secs(timeout.unwrap_or(60));
	let start = Instant::now();
	let mut log = String::new();
	let mut last = None;
	loop {
		let stage = UsbStage::current(&stock).await?;
		if last != Some(stage) {
			log.push_str(&format!(
				"{:>5.1}s {stage:?}\n",
				start.elapsed().as_secs_f32()
			));
			last = Some(stage);
		}
		if stage == target {
			return log.xok();
		}
		if start.elapsed() > timeout {
			bevybail!(
				"{log}timeout after {}s, last stage {stage:?}",
				timeout.as_secs()
			);
		}
		time_ext::sleep(Duration::from_secs(1)).await;
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet::prelude::*;

	macro_rules! fixture {
		($name:literal) => {
			include_str!(concat!("../../boards/pidgeot/fixtures/", $name))
		};
	}

	fn classify(lsusb: &str, rk_ld: &str) -> Result<UsbStage, String> {
		let (stock, _) = StockAndroid::pidgeot_fixture();
		UsbStage::classify(&stock, lsusb, rk_ld).map_err(|err| err.to_string())
	}

	#[beet::test]
	fn classifies_each_stage() {
		let none = fixture!("rk_ld_none.txt");
		classify(fixture!("lsusb_one.txt"), none)
			.unwrap()
			.xpect_eq(UsbStage::AndroidAdb);
		classify(fixture!("lsusb_photo_mode.txt"), none)
			.unwrap()
			.xpect_eq(UsbStage::AndroidPhoto);
		classify(fixture!("lsusb_rockusb.txt"), fixture!("rk_ld_loader.txt"))
			.unwrap()
			.xpect_eq(UsbStage::Loader);
		classify(fixture!("lsusb_rockusb.txt"), fixture!("rk_ld_maskrom.txt"))
			.unwrap()
			.xpect_eq(UsbStage::Maskrom);
		classify(fixture!("lsusb_empty.txt"), none)
			.unwrap()
			.xpect_eq(UsbStage::Absent);
	}

	#[beet::test]
	fn refuses_unexpected_identities() {
		let none = fixture!("rk_ld_none.txt");
		for (lsusb, rk_ld, reason) in [
			(fixture!("lsusb_rockusb.txt"), none, "unexpected rockusb"),
			(fixture!("lsusb_recovery.txt"), none, "18d1:d001"),
			(fixture!("lsusb_unknown_rockchip.txt"), none, "2207:0010"),
			(fixture!("lsusb_two.txt"), none, "at most one"),
		] {
			classify(lsusb, rk_ld).unwrap_err().xpect_contains(reason);
		}
	}
}
