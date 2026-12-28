use crate::prelude::*;
use beet::prelude::*;
use std::path::PathBuf;

/// Brings the board's Android back to its declared [`StockAndroid`]: the
/// vendor packages disabled or uninstalled for user 0, the declared HOME,
/// and optionally an installed kiosk APK and the page its kiosk shows, with
/// the proxy it reaches the page through and the [`KioskApk`]'s credential
/// for it, so neither is ever built into the APK.
///
/// A board with a [`BoxNetwork`] is also brought onto that network alone:
/// the settings that keep a network without internet joined and the time
/// served by the box, every other saved network forgotten, Wi-Fi on and the
/// box's network joined.
///
/// Only a board whose identity and sealed invariants already match is
/// provisioned, so a factory reset or a vendor update is repaired, never a
/// different device, one tethering, suggested or open to wireless ADB, or
/// a networked board declared offline. Without `--execute` it only prints each
/// change and its exact `adb` command. With it, it runs them, then must
/// read back a matching board.
#[action(exchange)]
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
	let network = NetworkLogin::of(&cx.caller).await?;
	let login = match proxy {
		Some(proxy) => KioskLogin::of(&cx.caller, &proxy).await?.xsome(),
		None => None,
	};
	let capture = Capture::collect(&stock, network.as_ref()).await?;
	let ops = AndroidOp::plan(
		&stock,
		&capture,
		network.as_ref(),
		apk.map(Into::into),
		url,
		login,
	)?;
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
		if ["Failure", "Error", "failed"]
			.iter()
			.any(|word| out.contains(word))
		{
			bevybail!("{log}`{shown}` failed: {}", out.trim());
		}
		log.push_str(&format!("{op}: {}\n", out.trim()));
	}
	// a join takes a few seconds to address the board and its first time
	// request a few more, so a networked board is read until it matches
	let attempts = if network.is_some() { 30 } else { 1 };
	let mut mismatches = Vec::new();
	for attempt in 0..attempts {
		if attempt > 0 {
			time_ext::sleep_secs(3).await;
		}
		mismatches = stock.evaluate(
			&Capture::collect(&stock, network.as_ref()).await?,
			network.as_ref(),
		);
		if mismatches.is_empty() {
			break;
		}
	}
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
	/// `settings put global <key> <value>`, one of [`Self::SETTINGS`].
	SetGlobal {
		/// The setting.
		key: SmolStr,
		/// A number or an IPv4 address.
		value: SmolStr,
	},
	/// `cmd wifi forget-network <id>`, a saved network not the box's.
	ForgetNetwork(SmolStr),
	/// `cmd wifi set-wifi-enabled enabled`.
	EnableWifi,
	/// `cmd wifi connect-network <ssid> wpa2 <passphrase>`, joining and
	/// saving the box's network.
	JoinNetwork(NetworkLogin),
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
	/// The global settings provisioning sets on a networked board, before it
	/// joins: validation off, so the box's network without internet counts
	/// as validated and is rejoined, no wakeup onto or notification of other
	/// networks, and the time from the box.
	pub const SETTINGS: [&'static str; 5] = [
		"captive_portal_mode",
		"wifi_wakeup_enabled",
		"wifi_networks_available_notification_on",
		"ntp_server",
		"auto_time",
	];

	/// What a networked board's mismatch may be and still be provisioned:
	/// its connectivity, which joining the box's network alone repairs.
	const NETWORK_FIXES: [&'static str; 9] = [
		"net.wifi_on:",
		"net.wifi_status:",
		"net.saved_networks:",
		"net.box_network:",
		"net.other_networks:",
		"net.global_addresses:",
		"net.wlan_subnet:",
		"net.gateway_routes:",
		"android.epoch:",
	];

	/// The changes that bring the board `capture` shows to `stock` joined to
	/// `network`, then install `apk` and open `url` if given, reached through
	/// `login`. Refuses a board that differs in anything provisioning does
	/// not change, ie its identity or the sealed invariants.
	pub fn plan(
		stock: &StockAndroid,
		capture: &Capture,
		network: Option<&NetworkLogin>,
		apk: Option<PathBuf>,
		url: Option<String>,
		login: Option<KioskLogin>,
	) -> Result<Vec<Self>> {
		let fixed = ["pkg.", "proc.", "android.home:"];
		let network_fix = |mismatch: &str| {
			network.is_some()
				&& (Self::NETWORK_FIXES
					.iter()
					.any(|prefix| mismatch.starts_with(prefix))
					|| Self::SETTINGS.iter().any(|key| {
						mismatch.starts_with(&format!("setting.{key}:"))
					}))
		};
		let unfixable = stock
			.evaluate(capture, network)
			.into_iter()
			.filter(|mismatch| {
				!fixed.iter().any(|prefix| mismatch.starts_with(prefix))
					&& !network_fix(mismatch)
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
		if let Some(network) = network {
			ops.extend(Self::join(capture, network));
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

	/// The changes that leave the board `capture` shows on `network` alone:
	/// the settings first, so the join is validated and timed by the box,
	/// then every other network forgotten, Wi-Fi on and the box's joined, again
	/// where the board holds no address on it.
	fn join(capture: &Capture, network: &NetworkLogin) -> Vec<Self> {
		let host = network.host.to_string();
		let mut ops = Self::SETTINGS
			.iter()
			.zip(["0", "0", "0", host.as_str(), "1"])
			.filter(|(key, value)| {
				capture.get(&format!("setting.{key}")) != Some(*value)
			})
			.map(|(key, value)| Self::SetGlobal {
				key: (*key).into(),
				value: value.into(),
			})
			.collect::<Vec<_>>();
		ops.extend(
			capture
				.get("net.other_networks")
				.unwrap_or_default()
				.split_whitespace()
				.map(|id| Self::ForgetNetwork(id.into())),
		);
		if capture.get("net.wifi_on") != Some("1") {
			ops.push(Self::EnableWifi);
		}
		// a board that saved the box but holds no address on it may have saved
		// a passphrase since changed, which joining again replaces
		if capture.get("net.box_network") != Some("match")
			|| capture.get("net.wlan_subnet") != Some(&*network.subnet())
		{
			ops.push(Self::JoinNetwork(network.clone()));
		}
		ops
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
			Self::SetGlobal { key, value } => {
				let number = !value.is_empty()
					&& value.chars().all(|ch| ch.is_ascii_digit());
				if !Self::SETTINGS.contains(&key.as_str())
					|| !(number || value.parse::<std::net::Ipv4Addr>().is_ok())
				{
					bevybail!(
						"`{key}` `{value}` is not a setting provisioning sets"
					);
				}
				shell(&["settings", "put", "global", key, value])
			}
			Self::ForgetNetwork(id) => {
				if id.is_empty() || !id.chars().all(|ch| ch.is_ascii_digit()) {
					bevybail!("`{id}` is not a network id");
				}
				shell(&["cmd", "wifi", "forget-network", id])
			}
			Self::EnableWifi => {
				shell(&["cmd", "wifi", "set-wifi-enabled", "enabled"])
			}
			Self::JoinNetwork(network) => {
				// single quoted, validated quote free by `NetworkLogin::new`
				let ssid = format!("'{}'", network.ssid.expose());
				let password = format!("'{}'", network.password.expose());
				shell(&[
					"cmd",
					"wifi",
					"connect-network",
					&ssid,
					"wpa2",
					&password,
				])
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
			Self::JoinNetwork(network) => command
				.with_secret(network.ssid.expose())
				.with_secret(network.password.expose()),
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
			Self::SetGlobal { key, value } => {
				write!(f, "set the global setting {key} to {value}")
			}
			Self::ForgetNetwork(id) => write!(f, "forget saved network {id}"),
			Self::EnableWifi => write!(f, "switch Wi-Fi on"),
			Self::JoinNetwork(network) => {
				write!(f, "join the box's network, the box at {}", network.host)
			}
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
		AndroidOp::plan(&stock, &capture, None, None, url.map(Into::into), None)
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
	fn joins_the_box_alone_settings_first() {
		let (stock, capture) = StockAndroid::pidgeot_fixture();
		let login = NetworkLogin::fixture();
		let ops =
			AndroidOp::plan(&stock, &capture, Some(&login), None, None, None)
				.unwrap();
		let set = |key: &str, value: &str| AndroidOp::SetGlobal {
			key: key.into(),
			value: value.into(),
		};
		ops.clone().xpect_eq(vec![
			set("captive_portal_mode", "0"),
			set("wifi_wakeup_enabled", "0"),
			set("wifi_networks_available_notification_on", "0"),
			set("ntp_server", "192.168.4.1"),
			AndroidOp::EnableWifi,
			AndroidOp::JoinNetwork(login),
		]);
		ops[5].args().unwrap().join(" ").xpect_eq(
			"shell cmd wifi connect-network 'beet-box' wpa2 'hunter2hunter2'",
		);
		AndroidOp::render(&ops, &AdbTransport::fixture("2"))
			.xpect_contains("join the box's network, the box at 192.168.4.1")
			.xpect_contains("connect-network '<redacted>' wpa2 '<redacted>'")
			.xnot()
			.xpect_contains("hunter2");
	}

	#[beet::test]
	fn forgets_a_learned_network() {
		let (stock, mut capture, login) =
			StockAndroid::pidgeot_networked_fixture();
		AndroidOp::plan(&stock, &capture, Some(&login), None, None, None)
			.unwrap()
			.xpect_empty();
		capture.insert("net.saved_networks", "2");
		capture.insert("net.other_networks", "3");
		capture.insert("net.gateway_routes", "1");
		AndroidOp::plan(&stock, &capture, Some(&login), None, None, None)
			.unwrap()
			.xpect_eq(vec![AndroidOp::ForgetNetwork("3".into())]);
	}

	/// A board that saved the box's network but is not on it joins again, its
	/// saved passphrase perhaps an old one.
	#[beet::test]
	fn rejoins_a_board_off_its_network() {
		let (stock, mut capture, login) =
			StockAndroid::pidgeot_networked_fixture();
		capture.insert("net.wlan_subnet", "");
		capture.insert("net.global_addresses", "0");
		AndroidOp::plan(&stock, &capture, Some(&login), None, None, None)
			.unwrap()
			.xpect_eq(vec![AndroidOp::JoinNetwork(login)]);
	}

	#[beet::test]
	fn refuses_a_tethering_or_offline_declared_board() {
		let (stock, mut capture, login) =
			StockAndroid::pidgeot_networked_fixture();
		AndroidOp::plan(&stock, &capture, None, None, None, None)
			.unwrap_err()
			.to_string()
			.xpect_contains("net.wifi_on");
		capture.insert("net.tethered", "1");
		AndroidOp::plan(&stock, &capture, Some(&login), None, None, None)
			.unwrap_err()
			.to_string()
			.xpect_contains("net.tethered");
		AndroidOp::SetGlobal {
			key: "adb_wifi_enabled".into(),
			value: "1".into(),
		}
		.args()
		.unwrap_err()
		.to_string()
		.xpect_contains("not a setting provisioning sets");
	}

	#[beet::test]
	fn refuses_a_proxy_without_its_page_or_by_name() {
		let (mut stock, capture) = StockAndroid::pidgeot_fixture();
		stock.kiosk = Some("org.beet.kiosk/.KioskActivity".into());
		AndroidOp::plan(&stock, &capture, None, None, None, Some(login()))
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
