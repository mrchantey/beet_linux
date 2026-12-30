use crate::prelude::*;
use beet::prelude::*;

/// Reads everything a netboot depends on, writing nothing: the adapter's
/// carrier, address and forwarding, the server's forwarding, the netboot
/// unit and TFTP root, and the candidate card by size, transport and
/// removable flag with its partitions and files, a refused one too. A card not mounted is
/// read from a read only mount. A missing piece is reported, not refused.
#[action(exchange)]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
pub async fn NetbootInspect(
	/// The adapter's interface, when several USB Ethernet adapters are
	/// plugged in.
	#[param]
	interface: Option<String>,
	/// The card's disk, ie `/dev/sdd`, when several removable disks are
	/// plugged in.
	#[param]
	device: Option<String>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let manifest = BoardManifest::of(&cx.caller, None).await?;
	let server = NetbootServer::of(&cx.caller).await?;
	let board = manifest.board();
	let adapter = UsbEthernet::find(interface.as_deref()).await.map_or_else(
		|err| format!("none: {err}"),
		|adapter| adapter.describe(),
	);
	let forwarding = match UsbEthernet::is_forwarding()? {
		true => "ON, the server routes between interfaces",
		false => "off",
	};
	let root = std::path::Path::new(server.tftp_root.as_str());
	let tftp_root = match fs_ext::is_dir(root) {
		true => {
			format!(
				"{}, {} files",
				server.tftp_root,
				ReadDir::files(root)?.len()
			)
		}
		false => format!("{} missing", server.tftp_root),
	};
	let card = NetbootCard::inspect(device.as_deref()).await?;
	format!(
		"adapter    {adapter}\nforwarding {forwarding}\nunit       {} {}\ntftp root  {tftp_root}\n{card}",
		NetbootServer::unit(board),
		NetbootServer::unit_state(board).await?,
	)
	.xok()
}
