use crate::prelude::*;
use beet::prelude::*;
use std::path::PathBuf;

/// Brings the board's Android back to its declared [`StockAndroid`]: the
/// vendor packages disabled or uninstalled for user 0, the declared HOME,
/// and optionally an installed kiosk APK and the page its kiosk shows, with
/// the proxy it reaches the page through and the [`KioskApk`]'s credential
/// for it, so neither is ever built into the APK.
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
	/// The proxy the kiosk reaches its page through, an IPv4 address and
	/// port, ie `192.168.4.1:8342`, sent with the page and the kiosk's
	/// credential from the secrets document.
	#[param]
	proxy: Option<String>,
	/// Make the changes. Without it the route only prints them.
	#[param]
	execute: bool,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let stock = StockAndroid::of(&cx.caller).await?;
	let login = match proxy {
		Some(proxy) => KioskLogin::of(&cx.caller, &proxy).await?.xsome(),
		None => None,
	};
	let capture = Capture::collect(&stock).await?;
	let ops =
		AndroidOp::plan(&stock, &capture, apk.map(Into::into), url, login)?;
	let transport = AdbTransport::find(&stock).await?;
	if !execute {
		return AndroidOp::render(&ops, &transport).xok();
	}
	let mut log = String::new();
	for op in &ops {
		let command = op.command(&transport)?;
		// the command's display redacts the credential
		info!("run `{command}`");
		let shown = command.to_string();
		let out = command.run_async_stdout().await?;
		// `pm` and `cmd` report some refusals with a zero exit
		if out.contains("Failure") || out.contains("Error") {
			bevybail!("{log}`{shown}` failed: {}", out.trim());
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
	/// `am start -S -n <component> --es url <url>`, and with a login the
	/// proxy and credential as `proxy_host`, `proxy_port`, `proxy_username`
	/// and `proxy_password` extras, the running kiosk stopped first so a new
	/// proxy takes effect.
	OpenUrl {
		/// The kiosk activity.
		activity: SmolStr,
		/// The page.
		url: SmolStr,
		/// How the kiosk reaches the page.
		login: Option<KioskLogin>,
	},
}

impl AndroidOp {
	/// The changes that bring the board `capture` shows to `stock`, then
	/// install `apk` and open `url` if given, reached through `login`. Refuses
	/// a board that differs in anything provisioning does not change, ie its
	/// identity or the offline invariants.
	pub fn plan(
		stock: &StockAndroid,
		capture: &Capture,
		apk: Option<PathBuf>,
		url: Option<String>,
		login: Option<KioskLogin>,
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
		match (url, login) {
			(Some(url), login) => {
				let Some(activity) = &stock.kiosk else {
					bevybail!(
						"refused: the board declares no `kiosk` activity"
					);
				};
				ops.push(Self::OpenUrl {
					activity: activity.clone(),
					url: url.into(),
					login,
				});
			}
			(None, Some(_)) => {
				bevybail!(
					"refused: a proxy is sent only with the page, `--url`"
				)
			}
			(None, None) => {}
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
			Self::OpenUrl {
				activity,
				url,
				login,
			} => {
				Self::check_component(activity)?;
				Self::check_url(url)?;
				// single quoted, since `adb shell` joins its words into one
				// device shell line
				let url = format!("'{url}'");
				let mut words = vec![
					"am", "start", "-S", "-n", activity, "--es", "url", &url,
				];
				let login_words = login.as_ref().map(KioskLogin::extras);
				if let Some(login_words) = &login_words {
					words.extend(login_words.iter().map(String::as_str));
				}
				shell(&words)
			}
		}
		.xok()
	}

	/// `adb -t <id>` with [`args`](Self::args), any credential declared
	/// secret so the command prints it redacted.
	pub fn command(&self, transport: &AdbTransport) -> Result<ChildProcess> {
		let args = self.args()?;
		let command = transport.command(args.iter().map(String::as_str));
		match self {
			Self::OpenUrl {
				login: Some(login), ..
			} => command.with_secret(login.password.expose()),
			_ => command,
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
			let command = op
				.command(transport)
				.map(|command| command.to_string())
				.unwrap_or_default();
			out.push_str(&format!("{op}\n  {command}\n"));
		}
		out
	}

	/// An activity component, ie `org.beet.kiosk/.KioskActivity`.
	pub fn check_component(activity: &str) -> Result<()> {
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
			Self::OpenUrl {
				activity,
				url,
				login: None,
			} => write!(f, "open {url} in {activity}"),
			Self::OpenUrl {
				activity,
				url,
				login: Some(login),
			} => write!(
				f,
				"open {url} in {activity} through {}:{} as {}",
				login.host, login.port, login.username
			),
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
		stock.kiosk = Some("org.beet.kiosk/.KioskActivity".into());
		for (key, value) in patch {
			capture.insert(*key, *value);
		}
		AndroidOp::plan(&stock, &capture, None, url.map(Into::into), None)
	}

	fn login() -> KioskLogin {
		KioskLogin::new(
			"192.168.4.1:8342",
			"kiosk",
			SecretValue::new("hunter2"),
		)
		.unwrap()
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
				"shell am start -S -n org.beet.kiosk/.KioskActivity --es url 'https://beetmania.beet.org/?a=1&b=2'",
			);
		for url in [
			"https://x.org/'; reboot; '",
			"https://x.org/ a",
			"file:///data",
		] {
			plan(&[], Some(url)).unwrap_err();
		}
	}

	#[beet::test]
	fn sends_the_kiosk_its_proxy_redacted() {
		let (mut stock, capture) = StockAndroid::pidgeot_fixture();
		stock.kiosk = Some("org.beet.kiosk/.KioskActivity".into());
		let ops = AndroidOp::plan(
			&stock,
			&capture,
			None,
			Some("https://beetmania.beet.org/".into()),
			Some(login()),
		)
		.unwrap();
		ops[0].args().unwrap().join(" ").xpect_eq(concat!(
			"shell am start -S -n org.beet.kiosk/.KioskActivity",
			" --es url 'https://beetmania.beet.org/' --es proxy_host 192.168.4.1",
			" --es proxy_port 8342 --es proxy_username kiosk",
			" --es proxy_password hunter2",
		));
		let transport = AdbTransport::fixture("2");
		AndroidOp::render(&ops, &transport)
			.xpect_contains("through 192.168.4.1:8342 as kiosk")
			.xpect_contains("--es proxy_password <redacted>")
			.xnot()
			.xpect_contains("hunter2");
	}

	#[beet::test]
	fn refuses_a_proxy_without_its_page_or_by_name() {
		let (mut stock, capture) = StockAndroid::pidgeot_fixture();
		stock.kiosk = Some("org.beet.kiosk/.KioskActivity".into());
		AndroidOp::plan(&stock, &capture, None, None, Some(login()))
			.unwrap_err()
			.to_string()
			.xpect_contains("only with the page");
		for proxy in ["box.local:8342", "192.168.4.1", "192.168.4.1:port"] {
			KioskLogin::new(proxy, "kiosk", SecretValue::new("hunter2"))
				.unwrap_err()
				.to_string()
				.xpect_contains("not an IPv4 address and port");
		}
		KioskLogin::new("192.168.4.1:8342", "kiosk", SecretValue::new("a b'"))
			.unwrap_err()
			.to_string()
			.xpect_contains("not a plain word")
			.xnot()
			.xpect_contains("a b'");
	}
}
