use crate::prelude::*;
use beet::prelude::*;

/// Writes the board's pinned `bootcode.bin` to an identified SD card's FAT
/// partition, the one write a netboot card ever takes: with it alone the
/// BootROM's second stage boots everything after over the network.
///
/// Without `--execute` it only names the card by size and transport, its
/// files and the one write. It refuses a fixed disk, a card with more or
/// fewer than one FAT partition, and a card holding anything but an older
/// `bootcode.bin`. `--execute` writes, unmounts to flush, and reads the
/// file back by hash.
#[action(route = "netboot-card")]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
pub async fn NetbootCard(
	/// Write and read back. Without it the route only names the card, its
	/// files and the one write.
	#[param]
	execute: bool,
	/// The card's disk, ie `/dev/sdd`, when several removable disks are
	/// plugged in.
	#[param]
	device: Option<String>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let bootcode = BoardManifest::of(&cx.caller)
		.await?
		.source(SourceRole::BootCode)
		.cloned()
		.ok_or_else(|| bevyhow!("the board pins no BootCode source"))?;
	let card = NetbootCardTarget::read(device.as_deref()).await?;
	let write = card.plan_write(&bootcode)?;
	if !execute {
		return format!(
			"{}{}dry run: nothing written, run again with --execute to write\n",
			card.describe(),
			write.describe(&bootcode)
		)
		.xok();
	}
	card.execute(&bootcode, write).await
}

/// The one SD card a netboot card is written to, its one FAT partition and
/// the files on it.
#[derive(Debug, Clone, PartialEq)]
pub struct NetbootCardTarget {
	disk: BlockDevice,
	partition: BlockDevice,
	files: Vec<CardFile>,
}

/// A file or folder on a card, by its path from the partition's root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardFile {
	/// The path from the partition's root, ie `bootcode.bin`.
	pub path: SmolStr,
	/// The sha256 of a `bootcode.bin`, the one file whose content matters.
	pub sha256: Option<SmolStr>,
}

/// What writing a netboot card does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardWrite {
	/// Write the pinned `bootcode.bin`, over an older one if present.
	Bootcode,
	/// Nothing, the card already holds the pinned `bootcode.bin`.
	Current,
}

impl NetbootCardTarget {
	/// The file the card holds.
	const BOOTCODE: &str = "bootcode.bin";

	/// The card on this host now, its files read from a read only mount if
	/// it is not mounted already.
	pub async fn read(device: Option<&str>) -> Result<Self> {
		let devices = BlockDevices::read().await?;
		let (disk, partition) = Self::select(&devices, device)?;
		let files = match &partition.mountpoint {
			Some(mountpoint) => Self::files(mountpoint)?,
			None => {
				partition.mount(true).await?;
				let files = Self::mountpoint(&partition)
					.await
					.and_then(|mountpoint| Self::files(&mountpoint));
				partition.unmount().await?;
				files?
			}
		};
		Self {
			disk,
			partition,
			files,
		}
		.xok()
	}

	/// The card among `devices`, or the disk named by `device`, with its
	/// one FAT partition, refusing a fixed disk, no card or several, and a
	/// card without exactly one FAT partition.
	pub fn select(
		devices: &BlockDevices,
		device: Option<&str>,
	) -> Result<(BlockDevice, BlockDevice)> {
		let is_card = |disk: &BlockDevice| {
			disk.removable && ["usb", "mmc"].contains(&disk.transport.as_str())
		};
		let disk = match device {
			Some(path) => {
				let Some(disk) =
					devices.get(path).filter(|disk| disk.kind == "disk")
				else {
					bevybail!("refused: {path} is not a disk");
				};
				if !is_card(disk) {
					bevybail!(
						"refused: {} is not a removable usb or mmc disk",
						disk.describe()
					);
				}
				disk
			}
			None => {
				let cards = devices
					.devices
					.iter()
					.filter(|disk| disk.kind == "disk" && is_card(disk))
					.collect::<Vec<_>>();
				match cards.as_slice() {
					[disk] => *disk,
					[] => bevybail!(
						"no card: no removable usb or mmc disk is plugged in"
					),
					cards => bevybail!(
						"several removable disks, name one with --device:\n{}",
						cards
							.iter()
							.map(|disk| format!("  {}\n", disk.describe()))
							.collect::<String>()
					),
				}
			}
		};
		let partition = match devices.partitions(disk).as_slice() {
			[partition] => *partition,
			partitions => bevybail!(
				"refused: {} has {} partitions, a netboot card has one FAT partition",
				disk.describe(),
				partitions.len()
			),
		};
		if partition.fstype != "vfat" {
			bevybail!(
				"refused: {} is `{}`, a netboot card's partition is FAT",
				partition.path,
				partition.fstype
			);
		}
		(disk.clone(), partition.clone()).xok()
	}

	/// What writing `bootcode` does, refusing a card holding anything but a
	/// `bootcode.bin`. FAT names ignore case, so `BOOTCODE.BIN` is one too.
	pub fn plan_write(&self, bootcode: &ImageSource) -> Result<CardWrite> {
		if let Some(other) = self
			.files
			.iter()
			.find(|file| !file.path.eq_ignore_ascii_case(Self::BOOTCODE))
		{
			bevybail!(
				"refused: the card holds `{}`, a netboot card holds bootcode.bin alone; reformat it or use another card",
				other.path
			);
		}
		match self.files.first().and_then(|file| file.sha256.as_deref()) {
			Some(sha256) if Some(sha256) == bootcode.sha256.as_deref() => {
				CardWrite::Current
			}
			_ => CardWrite::Bootcode,
		}
		.xok()
	}

	/// The card, its partition and its files, one line each.
	pub fn describe(&self) -> String {
		let mounted = match &self.partition.mountpoint {
			Some(mountpoint) => format!("mounted at {mountpoint}"),
			None => "not mounted".into(),
		};
		let files = match self.files.is_empty() {
			true => "none".to_string(),
			false => self
				.files
				.iter()
				.map(|file| match &file.sha256 {
					Some(sha256) => format!("{} (sha256 {sha256})", file.path),
					None => file.path.to_string(),
				})
				.collect::<Vec<_>>()
				.join(", "),
		};
		format!(
			"card       {}\npartition  {}, {}, {mounted}\nfiles      {files}\n",
			self.disk.describe(),
			self.partition.path,
			self.partition.fstype,
		)
	}

	/// Writes `bootcode` as `write` plans, unmounting to flush and reading it
	/// back from a fresh read only mount, then leaves the card unmounted.
	async fn execute(
		&self,
		bootcode: &ImageSource,
		write: CardWrite,
	) -> Result<String> {
		let mut log = self.describe();
		if write == CardWrite::Current {
			log.push_str(
				"nothing written: the card holds the pinned bootcode.bin\n",
			);
			return log.xok();
		}
		let bytes = fs_ext::read(bootcode.fetch().await?)?;
		if self.partition.mountpoint.is_some() {
			self.partition.unmount().await?;
		}
		// 1. write on a fresh mount, then unmount to flush
		self.partition.mount(false).await?;
		let written =
			Self::mountpoint(&self.partition)
				.await
				.and_then(|mountpoint| {
					fs_ext::write(
						AbsPath::new(mountpoint.as_str())?.join(Self::BOOTCODE),
						&bytes,
					)?
					.xok()
				});
		self.partition.unmount().await?;
		written?;
		log.push_str(&format!(
			"wrote      bootcode.bin, {} bytes\n",
			bytes.len()
		));
		// 2. read back from the card itself, not the page cache
		self.partition.mount(true).await?;
		let read_back =
			Self::mountpoint(&self.partition)
				.await
				.and_then(|mountpoint| {
					fs_ext::read(
						AbsPath::new(mountpoint.as_str())?.join(Self::BOOTCODE),
					)?
					.xok()
				});
		self.partition.unmount().await?;
		bootcode.verify(&read_back?)?;
		log.push_str(&format!(
			"read back  sha256 {}, the pin\nthe card is unmounted and ready for the board\n",
			bootcode.sha256.as_deref().unwrap_or_default()
		));
		log.xok()
	}

	/// Where `partition` is mounted now.
	async fn mountpoint(partition: &BlockDevice) -> Result<SmolStr> {
		BlockDevices::read()
			.await?
			.get(&partition.path)
			.and_then(|device| device.mountpoint.clone())
			.ok_or_else(|| bevyhow!("{} is not mounted", partition.path))
	}

	/// Every file and folder under `mountpoint`, hashing a `bootcode.bin`.
	fn files(mountpoint: &str) -> Result<Vec<CardFile>> {
		let root = std::path::Path::new(mountpoint);
		let mut files = Vec::new();
		for path in ReadDir::all_recursive(root)? {
			let relative = path
				.strip_prefix(root)
				.unwrap_or(&path)
				.to_string_lossy()
				.to_string();
			let sha256 = match relative.eq_ignore_ascii_case(Self::BOOTCODE) {
				true => {
					Some(digest_ext::hex_file::<sha2::Sha256>(&path)?.into())
				}
				false => None,
			};
			files.push(CardFile {
				path: relative.into(),
				sha256,
			});
		}
		files.xok()
	}
}

impl CardWrite {
	/// The one write as a line, naming the file, its pin and its source.
	pub fn describe(&self, bootcode: &ImageSource) -> String {
		match self {
			Self::Current => {
				"write      nothing, the card holds the pinned bootcode.bin\n"
					.to_string()
			}
			Self::Bootcode => format!(
				"write      bootcode.bin, sha256 {}, {} at {}\n",
				bootcode.sha256.as_deref().unwrap_or_default(),
				bootcode.url,
				bootcode.rev
			),
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet::prelude::*;

	const PIN: &str =
		"e8b59fe10a4daa3cd2b127479f40b9856cfe3677154e8f24ae2aa70e3bb7c8eb";

	const DEVICES: &str = concat!(
		"NAME=\"sda\" PATH=\"/dev/sda\" PKNAME=\"\" TYPE=\"disk\" SIZE=\"500107862016\" RM=\"0\" TRAN=\"sata\" FSTYPE=\"\" MOUNTPOINT=\"\" VENDOR=\"ATA\" MODEL=\"Disk\"\n",
		"NAME=\"sda1\" PATH=\"/dev/sda1\" PKNAME=\"sda\" TYPE=\"part\" SIZE=\"500107862016\" RM=\"0\" TRAN=\"\" FSTYPE=\"vfat\" MOUNTPOINT=\"\" VENDOR=\"\" MODEL=\"\"\n",
		"NAME=\"sdd\" PATH=\"/dev/sdd\" PKNAME=\"\" TYPE=\"disk\" SIZE=\"15931539456\" RM=\"1\" TRAN=\"usb\" FSTYPE=\"\" MOUNTPOINT=\"\" VENDOR=\"Mass\" MODEL=\"Storage_Device\"\n",
		"NAME=\"sdd1\" PATH=\"/dev/sdd1\" PKNAME=\"sdd\" TYPE=\"part\" SIZE=\"15930490880\" RM=\"1\" TRAN=\"\" FSTYPE=\"vfat\" MOUNTPOINT=\"/run/media/me/disk\" VENDOR=\"\" MODEL=\"\"\n",
	);

	/// A second partition on the card.
	const SECOND_PARTITION: &str = "NAME=\"sdd2\" PATH=\"/dev/sdd2\" PKNAME=\"sdd\" TYPE=\"part\" SIZE=\"1048576\" RM=\"1\" TRAN=\"\" FSTYPE=\"ext4\" MOUNTPOINT=\"\" VENDOR=\"\" MODEL=\"\"\n";

	fn bootcode() -> ImageSource {
		ImageSource {
			role: SourceRole::BootCode,
			url: "https://example.org/12eeaa1/boot/bootcode.bin".into(),
			rev: "12eeaa1".into(),
			sha256: Some(PIN.into()),
			license: "LicenseRef-test".into(),
		}
	}

	/// The card in [`DEVICES`] holding `files`.
	fn card(files: &[(&str, Option<&str>)]) -> NetbootCardTarget {
		let devices = BlockDevices::parse(DEVICES).unwrap();
		let (disk, partition) =
			NetbootCardTarget::select(&devices, None).unwrap();
		NetbootCardTarget {
			disk,
			partition,
			files: files
				.iter()
				.map(|(path, sha256)| CardFile {
					path: (*path).into(),
					sha256: sha256.map(Into::into),
				})
				.collect(),
		}
	}

	#[beet::test]
	fn refuses_a_fixed_disk() {
		let devices = BlockDevices::parse(DEVICES).unwrap();
		NetbootCardTarget::select(&devices, Some("/dev/sda"))
			.unwrap_err()
			.to_string()
			.xpect_contains("refused")
			.xpect_contains("not a removable");
		NetbootCardTarget::select(&devices, Some("/dev/sdd1"))
			.unwrap_err()
			.to_string()
			.xpect_contains("not a disk");
		// only the card is a candidate when none is named
		NetbootCardTarget::select(&devices, None)
			.unwrap()
			.0
			.path
			.xpect_eq("/dev/sdd");
	}

	#[beet::test]
	fn refuses_a_multi_partition_card() {
		let devices =
			BlockDevices::parse(&format!("{DEVICES}{SECOND_PARTITION}"))
				.unwrap();
		NetbootCardTarget::select(&devices, None)
			.unwrap_err()
			.to_string()
			.xpect_contains("has 2 partitions");
	}

	#[beet::test]
	fn refuses_an_unknown_file() {
		card(&[("bootcode.bin", Some("abc")), ("kernel8.img", None)])
			.plan_write(&bootcode())
			.unwrap_err()
			.to_string()
			.xpect_contains("refused: the card holds `kernel8.img`");
		card(&[("System Volume Information", None)])
			.plan_write(&bootcode())
			.unwrap_err()
			.to_string()
			.xpect_contains("refused");
		// an older bootcode is replaced, the pinned one left alone
		card(&[("BOOTCODE.BIN", Some("abc"))])
			.plan_write(&bootcode())
			.unwrap()
			.xpect_eq(CardWrite::Bootcode);
		card(&[("bootcode.bin", Some(PIN))])
			.plan_write(&bootcode())
			.unwrap()
			.xpect_eq(CardWrite::Current);
	}

	#[beet::test]
	fn dry_run_names_exactly_one_write() {
		let card = card(&[]);
		let write = card.plan_write(&bootcode()).unwrap();
		let dry_run =
			format!("{}{}", card.describe(), write.describe(&bootcode()));
		dry_run
			.lines()
			.filter(|line| line.starts_with("write"))
			.count()
			.xpect_eq(1);
		dry_run
			.xpect_contains(
				"card       /dev/sdd, 14.8 GiB, usb, removable, Mass Storage_Device",
			)
			.xpect_contains("files      none")
			.xpect_contains(&format!("write      bootcode.bin, sha256 {PIN}"));
	}
}
