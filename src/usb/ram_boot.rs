use crate::prelude::*;
use beet::prelude::*;

/// Boots the board once from RAM over USB, writing nothing to it: stock
/// Android to the vendor loader, maskrom, our U-Boot and our kernel, each
/// followed by its USB identity, then the kernel's console marker and the
/// return to stock Android after the operator's power cycle.
///
/// Without `--execute` it only prints what it would run and send. Each stage
/// is bounded, and the walk stops at any identity off the way, naming the
/// last stage it saw.
#[action(route = "ram-boot")]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
pub async fn RamBoot(
	/// The merged DDR init and U-Boot loader `rkdeveloptool db` sends.
	#[param]
	loader: String,
	/// The boot image `fastboot boot` sends.
	#[param]
	image: String,
	/// The build marker our U-Boot and kernel must both report.
	#[param]
	marker: String,
	/// Run the walk. Without it the route only prints what it would run and
	/// send.
	#[param]
	execute: bool,
	/// Seconds for each stage to show, defaults to 60.
	#[param]
	stage_timeout: Option<u64>,
	/// Seconds to read the kernel's console for the marker, defaults to 30.
	#[param]
	marker_timeout: Option<u64>,
	/// Seconds for the operator's power cycle back to Android, defaults to
	/// 900.
	#[param]
	return_timeout: Option<u64>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	RamBootPlan::check_marker(&marker)?;
	let plan = RamBootPlan {
		loader: loader.into(),
		boot_image: image.into(),
		marker: marker.into(),
		stage_timeout: Duration::from_secs(stage_timeout.unwrap_or(60)),
		marker_timeout: Duration::from_secs(marker_timeout.unwrap_or(30)),
		return_timeout: Duration::from_secs(return_timeout.unwrap_or(900)),
	};
	let stock = StockAndroid::of(&cx.caller).await?;
	if !execute {
		let transport = AdbTransport::find(&stock).await.ok();
		return plan.dry_run(transport.as_ref()).xok();
	}
	plan.execute(&stock).await
}

impl RamBootPlan {
	/// Runs the walk: every check passes before the first command, and every
	/// command passes the allowlist before it runs.
	pub async fn execute(&self, stock: &StockAndroid) -> Result<String> {
		for path in [&self.loader, &self.boot_image] {
			if !fs_ext::exists(path)? {
				bevybail!("refused: {} does not exist", path.display());
			}
		}
		// 1. start from a matching stock Android, recording its boot count
		let (stage, _) = UsbStage::current(stock).await?;
		if stage != UsbStage::AndroidAdb {
			bevybail!(
				"refused: the walk starts from AndroidAdb, the board shows {stage:?}"
			);
		}
		let capture = Capture::collect(stock).await?;
		let mismatches = stock.evaluate(&capture);
		if !mismatches.is_empty() {
			bevybail!(
				"refused: the board does not match its stock profile:\n{}",
				mismatches.join("\n")
			);
		}
		let before = capture
			.get("android.boot_count")
			.and_then(|count| count.parse::<u64>().ok())
			.ok_or_else(|| bevyhow!("the capture has no boot count"))?;
		let transport = AdbTransport::find(stock).await?;
		let mut log = format!("AndroidAdb matched, boot count {before}\n");

		// 2. each step's command, then a bounded wait for its stage
		let mut bus = UsbBus::default();
		for step in WalkStep::ALL {
			let command = step.command(self, Some(&transport))?;
			info!("run `{command}`");
			log.push_str(&format!("run `{command}`\n"));
			for attempt in 1..=step.attempts() {
				match command.clone().run_bounded(self.stage_timeout).await {
					Ok(()) => break,
					Err(err) if attempt < step.attempts() => {
						warn!("attempt {attempt}: {err}");
						log.push_str(&format!("attempt {attempt}: {err}\n"));
						time_ext::sleep(Duration::from_secs(1)).await;
					}
					Err(err) => bevybail!("{log}{err}"),
				}
			}
			let (wait_log, reached) = step
				.wait(self.stage_timeout)
				.run(stock)
				.await
				.map_err(|err| bevyhow!("{log}{err}"))?;
			info!("{}", wait_log.trim_end());
			log.push_str(&wait_log);
			if matches!(step.to(), UsbStage::Fastboot | UsbStage::Kernel) {
				self.check_gadget(&reached)
					.map_err(|err| bevyhow!("{log}{err}"))?;
			}
			bus = reached;
		}

		// 3. the kernel's console, bounded and redacted
		let tty = bus
			.matching(&[BeetGadget::USB_ID])
			.into_iter()
			.find_map(UsbDevice::tty)
			.ok_or_else(|| bevyhow!("{log}the kernel gadget has no ACM tty"))?
			.to_string();
		WalkCommand::tty_raw(&tty)
			.into_process()?
			.run_async()
			.await?;
		let console =
			WalkCommand::tty_read(&tty, self.marker_timeout.as_secs())
				.into_process()?
				.run_async_unchecked()
				.await?
				.stdout
				.xmap(|stdout| String::from_utf8_lossy(&stdout).to_string());
		let console = self
			.read_marker(&console)
			.map_err(|err| bevyhow!("{log}{err}"))?;
		log.push_str(&format!(
			"console:\n{console}\nmarker {} read\n",
			self.marker
		));

		// 4. the return test, after the operator's power cycle
		let notice =
			"power cycle the board with USB disconnected, then reconnect USB";
		// a headless launch refuses a notice, which still reaches stderr
		if OperatorPrompt::ask(OperatorAsk::notice("the return test", notice))
			.await
			.is_err()
		{
			warn!("{notice}");
		}
		let (return_log, _) =
			StageWait::new(UsbStage::AndroidAdb, self.return_timeout)
				.with_allowed([
					UsbStage::Kernel,
					UsbStage::Absent,
					UsbStage::AndroidPhoto,
				])
				.run(stock)
				.await
				.map_err(|err| bevyhow!("{log}{err}"))?;
		log.push_str(&return_log);
		let capture = Capture::collect(stock).await?;
		log.push_str(&Self::check_return(stock, &capture, before)?);
		log.xok()
	}
}
