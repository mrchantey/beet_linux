use crate::prelude::*;
use beet::prelude::*;
use std::net::Ipv4Addr;

/// The server side of a board's network boot: the address the server takes on
/// the USB Ethernet adapter and the TFTP root it serves, both set up once by
/// the board's reviewed `netboot-setup.sh`, printed by [`NetbootSetup`].
///
/// Authored around the board's verbs, which resolve it by ancestry:
///
/// ```bsx
/// <NetbootServer tftp_root="/srv/tftp/rpi3" address="10.53.14.1" board_address="10.53.14.2" largest_file=54062772>
/// 	<slot/>
/// </NetbootServer>
/// ```
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component)]
pub struct NetbootServer {
	/// The folder dnsmasq serves over TFTP, owned by the user and outside
	/// their home, which the sandboxed dnsmasq cannot read.
	pub tftp_root: SmolStr,
	/// The server's private IPv4 address on the adapter, on a `/24` whose
	/// `.100` to `.199` the board's firmware leases from.
	pub address: SmolStr,
	/// The address the board's own kernel takes on that `/24`, given on its
	/// command line, so this machine knows where to reach it.
	pub board_address: SmolStr,
	/// The bytes of the largest file the board's firmware is known to load,
	/// any larger refused before the TFTP root is touched. A firmware that
	/// stops within a file runs no watchdog, so only a hand on the board's
	/// power brings it back. None where no limit is known.
	pub largest_file: Option<u64>,
}

impl NetbootServer {
	/// The nearest [`NetbootServer`] above `entity`, validated.
	pub async fn of(entity: &AsyncEntity) -> Result<Self> {
		let server = entity
			.with_state::<AncestorQuery<&Self>, _>(|entity, servers| {
				servers.get(entity).cloned()
			})
			.await??;
		server.validate()?;
		server.xok()
	}

	/// The systemd unit running dnsmasq for `board`, installed by its
	/// `netboot-setup.sh`.
	pub fn unit(board: &Board) -> String {
		format!("beet-{}-netboot.service", board.name)
	}

	/// The name the board's setup gives its adapter on every USB port,
	/// ie `beet-rpi3`, since a USB interface's own name is its port path.
	pub fn interface(board: &Board) -> Result<String> {
		let name = format!("beet-{}", board.name);
		// the kernel's IFNAMSIZ less its terminator
		if name.len() > 15 {
			bevybail!(
				"interface `{name}` is over 15 bytes, shorten the board's name"
			);
		}
		name.xok()
	}

	/// The board's reviewed root setup script.
	pub fn setup_script(board: &Board) -> Result<WsPath> {
		WsPath::new("boards")?
			.try_join(&board.name)?
			.try_join("netboot-setup.sh")
	}

	/// Refuses either address if it is not a private IPv4 host below `.100`,
	/// the two if they are one or off a shared `/24`, or a TFTP root that is
	/// relative or under `/home`.
	pub fn validate(&self) -> Result<()> {
		let (server, board) = (self.ipv4()?, self.board_ipv4()?);
		for address in [server, board] {
			if !address.is_private() || !(1..100).contains(&address.octets()[3])
			{
				bevybail!(
					"netboot address `{address}` is not a private IPv4 host from .1 to .99"
				);
			}
		}
		if server == board || server.octets()[..3] != board.octets()[..3] {
			bevybail!(
				"the board's address `{board}` is not another host on the /24 of `{server}`"
			);
		}
		if !self.tftp_root.starts_with('/')
			|| self.tftp_root.starts_with("/home")
			|| self.tftp_root.contains("..")
		{
			bevybail!(
				"TFTP root `{}` is not an absolute folder outside /home",
				self.tftp_root
			);
		}
		Ok(())
	}

	/// Refuses while this machine forwards what arrives on the board's
	/// adapter, so it never routes for the board.
	pub async fn refuse_forwarding(&self) -> Result<()> {
		self.check_forwarding(&UsbEthernet::all().await?)
	}

	fn check_forwarding(&self, adapters: &[UsbEthernet]) -> Result<()> {
		let is_link = |adapter: &&UsbEthernet| {
			adapter.addresses.iter().any(|address| {
				address.split('/').next() == Some(self.address.as_str())
			})
		};
		match adapters
			.iter()
			.filter(is_link)
			.find(|adapter| adapter.forwarding)
		{
			Some(adapter) => bevybail!(
				"refused: this machine would route for the board, turn forwarding off on its adapter: {}",
				adapter.describe()
			),
			None => Ok(()),
		}
	}

	/// The first and last address the board may lease.
	pub fn dhcp_range(&self) -> Result<(Ipv4Addr, Ipv4Addr)> {
		let [a, b, c, _] = self.ipv4()?.octets();
		(Ipv4Addr::new(a, b, c, 100), Ipv4Addr::new(a, b, c, 199)).xok()
	}

	/// This machine's address on the adapter.
	pub fn ipv4(&self) -> Result<Ipv4Addr> { Self::parse_ipv4(&self.address) }

	/// The board's address once its own kernel runs.
	pub fn board_ipv4(&self) -> Result<Ipv4Addr> {
		Self::parse_ipv4(&self.board_address)
	}

	fn parse_ipv4(address: &str) -> Result<Ipv4Addr> {
		address.parse::<Ipv4Addr>().map_err(|_| {
			bevyhow!("netboot address `{address}` is not an IPv4 address")
		})
	}

	/// `systemctl is-active` for the board's unit, ie `active`.
	pub async fn unit_state(board: &Board) -> Result<String> {
		ChildProcess::new("systemctl")
			.with_args(["is-active", Self::unit(board).as_str()])
			.run_async_unchecked()
			.await?
			.stdout
			.xmap(|stdout| String::from_utf8_lossy(&stdout).trim().to_string())
			.xok()
	}

	/// The setup as a person reviews it, then the commands that install and
	/// remove it for `adapter`.
	pub fn render_setup(
		&self,
		board: &Board,
		adapter: &UsbEthernet,
	) -> Result<String> {
		let script =
			AbsPath::workspace_root().join(Self::setup_script(board)?.as_str());
		if !fs_ext::exists(&script)? {
			bevybail!("board `{}` has no {script}", board.name);
		}
		let (first, last) = self.dhcp_range()?;
		let adapter = &adapter.interface;
		let interface = Self::interface(board)?;
		let unit = Self::unit(board);
		let root = &self.tftp_root;
		let address = &self.address;
		let name = &board.name;
		let dnsmasq = match fs_ext::exists("/usr/bin/dnsmasq")? {
			true => String::new(),
			false => "  sudo pacman -S --needed dnsmasq\n".into(),
		};
		format!(
			"the one-time root setup, reviewed in {script}:
  - {adapter} named {interface} on every USB port, by a systemd .link matching its hardware address, kept in /etc
  - a NetworkManager connection giving {interface} {address}/24 alone: no gateway, DNS, sharing or IPv6,
    kept through a lost carrier while the board resets its Ethernet between boot stages
  - dnsmasq as {unit}, only while {interface} is plugged in, sandboxed as its own user:
    DHCP {first} to {last} with no router or DNS, and TFTP from {root}, on {interface} alone
  - ufw allowing DHCP and TFTP in on {interface} alone, when ufw is active
  - {root} owned by you, filled by {name}/serve
  - IPv4 forwarding checked off, never changed

run:
{dnsmasq}  sudo {script} install {adapter} {address} {first} {last} {root}

undo:
  sudo {script} remove
"
		)
		.xok()
	}
}

/// Prints the board's one-time root setup for its netboot, the reviewed
/// `netboot-setup.sh`, and the command that runs it for the adapter found.
/// Never runs it: root stays with the operator.
#[action(exchange)]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
pub async fn NetbootSetup(
	/// The adapter's interface, when several USB Ethernet adapters are
	/// plugged in.
	#[param]
	interface: Option<String>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let manifest = BoardManifest::of(&cx.caller, None).await?;
	let adapter = UsbEthernet::find(interface.as_deref()).await?;
	NetbootServer::of(&cx.caller)
		.await?
		.render_setup(manifest.board(), &adapter)
}

#[cfg(test)]
mod test {
	use super::super::test_fixture;
	use crate::prelude::*;
	use beet::prelude::*;

	fn server(address: &str, tftp_root: &str) -> NetbootServer {
		NetbootServer {
			tftp_root: tftp_root.into(),
			address: address.into(),
			..test_fixture::server()
		}
	}

	#[beet::test]
	fn refuses_a_public_or_leased_address() {
		server("10.53.14.1", "/srv/tftp/rpi3").validate().unwrap();
		server("8.8.8.1", "/srv/tftp/rpi3")
			.validate()
			.unwrap_err()
			.to_string()
			.xpect_contains("private");
		server("10.53.14.150", "/srv/tftp/rpi3")
			.validate()
			.unwrap_err()
			.to_string()
			.xpect_contains(".99");
		server("10.53.14.1", "/home/me/tftp")
			.validate()
			.unwrap_err()
			.to_string()
			.xpect_contains("outside /home");
	}

	#[beet::test]
	fn refuses_a_board_off_the_hosts_link() {
		for board_address in ["10.53.14.1", "10.53.15.2"] {
			NetbootServer {
				board_address: board_address.into(),
				..server("10.53.14.1", "/srv/tftp/rpi3")
			}
			.validate()
			.unwrap_err()
			.to_string()
			.xpect_contains("not another host");
		}
	}

	#[beet::test]
	fn refuses_an_adapter_that_forwards() {
		let adapter = |address: &str, forwarding| UsbEthernet {
			interface: "beet-rpi3".into(),
			forwarding,
			addresses: vec![address.into()],
			..default()
		};
		let server = server("10.53.14.1", "/srv/tftp/rpi3");
		// another adapter's forwarding is no way off the board's link
		server
			.check_forwarding(&[
				adapter("10.53.14.1/24", false),
				adapter("10.53.14.10/24", true),
			])
			.unwrap();
		server
			.check_forwarding(&[adapter("10.53.14.1/24", true)])
			.unwrap_err()
			.to_string()
			.xpect_contains("beet-rpi3");
	}

	#[beet::test]
	fn the_setup_is_told_the_range_leased() {
		let adapter = UsbEthernet {
			interface: "enp0s20f0u1u2".into(),
			..default()
		};
		test_fixture::server()
			.render_setup(&test_fixture::board(), &adapter)
			.unwrap()
			.xpect_contains("DHCP 10.53.14.100 to 10.53.14.199")
			.xpect_contains(
				"install enp0s20f0u1u2 10.53.14.1 10.53.14.100 10.53.14.199 /srv/tftp/rpi3",
			);
	}

	#[beet::test]
	fn the_setup_script_installs_what_the_routes_read() {
		let board = test_fixture::board();
		let script = NetbootServer::setup_script(&board).unwrap();
		fs_ext::read_to_string(AbsPath::workspace_root().join(script.as_str()))
			.unwrap()
			.xpect_contains(&NetbootServer::unit(&board))
			.xpect_contains(&format!(
				"name={}\n",
				NetbootServer::interface(&board).unwrap()
			))
			.xpect_contains("systemd-escape --path --suffix=device");
		// a device unit's name escapes the interface's dashes, so the unit
		// binds to the name the script escapes, never the interface
		let unit = script
			.parent()
			.unwrap()
			.try_join(&NetbootServer::unit(&board))
			.unwrap();
		fs_ext::read_to_string(AbsPath::workspace_root().join(unit.as_str()))
			.unwrap()
			.xpect_contains("BindsTo=@DEVICE@\n")
			.xpect_contains("WantedBy=@DEVICE@\n")
			.xnot()
			.xpect_contains("net-devices-@INTERFACE@");
	}
}
