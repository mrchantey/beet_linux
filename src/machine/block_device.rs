use beet::prelude::*;

/// This machine's block devices as `lsblk --pairs` lists them. Serials and
/// UUIDs are never read, so a card is named only by its path, size,
/// transport and model.
///
/// The pairs form is what fixtures are written in:
///
/// ```text
/// NAME="sdd" PATH="/dev/sdd" PKNAME="" TYPE="disk" SIZE="15931539456" RM="1" TRAN="usb" FSTYPE="" MOUNTPOINT="" VENDOR="Mass    " MODEL="Storage_Device"
/// ```
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct BlockDevices {
	/// Every disk and partition, in `lsblk` order.
	pub devices: Vec<BlockDevice>,
}

/// One disk or partition of [`BlockDevices`].
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct BlockDevice {
	/// The kernel name, ie `sdd1`.
	pub name: SmolStr,
	/// The device node, ie `/dev/sdd1`.
	pub path: SmolStr,
	/// The kernel name of the disk a partition is on.
	pub parent: Option<SmolStr>,
	/// `disk`, `part`, `crypt` and so on.
	pub kind: SmolStr,
	/// The size in bytes.
	pub size: u64,
	/// Whether the kernel reports removable media.
	pub removable: bool,
	/// The disk's transport, ie `usb`, `mmc` or `sata`, empty for a
	/// partition.
	pub transport: SmolStr,
	/// The filesystem, ie `vfat`, empty when none is recognized.
	pub fstype: SmolStr,
	/// Where the filesystem is mounted, if it is.
	pub mountpoint: Option<SmolStr>,
	/// The vendor and model the disk reports, ie `Mass Storage_Device`.
	pub model: SmolStr,
}

impl BlockDevices {
	/// The columns read, never a serial or UUID.
	const COLUMNS: &str =
		"NAME,PATH,PKNAME,TYPE,SIZE,RM,TRAN,FSTYPE,MOUNTPOINT,VENDOR,MODEL";

	/// The block devices on this machine now.
	pub async fn read() -> Result<Self> {
		ChildProcess::new("lsblk")
			.with_args(["--pairs", "--bytes", "--output", Self::COLUMNS])
			.run_async_stdout()
			.await?
			.xmap(|text| Self::parse(&text))
	}

	/// Devices in `lsblk --pairs` form, one per line.
	pub fn parse(text: &str) -> Result<Self> {
		text.lines()
			.filter(|line| !line.trim().is_empty())
			.map(BlockDevice::parse)
			.collect::<Result<Vec<_>>>()?
			.xmap(|devices| Self { devices })
			.xok()
	}

	/// The device at `path`, ie `/dev/sdd`.
	pub fn get(&self, path: &str) -> Option<&BlockDevice> {
		self.devices.iter().find(|device| device.path == path)
	}

	/// The partitions on `disk`.
	pub fn partitions(&self, disk: &BlockDevice) -> Vec<&BlockDevice> {
		self.devices
			.iter()
			.filter(|device| {
				device.kind == "part"
					&& device.parent.as_deref() == Some(&disk.name)
			})
			.collect()
	}
}

impl BlockDevice {
	/// The disk as a person recognizes it, ie
	/// `/dev/sdd, 14.8 GiB, usb, removable, Mass Storage_Device`.
	pub fn describe(&self) -> String {
		let transport = match self.transport.as_str() {
			"" => "no transport",
			transport => transport,
		};
		let removable = if self.removable { "removable" } else { "fixed" };
		format!(
			"{}, {}, {transport}, {removable}, {}",
			self.path,
			ByteSize(self.size),
			self.model
		)
	}

	/// Runs `func` over the filesystem's root on a mount of its own, read only
	/// where `read_only`, then unmounts it, flushing every write. Mounted
	/// through udisks as the user, and unmounted whether or not `func` fails.
	pub async fn with_mount<T>(
		&self,
		read_only: bool,
		func: impl FnOnce(&AbsPath) -> Result<T>,
	) -> Result<T> {
		let options: &[&str] =
			if read_only { &["--options", "ro"] } else { &[] };
		self.udisks("mount", options).run_async().await?;
		let output = self.mounted_at().await.and_then(|root| func(&root));
		Self::unmounted(output, self.unmount().await)
	}

	/// `output`, or why it failed and whether its unmount did too.
	fn unmounted<T>(output: Result<T>, unmount: Result<()>) -> Result<T> {
		match (output, unmount) {
			(output, Ok(())) => output,
			(Ok(_), Err(unmount)) => Err(unmount),
			(Err(error), Err(unmount)) => {
				bevybail!("{error}\nand it is still mounted: {unmount}")
			}
		}
	}

	/// Unmounts the filesystem through udisks, flushing every write.
	pub async fn unmount(&self) -> Result<()> {
		self.udisks("unmount", &[]).run_async().await?;
		Ok(())
	}

	/// Where the filesystem is mounted now, whatever it was when listed.
	async fn mounted_at(&self) -> Result<AbsPath> {
		let devices = BlockDevices::read().await?;
		let mountpoint = devices
			.get(&self.path)
			.and_then(|device| device.mountpoint.as_deref())
			.ok_or_else(|| bevyhow!("{} is not mounted", self.path))?;
		AbsPath::new(mountpoint)?.xok()
	}

	/// `udisksctl <verb>` on this device, never prompting for authorization.
	fn udisks(&self, verb: &str, options: &[&str]) -> ChildProcess {
		ChildProcess::new("udisksctl").with_args(
			[verb, "--no-user-interaction", "--block-device", &self.path]
				.into_iter()
				.chain(options.iter().copied()),
		)
	}

	fn parse(line: &str) -> Result<Self> {
		let fields = parse_pairs(line)?;
		let field = |key: &str| {
			fields
				.iter()
				.find(|(name, _)| name == key)
				.map(|(_, value)| value.trim())
				.unwrap_or_default()
		};
		let non_empty =
			|key: &str| Some(field(key)).filter(|value| !value.is_empty());
		Self {
			name: field("NAME").into(),
			path: field("PATH").into(),
			parent: non_empty("PKNAME").map(Into::into),
			kind: field("TYPE").into(),
			size: field("SIZE").parse().map_err(|_| {
				bevyhow!("malformed lsblk size `{}` in `{line}`", field("SIZE"))
			})?,
			removable: field("RM") == "1",
			transport: field("TRAN").into(),
			fstype: field("FSTYPE").into(),
			mountpoint: non_empty("MOUNTPOINT").map(Into::into),
			model: [field("VENDOR"), field("MODEL")]
				.into_iter()
				.filter(|part| !part.is_empty())
				.collect::<Vec<_>>()
				.join(" ")
				.into(),
		}
		.xok()
	}
}

/// `KEY="value"` pairs, each value unescaped from `lsblk`'s `\xNN`.
fn parse_pairs(line: &str) -> Result<Vec<(SmolStr, String)>> {
	let mut pairs = Vec::new();
	let mut rest = line.trim();
	while !rest.is_empty() {
		let Some((key, after)) = rest.split_once("=\"") else {
			bevybail!("malformed lsblk pair in `{line}`");
		};
		// lsblk escapes a quote within a value, so the next quote ends it
		let Some((value, after)) = after.split_once('"') else {
			bevybail!("unterminated lsblk value in `{line}`");
		};
		pairs.push((key.trim().into(), unescape(value)));
		rest = after.trim_start();
	}
	pairs.xok()
}

/// `value` with each `\xNN` escape decoded.
fn unescape(value: &str) -> String {
	let mut bytes = Vec::with_capacity(value.len());
	let raw = value.as_bytes();
	let mut i = 0;
	while i < raw.len() {
		let escaped = raw.get(i..i + 4).and_then(|slice| {
			let hex = slice.strip_prefix(b"\\x")?;
			u8::from_str_radix(core::str::from_utf8(hex).ok()?, 16).ok()
		});
		match escaped {
			Some(byte) => {
				bytes.push(byte);
				i += 4;
			}
			None => {
				bytes.push(raw[i]);
				i += 1;
			}
		}
	}
	String::from_utf8_lossy(&bytes).into_owned()
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet::prelude::*;

	#[beet::test]
	fn parses_the_pairs_form() {
		let devices = BlockDevices::parse(concat!(
			"NAME=\"sdd\" PATH=\"/dev/sdd\" PKNAME=\"\" TYPE=\"disk\" SIZE=\"15931539456\" RM=\"1\" TRAN=\"usb\" FSTYPE=\"\" MOUNTPOINT=\"\" VENDOR=\"Mass    \" MODEL=\"Storage_Device\"\n",
			"NAME=\"sdd1\" PATH=\"/dev/sdd1\" PKNAME=\"sdd\" TYPE=\"part\" SIZE=\"15930490880\" RM=\"1\" TRAN=\"\" FSTYPE=\"vfat\" MOUNTPOINT=\"/run/media/me/a\\x20b\" VENDOR=\"\" MODEL=\"\"\n",
		))
		.unwrap();
		let disk = devices.get("/dev/sdd").unwrap();
		disk.describe().xpect_eq(
			"/dev/sdd, 14.8 GiB, usb, removable, Mass Storage_Device",
		);
		let partitions = devices.partitions(disk);
		partitions.len().xpect_eq(1);
		partitions[0]
			.mountpoint
			.as_deref()
			.xpect_eq(Some("/run/media/me/a b"));
		BlockDevices::parse("NAME=\"sdd")
			.unwrap_err()
			.to_string()
			.xpect_contains("unterminated");
	}

	#[beet::test]
	fn an_unmount_never_hides_what_failed() {
		let failed = |text: &str| -> Result<()> { bevybail!("{text}") };
		BlockDevice::unmounted(Ok(1), Ok(())).unwrap().xpect_eq(1);
		BlockDevice::unmounted(Ok(1), failed("busy"))
			.unwrap_err()
			.to_string()
			.xpect_contains("busy");
		BlockDevice::unmounted(failed("no space"), failed("busy"))
			.unwrap_err()
			.to_string()
			.xpect_contains("no space")
			.xpect_contains("still mounted: busy");
	}

	#[beet::test]
	fn mounts_through_udisks() {
		let partition = BlockDevice {
			path: "/dev/sdd1".into(),
			..default()
		};
		partition.udisks("mount", &["--options", "ro"]).to_string().xpect_eq(
			"udisksctl mount --no-user-interaction --block-device /dev/sdd1 --options ro",
		);
		partition.udisks("unmount", &[]).to_string().xpect_eq(
			"udisksctl unmount --no-user-interaction --block-device /dev/sdd1",
		);
	}
}
