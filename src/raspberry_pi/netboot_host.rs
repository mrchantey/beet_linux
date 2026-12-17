use crate::prelude::*;
use beet::prelude::*;
use std::net::Ipv4Addr;

/// The host side of a board's network boot: the address the host takes on
/// the USB Ethernet adapter and the TFTP root it serves, both set up once by
/// the board's reviewed `netboot-setup.sh`, printed by [`NetbootSetup`].
///
/// Authored around the board's verbs, which resolve it by ancestry:
///
/// ```bsx
/// <NetbootHost tftp_root="/srv/tftp/rpi3" address="10.53.14.1">
/// 	<slot/>
/// </NetbootHost>
/// ```
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component)]
pub struct NetbootHost {
	/// The folder dnsmasq serves over TFTP, owned by the user and outside
	/// their home, which the sandboxed dnsmasq cannot read.
	pub tftp_root: SmolStr,
	/// The host's private IPv4 address on the adapter, on a `/24` whose
	/// `.100` to `.199` the board leases from.
	pub address: SmolStr,
}

impl NetbootHost {
	/// The nearest [`NetbootHost`] above `entity`, validated.
	pub async fn of(entity: &AsyncEntity) -> Result<Self> {
		let host = entity
			.with_state::<AncestorQuery<&Self>, _>(|entity, hosts| {
				hosts.get(entity).cloned()
			})
			.await??;
		host.validate()?;
		host.xok()
	}

	/// The systemd unit running dnsmasq for `board`, installed by its
	/// `netboot-setup.sh`.
	pub fn unit(board: &Board) -> String {
		format!("beet-{}-netboot.service", board.name)
	}

	/// The board's reviewed root setup script.
	pub fn setup_script(board: &Board) -> Result<WsPath> {
		WsPath::new("boards")?
			.try_join(&board.name)?
			.try_join("netboot-setup.sh")
	}

	/// Refuses an address that is not a private IPv4 host below `.100`, or
	/// a TFTP root that is relative or under `/home`.
	pub fn validate(&self) -> Result<()> {
		let address = self.ipv4()?;
		if !address.is_private() || !(1..100).contains(&address.octets()[3]) {
			bevybail!(
				"netboot address `{}` is not a private IPv4 host from .1 to .99",
				self.address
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

	/// The first and last address the board may lease.
	pub fn dhcp_range(&self) -> Result<(Ipv4Addr, Ipv4Addr)> {
		let [a, b, c, _] = self.ipv4()?.octets();
		(Ipv4Addr::new(a, b, c, 100), Ipv4Addr::new(a, b, c, 199)).xok()
	}

	fn ipv4(&self) -> Result<Ipv4Addr> {
		self.address.parse::<Ipv4Addr>().map_err(|_| {
			bevyhow!(
				"netboot address `{}` is not an IPv4 address",
				self.address
			)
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
		let interface = &adapter.interface;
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
  - a NetworkManager connection giving {interface} {address}/24 alone: no gateway, DNS, sharing or IPv6
  - dnsmasq as {unit}, only while {interface} is plugged in, sandboxed as its own user:
    DHCP {first} to {last} with no router or DNS, and TFTP from {root}, on {interface} alone
  - ufw allowing DHCP and TFTP in on {interface} alone, when ufw is active
  - {root} owned by you, filled by {name}/serve
  - IPv4 forwarding checked off, never changed

run:
{dnsmasq}  sudo {script} install {interface} {address} {root}

undo:
  sudo {script} remove {interface} {root}
"
		)
		.xok()
	}
}

/// Prints the board's one-time root setup for its netboot, the reviewed
/// `netboot-setup.sh`, and the command that runs it for the adapter found.
/// Never runs it: root stays with the operator.
#[action(route = "setup")]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
pub async fn NetbootSetup(
	/// The adapter's interface, when several USB Ethernet adapters are
	/// plugged in.
	#[param]
	interface: Option<String>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let manifest = BoardManifest::of(&cx.caller).await?;
	let adapter = UsbEthernet::find(interface.as_deref()).await?;
	NetbootHost::of(&cx.caller)
		.await?
		.render_setup(manifest.board(), &adapter)
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet::prelude::*;

	fn host(address: &str, tftp_root: &str) -> NetbootHost {
		NetbootHost {
			tftp_root: tftp_root.into(),
			address: address.into(),
		}
	}

	#[beet::test]
	fn refuses_a_public_or_leased_address() {
		host("10.53.14.1", "/srv/tftp/rpi3").validate().unwrap();
		host("8.8.8.1", "/srv/tftp/rpi3")
			.validate()
			.unwrap_err()
			.to_string()
			.xpect_contains("private");
		host("10.53.14.150", "/srv/tftp/rpi3")
			.validate()
			.unwrap_err()
			.to_string()
			.xpect_contains(".99");
		host("10.53.14.1", "/home/me/tftp")
			.validate()
			.unwrap_err()
			.to_string()
			.xpect_contains("outside /home");
	}

	#[beet::test]
	fn the_setup_script_installs_the_unit_serve_follows() {
		let board = Board {
			name: "rpi3".into(),
			platform: Platform::LinuxArm64,
			boot: BootMethod::RpiNetboot,
			ram_mib: 1024,
			console: "ttyS1".into(),
			data_device: None,
			soc: Some("bcm2837".into()),
		};
		let script = NetbootHost::setup_script(&board).unwrap();
		fs_ext::read_to_string(AbsPath::workspace_root().join(script.as_str()))
			.unwrap()
			.xpect_contains(&NetbootHost::unit(&board));
	}
}
