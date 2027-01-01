use beet::prelude::*;

/// A USB Ethernet adapter on this machine, read from sysfs and `ip`: the link a
/// netboot board is cabled to. Its MAC address is never read.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct UsbEthernet {
	/// The interface name, ie `enp0s20f0u1u2`.
	pub interface: SmolStr,
	/// The kernel driver, ie `r8152`.
	pub driver: SmolStr,
	/// Whether the cable carries a link, ie the board is powered.
	pub carrier: bool,
	/// Whether the kernel forwards IPv4 packets arriving on it.
	pub forwarding: bool,
	/// Its IPv4 addresses with their prefix, ie `10.53.14.1/24`.
	pub addresses: Vec<SmolStr>,
}

impl UsbEthernet {
	/// Where the kernel lists every network interface.
	const SYSFS: &str = "/sys/class/net";

	/// The one USB Ethernet adapter, or the named `interface`, refusing
	/// none, several, or a named interface that is not one.
	pub async fn find(interface: Option<&str>) -> Result<Self> {
		let adapters = Self::all().await?;
		let names = || {
			adapters
				.iter()
				.map(|adapter| adapter.interface.as_str())
				.collect::<Vec<_>>()
				.join(", ")
		};
		match (interface, adapters.as_slice()) {
			(Some(interface), adapters) => adapters
				.iter()
				.find(|adapter| adapter.interface == interface)
				.cloned()
				.ok_or_else(|| {
					bevyhow!(
						"`{interface}` is not a USB Ethernet adapter, found: {}",
						names()
					)
				}),
			(None, [adapter]) => adapter.clone().xok(),
			(None, []) => bevybail!("no USB Ethernet adapter is plugged in"),
			(None, _) => bevybail!(
				"several USB Ethernet adapters, name one with --interface: {}",
				names()
			),
		}
	}

	/// Every wired USB network interface on this machine now.
	pub async fn all() -> Result<Vec<Self>> {
		let mut adapters = Vec::new();
		for dir in ReadDir::dirs(Self::SYSFS)? {
			let read = |file: &str| {
				fs_ext::read_to_string(dir.join(file))
					.map(|text| text.trim().to_string())
					.unwrap_or_default()
			};
			let uevent = env_ext::parse_dotenv(&read("device/uevent"));
			let field = |name: &str| {
				uevent
					.iter()
					.find(|(key, _)| key == name)
					.map(|(_, value)| value.to_string())
					.unwrap_or_default()
			};
			// `type` 1 is Ethernet, and a wireless interface has a
			// `wireless` folder
			let is_usb_ethernet = read("type") == "1"
				&& field("DEVTYPE") == "usb_interface"
				&& !dir.join("wireless").exists();
			if !is_usb_ethernet {
				continue;
			}
			let interface =
				dir.file_name().unwrap_or_default().to_string_lossy();
			adapters.push(Self {
				driver: field("DRIVER").into(),
				// reading `carrier` fails while the interface is down
				carrier: read("carrier") == "1",
				forwarding: fs_ext::read_to_string(format!(
					"/proc/sys/net/ipv4/conf/{interface}/forwarding"
				))?
				.trim() == "1",
				addresses: Self::addresses(&interface).await?,
				interface: interface.into(),
			});
		}
		adapters.xok()
	}

	/// The IPv4 addresses `ip -brief` lists for `interface`.
	async fn addresses(interface: &str) -> Result<Vec<SmolStr>> {
		ChildProcess::new("ip")
			.with_args(["-brief", "-4", "address", "show", "dev", interface])
			.run_async_stdout()
			.await?
			.split_whitespace()
			// the interface name, then its state
			.skip(2)
			.map(SmolStr::new)
			.collect::<Vec<_>>()
			.xok()
	}

	/// Whether this machine forwards IPv4 between any interfaces.
	pub fn is_forwarding() -> Result<bool> {
		fs_ext::read_to_string("/proc/sys/net/ipv4/ip_forward")?
			.trim()
			.xmap(|value| value == "1")
			.xok()
	}

	/// The adapter as one line, ie
	/// `enp0s20f0u1u2 (r8152), carrier, 10.53.14.1/24, not forwarding`.
	pub fn describe(&self) -> String {
		let carrier = if self.carrier {
			"carrier"
		} else {
			"no carrier"
		};
		let addresses = match self.addresses.is_empty() {
			true => "no address".to_string(),
			false => self.addresses.join(" "),
		};
		let forwarding = if self.forwarding {
			"FORWARDING"
		} else {
			"not forwarding"
		};
		format!(
			"{} ({}), {carrier}, {addresses}, {forwarding}",
			self.interface, self.driver
		)
	}
}
