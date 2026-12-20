use crate::prelude::*;
use beet::prelude::*;

/// Reads the board's stock Android over its one USB ADB transport and checks
/// it against the board's [`StockAndroid`] and the sealed invariants, joined
/// to its [`BoxNetwork`] alone with its clock set from the box, or held
/// offline without one.
///
/// Every device command is a read: nothing is installed, set, mapped or
/// rebooted. A mismatch exits non-zero, naming each difference.
#[action(route = "inspect")]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
pub async fn Inspect(
	/// List every captured value, not only the summary.
	#[param]
	full: bool,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let stock = StockAndroid::of(&cx.caller).await?;
	let network = NetworkLogin::of(&cx.caller).await?;
	let capture = Capture::collect(&stock, network.as_ref()).await?;
	let mismatches = stock.evaluate(&capture, network.as_ref());
	if !mismatches.is_empty() {
		bevybail!(
			"the board does not match its stock profile:\n{}",
			mismatches.join("\n")
		);
	}
	if full {
		return capture.to_lines().xok();
	}
	let summary = [
		"prop.ro.build.display.id",
		"boot.storagemedia",
		"android.boot_count",
		"android.home",
		"android.webview",
		"net.wifi_on",
		"net.box_network",
	]
	.iter()
	.map(|key| format!("{key}={}\n", capture.get(key).unwrap_or_default()))
	.collect::<String>();
	format!("{summary}match\n").xok()
}
