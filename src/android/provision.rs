use crate::prelude::*;
use beet::prelude::*;
use std::path::PathBuf;

/// Brings the board's Android back to its declared [`StockAndroid`]: the
/// vendor packages disabled or uninstalled for user 0, the declared HOME,
/// and optionally an installed kiosk APK and the page its kiosk shows.
///
/// Only a board whose identity and offline invariants already match is
/// provisioned, so a factory reset or a vendor update is repaired, never a
/// different or networked device. Without `--execute` it only prints each
/// change and its exact `adb` command. With it, it runs them, then must
/// read back a matching board.
#[action(route = "provision")]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
pub async fn Provision(
	/// An APK to install or update first, ie the kiosk.
	#[param]
	apk: Option<String>,
	/// The page the kiosk shows, sent to the board's `kiosk` activity as its
	/// `url` extra.
	#[param]
	url: Option<String>,
	/// Make the changes. Without it the route only prints them.
	#[param]
	execute: bool,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let stock = StockAndroid::of(&cx.caller).await?;
	let capture = Capture::collect(&stock).await?;
	let ops = AndroidOp::plan(&stock, &capture, apk.map(Into::into), url)?;
	let transport = AdbTransport::find(&stock).await?;
	if !execute {
		return AndroidOp::render(&ops, &transport).xok();
	}
	let mut log = String::new();
	for op in &ops {
		let args = op.args()?;
		info!("run `adb -t {} {}`", transport.id(), args.join(" "));
		let out = transport
			.command(args.iter().map(String::as_str))
			.run_async_stdout()
			.await?;
		// `pm` and `cmd` report some refusals with a zero exit
		if out.contains("Failure") || out.contains("Error") {
			bevybail!("{log}`{}` failed: {}", args.join(" "), out.trim());
		}
		log.push_str(&format!("{op}: {}\n", out.trim()));
	}
	let mismatches = stock.evaluate(&Capture::collect(&stock).await?);
	if !mismatches.is_empty() {
		bevybail!(
			"{log}provisioned, but the board does not match its stock profile:\n{}",
			mismatches.join("\n")
		);
	}
	format!("{log}match\n").xok()
}

/// One change provisioning makes to a board's Android. The variants are the
/// allowlist: each renders one fixed `adb` invocation over validated
/// arguments, so no reboot, setting, network or storage verb can reach the
/// board.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AndroidOp {
	/// `install -r <apk>`, installing or updating an app.
	Install(PathBuf),
	/// `pm disable-user --user 0 <package>`.
	Disable(SmolStr),
	/// `pm uninstall -k --user 0 <package>`, for user 0 only, so the factory
	/// APK stays and a factory reset restores it.
	Uninstall(SmolStr),
	/// `cmd package set-home-activity <component>`.
	SetHome(SmolStr),
	/// `am start -n <component> --es url <url>`.
	OpenUrl {
		/// The kiosk activity.
		activity: SmolStr,
		/// The page.
		url: SmolStr,
	},
}

impl AndroidOp {
	/// The changes that bring the board `capture` shows to `stock`, then
	/// install `apk` and open `url` if given. Refuses a board that differs
	/// in anything provisioning does not change, ie its identity or the
	/// offline invariants.
	pub fn plan(
		stock: &StockAndroid,
		capture: &Capture,
		apk: Option<PathBuf>,
		url: Option<String>,
	) -> Result<Vec<Self>> {
		let fixed = ["pkg.", "proc.", "android.home:"];
		let unfixable = stock
			.evaluate(capture)
			.into_iter()
			.filter(|mismatch| {
				!fixed.iter().any(|prefix| mismatch.starts_with(prefix))
			})
			.collect::<Vec<_>>();
		if !unfixable.is_empty() {
			bevybail!(
				"refused: the board differs from its stock profile in what provisioning does not change:\n{}",
				unfixable.join("\n")
			);
		}
		let state = |name: &SmolStr| capture.get(&format!("pkg.{name}"));
		let mut ops = Vec::new();
		if let Some(apk) = apk {
			if apk.extension().is_none_or(|ext| ext != "apk")
				|| !fs_ext::exists(&apk)?
			{
				bevybail!("refused: {} is not an existing .apk", apk.display());
			}
			ops.push(Self::Install(apk));
		}
		for name in &stock.disabled_packages {
			if state(name) == Some("enabled") {
				ops.push(Self::Disable(name.clone()));
			}
		}
		for name in &stock.uninstalled_packages {
			if state(name) != Some("uninstalled") {
				ops.push(Self::Uninstall(name.clone()));
			}
		}
		if capture.get("android.home") != Some(stock.home.as_str()) {
			ops.push(Self::SetHome(stock.home.clone()));
		}
		if let Some(url) = url {
			let Some(activity) = &stock.kiosk else {
				bevybail!("refused: the board declares no `kiosk` activity");
			};
			ops.push(Self::OpenUrl {
				activity: activity.clone(),
				url: url.into(),
			});
		}
		for op in &ops {
			op.args()?;
		}
		ops.xok()
	}

	/// The arguments after `adb -t <id>`, refusing any argument the device
	/// shell could read as more than one word.
	pub fn args(&self) -> Result<Vec<String>> {
		let shell = |words: &[&str]| {
			["shell"]
				.iter()
				.chain(words)
				.map(|word| word.to_string())
				.collect::<Vec<_>>()
		};
		match self {
			Self::Install(apk) => vec![
				"install".into(),
				"-r".into(),
				apk.to_string_lossy().to_string(),
			],
			Self::Disable(name) => {
				StockAndroid::check_package_name(name)?;
				shell(&["pm", "disable-user", "--user", "0", name])
			}
			Self::Uninstall(name) => {
				StockAndroid::check_package_name(name)?;
				shell(&["pm", "uninstall", "-k", "--user", "0", name])
			}
			Self::SetHome(activity) => {
				Self::check_component(activity)?;
				shell(&["cmd", "package", "set-home-activity", activity])
			}
			Self::OpenUrl { activity, url } => {
				Self::check_component(activity)?;
				Self::check_url(url)?;
				// single quoted, since `adb shell` joins its words into one
				// device shell line
				shell(&[
					"am",
					"start",
					"-n",
					activity,
					"--es",
					"url",
					&format!("'{url}'"),
				])
			}
		}
		.xok()
	}

	/// Every change with its command, or that the board already matches.
	pub fn render(ops: &[Self], transport: &AdbTransport) -> String {
		if ops.is_empty() {
			return "dry run: the board already matches, nothing to change\n"
				.into();
		}
		let mut out =
			String::from("dry run, nothing is changed, `--execute` runs:\n");
		for op in ops {
			let args = op.args().unwrap_or_default().join(" ");
			out.push_str(&format!(
				"{op}\n  adb -t {} {args}\n",
				transport.id()
			));
		}
		out
	}

	/// An activity component, ie `com.wesbos.homehq/.Home`.
	fn check_component(activity: &str) -> Result<()> {
		let valid = activity.split_once('/').is_some_and(|(package, class)| {
			StockAndroid::check_package_name(package).is_ok()
				&& !class.is_empty()
				&& class
					.chars()
					.all(|ch| ch.is_ascii_alphanumeric() || "._$".contains(ch))
		});
		if !valid {
			bevybail!("`{activity}` is not an activity component");
		}
		Ok(())
	}

	/// An http or https url with no character a single quoted shell word
	/// could end on.
	fn check_url(url: &str) -> Result<()> {
		let valid = (url.starts_with("https://") || url.starts_with("http://"))
			&& url
				.chars()
				.all(|ch| ch.is_ascii_graphic() && !"'\\`\"".contains(ch));
		if !valid {
			bevybail!(
				"`{url}` is not an http or https url without quotes or spaces"
			);
		}
		Ok(())
	}
}

impl core::fmt::Display for AndroidOp {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match self {
			Self::Install(apk) => write!(f, "install {}", apk.display()),
			Self::Disable(name) => write!(f, "disable {name} for user 0"),
			Self::Uninstall(name) => write!(f, "uninstall {name} for user 0"),
			Self::SetHome(activity) => write!(f, "set HOME to {activity}"),
			Self::OpenUrl { activity, url } => {
				write!(f, "open {url} in {activity}")
			}
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet::prelude::*;

	/// The plan for the fixture with `patch` applied.
	fn plan(
		patch: &[(&str, &str)],
		url: Option<&str>,
	) -> Result<Vec<AndroidOp>> {
		let (mut stock, mut capture) = StockAndroid::pidgeot_fixture();
		stock.kiosk = Some("com.wesbos.homehq/.MainActivity".into());
		for (key, value) in patch {
			capture.insert(*key, *value);
		}
		AndroidOp::plan(&stock, &capture, None, url.map(Into::into))
	}

	#[beet::test]
	fn a_matching_board_needs_nothing() {
		plan(&[], None).unwrap().xpect_empty();
	}

	#[beet::test]
	fn repairs_a_factory_reset() {
		plan(
			&[
				("pkg.net.frameo.frame", "enabled"),
				("proc.net.frameo.frame", "running"),
				("pkg.com.incar.update", "enabled"),
				("android.home", "net.frameo.frame/.MainActivity"),
			],
			None,
		)
		.unwrap()
		.xpect_eq(vec![
			AndroidOp::Disable("net.frameo.frame".into()),
			AndroidOp::Uninstall("com.incar.update".into()),
			AndroidOp::SetHome("com.wesbos.homehq/.Home".into()),
		]);
	}

	#[beet::test]
	fn refuses_another_or_networked_board() {
		plan(&[("net.wifi_on", "1")], None)
			.unwrap_err()
			.to_string()
			.xpect_contains("net.wifi_on");
		plan(&[("prop.ro.product.model", "other")], None)
			.unwrap_err()
			.to_string()
			.xpect_contains("does not change");
	}

	#[beet::test]
	fn opens_a_url_quoted() {
		let ops =
			plan(&[], Some("https://beetmania.beet.org/?a=1&b=2")).unwrap();
		ops[0]
			.args()
			.unwrap()
			.join(" ")
			.xpect_eq(
				"shell am start -n com.wesbos.homehq/.MainActivity --es url 'https://beetmania.beet.org/?a=1&b=2'",
			);
		for url in [
			"https://x.org/'; reboot; '",
			"https://x.org/ a",
			"file:///data",
		] {
			plan(&[], Some(url)).unwrap_err();
		}
	}
}
