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
	/// Our U-Boot, run from RAM, waiting for `fastboot boot`.
	Fastboot,
	/// Our kernel, run from RAM, with its CDC ACM console.
	Kernel,
	/// No device of the board's vendor or ours on the bus.
	Absent,
}

impl UsbStage {
	/// The USB id the Rockchip loader and maskrom share.
	pub const ROCKUSB: &str = "2207:330d";
	/// Google's vendor id, which Android recovery, fastbootd and the vendor
	/// U-Boot's fastboot enumerate under, every one of them a stage to stop
	/// at.
	const GOOGLE: &str = "18d1";

	/// The stage `bus` and `rkdeveloptool ld` show, an error naming any
	/// identity outside the expected stages or any mass storage interface.
	pub fn classify(
		stock: &StockAndroid,
		bus: &UsbBus,
		rk_ld: &str,
	) -> Result<Self> {
		let watched = [stock.usb_vendor(), Self::GOOGLE, BeetGadget::USB_ID];
		let devices = bus.matching(&watched);
		if let Some(device) =
			devices.iter().find(|device| device.has_mass_storage())
		{
			bevybail!(
				"refused: {} exposes a mass storage interface",
				device.id
			);
		}
		match devices.as_slice() {
			[] => Self::Absent.xok(),
			[device] if device.id == stock.adb_usb => Self::AndroidAdb.xok(),
			[device] if device.id == stock.photo_usb => {
				Self::AndroidPhoto.xok()
			}
			[device] if device.id == Self::ROCKUSB => Self::rockusb_mode(rk_ld),
			[device] if device.id == BeetGadget::USB_ID => Self::gadget(device),
			[device] => bevybail!("unexpected USB identity {}", device.id),
			devices => bevybail!(
				"unexpected USB identities {:?}, expected at most one",
				devices.iter().map(|device| &device.id).collect::<Vec<_>>()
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

	/// Our U-Boot or kernel, by product string and interface.
	fn gadget(device: &UsbDevice) -> Result<Self> {
		let prefix = device.product.split(' ').next().unwrap_or_default();
		match prefix {
			BeetGadget::UBOOT_PRODUCT
				if device.has_interface(BeetGadget::FASTBOOT_INTERFACE) =>
			{
				Self::Fastboot.xok()
			}
			BeetGadget::LINUX_PRODUCT
				if device.has_interface(BeetGadget::ACM_INTERFACE) =>
			{
				Self::Kernel.xok()
			}
			_ => bevybail!(
				"unexpected {} gadget `{}`",
				BeetGadget::USB_ID,
				device.product
			),
		}
	}

	/// The board's stage on this host now, with the bus it was read from.
	/// `rkdeveloptool ld` only lists devices, and runs only when a rockusb
	/// device is present.
	pub async fn current(stock: &StockAndroid) -> Result<(Self, UsbBus)> {
		let bus = UsbBus::read()?;
		let rk_ld = if !bus.matching(&[Self::ROCKUSB]).is_empty() {
			ChildProcess::new("rkdeveloptool")
				.with_args(["ld"])
				.run_async_unchecked()
				.await?
				.stdout
				.xmap(|stdout| String::from_utf8_lossy(&stdout).to_string())
		} else {
			String::new()
		};
		let stage = Self::classify(stock, &bus, &rk_ld)?;
		(stage, bus).xok()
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
		return format!("{:?}\n", UsbStage::current(&stock).await?.0).xok();
	};
	StageWait::new(target, Duration::from_secs(timeout.unwrap_or(60)))
		.run(&stock)
		.await
}

/// Follows a board toward one stage, logging each new stage it shows.
#[derive(Debug, Clone)]
pub struct StageWait {
	target: UsbStage,
	/// Stages allowed on the way, `None` allowing every known stage.
	allowed: Option<Vec<UsbStage>>,
	timeout: Duration,
	last: Option<UsbStage>,
	log: String,
}

/// Whether a [`StageWait`] is done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitState {
	/// Still on the way.
	Waiting,
	/// The target stage showed.
	Reached,
}

impl StageWait {
	/// A wait for `target` that allows every known stage on the way.
	pub fn new(target: UsbStage, timeout: Duration) -> Self {
		Self {
			target,
			allowed: None,
			timeout,
			last: None,
			log: String::new(),
		}
	}

	/// Only `allowed` may show on the way, any other known stage failing the
	/// wait at once.
	pub fn with_allowed(
		mut self,
		allowed: impl IntoIterator<Item = UsbStage>,
	) -> Self {
		self.allowed = Some(allowed.into_iter().collect());
		self
	}

	/// Each new stage with the seconds it showed at.
	pub fn log(&self) -> &str { &self.log }

	/// Takes one observation `elapsed` into the wait, failing on an
	/// unexpected identity, a stage off the way or the timeout, each naming
	/// the last stage seen.
	pub fn observe(
		&mut self,
		observed: Result<UsbStage>,
		elapsed: Duration,
	) -> Result<WaitState> {
		let stage = match observed {
			Ok(stage) => stage,
			Err(err) => bevybail!(
				"{}stopped at an unexpected identity after {:.1}s: {err}",
				self.log,
				elapsed.as_secs_f32()
			),
		};
		if self.last != Some(stage) {
			self.log.push_str(&format!(
				"{:>6.1}s {stage:?}\n",
				elapsed.as_secs_f32()
			));
			self.last = Some(stage);
		}
		if stage == self.target {
			return WaitState::Reached.xok();
		}
		if let Some(allowed) = &self.allowed
			&& !allowed.contains(&stage)
		{
			bevybail!(
				"{}left the way at {stage:?} while waiting for {:?}",
				self.log,
				self.target
			);
		}
		if elapsed > self.timeout {
			bevybail!(
				"{}timeout after {}s waiting for {:?}, last stage {stage:?}",
				self.log,
				self.timeout.as_secs(),
				self.target
			);
		}
		WaitState::Waiting.xok()
	}

	/// Polls the board each second until the wait ends, answering its log.
	pub async fn run(mut self, stock: &StockAndroid) -> Result<String> {
		let start = Instant::now();
		loop {
			let observed = UsbStage::current(stock).await;
			let state = self
				.observe(observed.map(|(stage, _)| stage), start.elapsed())?;
			if state == WaitState::Reached {
				return self.log.xok();
			}
			time_ext::sleep(Duration::from_secs(1)).await;
		}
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

	fn classify(bus: &str, rk_ld: &str) -> Result<UsbStage, String> {
		let (stock, _) = StockAndroid::pidgeot_fixture();
		UsbStage::classify(&stock, &UsbBus::parse(bus).unwrap(), rk_ld)
			.map_err(|err| err.to_string())
	}

	#[beet::test]
	fn classifies_each_stage() {
		let none = fixture!("rk_ld_none.txt");
		for (bus, rk_ld, stage) in [
			(fixture!("bus_adb.txt"), none, UsbStage::AndroidAdb),
			(fixture!("bus_photo_mode.txt"), none, UsbStage::AndroidPhoto),
			(
				fixture!("bus_rockusb.txt"),
				fixture!("rk_ld_loader.txt"),
				UsbStage::Loader,
			),
			(
				fixture!("bus_rockusb.txt"),
				fixture!("rk_ld_maskrom.txt"),
				UsbStage::Maskrom,
			),
			(fixture!("bus_fastboot.txt"), none, UsbStage::Fastboot),
			(fixture!("bus_kernel.txt"), none, UsbStage::Kernel),
			(fixture!("bus_empty.txt"), none, UsbStage::Absent),
		] {
			classify(bus, rk_ld).unwrap().xpect_eq(stage);
		}
	}

	#[beet::test]
	fn refuses_unexpected_identities() {
		let none = fixture!("rk_ld_none.txt");
		for (bus, reason) in [
			(fixture!("bus_rockusb.txt"), "unexpected rockusb"),
			(fixture!("bus_recovery.txt"), "18d1:d001"),
			(fixture!("bus_unknown_rockchip.txt"), "2207:0010"),
			(fixture!("bus_two.txt"), "at most one"),
			(fixture!("bus_gadget_unknown.txt"), "something-else"),
			(fixture!("bus_mass_storage.txt"), "mass storage"),
		] {
			classify(bus, none).unwrap_err().xpect_contains(reason);
		}
	}

	fn secs(secs: u64) -> Duration { Duration::from_secs(secs) }

	#[beet::test]
	fn a_stalled_stage_times_out_naming_it() {
		let mut wait = StageWait::new(UsbStage::Fastboot, secs(30))
			.with_allowed([UsbStage::Maskrom, UsbStage::Absent]);
		wait.observe(Ok(UsbStage::Maskrom), secs(0)).unwrap();
		wait.observe(Ok(UsbStage::Absent), secs(2)).unwrap();
		wait.observe(Ok(UsbStage::Absent), secs(31))
			.unwrap_err()
			.to_string()
			.xpect_contains(
				"timeout after 30s waiting for Fastboot, last stage Absent",
			);
		wait.log()
			.xpect_contains("Maskrom")
			.xpect_contains("Absent");
	}

	#[beet::test]
	fn stops_off_the_way() {
		let (stock, _) = StockAndroid::pidgeot_fixture();
		let mut wait = StageWait::new(UsbStage::Fastboot, secs(30))
			.with_allowed([UsbStage::Maskrom, UsbStage::Absent]);
		wait.observe(Ok(UsbStage::Maskrom), secs(0)).unwrap();
		// the board fell back to Android
		wait.observe(Ok(UsbStage::AndroidAdb), secs(9))
			.unwrap_err()
			.to_string()
			.xpect_contains("left the way at AndroidAdb");
		let recovery = UsbBus::parse(fixture!("bus_recovery.txt")).unwrap();
		let mut wait = StageWait::new(UsbStage::Kernel, secs(30));
		wait.observe(UsbStage::classify(&stock, &recovery, ""), secs(1))
			.unwrap_err()
			.to_string()
			.xpect_contains("unexpected identity");
	}

	#[beet::test]
	fn reaches_its_stage() {
		let mut wait = StageWait::new(UsbStage::Maskrom, secs(30));
		wait.observe(Ok(UsbStage::Loader), secs(0))
			.unwrap()
			.xpect_eq(WaitState::Waiting);
		wait.observe(Ok(UsbStage::Maskrom), secs(4))
			.unwrap()
			.xpect_eq(WaitState::Reached);
	}
}
