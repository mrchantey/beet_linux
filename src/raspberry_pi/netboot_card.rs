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
#[action(exchange)]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
pub async fn NetbootCardWrite(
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
	let bootcode = BoardManifest::of(&cx.caller, None)
		.await?
		.source(SourceRole::Bootcode)
		.cloned()
		.ok_or_else(|| bevyhow!("the board pins no Bootcode source"))?;
	let card = NetbootCard::read(device.as_deref()).await?;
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
pub struct NetbootCard {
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

impl NetbootCard {
	/// The file the card holds.
	const BOOTCODE: &str = "bootcode.bin";
	/// The most names of a refused card's files listed.
	const LISTED: usize = 20;

	/// The card on this machine now, its files read from a read only mount if
	/// it is not mounted already.
	pub async fn read(device: Option<&str>) -> Result<Self> {
		Self::read_from(&BlockDevices::read().await?, device).await
	}

	async fn read_from(
		devices: &BlockDevices,
		device: Option<&str>,
	) -> Result<Self> {
		let (disk, partition) = Self::select(devices, device)?;
		let files = match &partition.mountpoint {
			Some(mountpoint) => {
				Self::files(&AbsPath::new(mountpoint.as_str())?)?
			}
			None => partition.with_mount(true, Self::files).await?,
		};
		Self {
			disk,
			partition,
			files,
		}
		.xok()
	}

	/// The card on this machine now as [`describe`](Self::describe) writes it.
	/// Where it is refused, why, then every disk it was looked for among, each
	/// with its partitions and what is at the root of each.
	pub async fn inspect(device: Option<&str>) -> Result<String> {
		let devices = BlockDevices::read().await?;
		let refusal = match Self::read_from(&devices, device).await {
			Ok(card) => return card.describe().xok(),
			Err(refusal) => refusal,
		};
		let unlocated =
			|err: BevyError| BevyhowError::unlocated(&err.to_string());
		let mut out = format!("card       {}\n", unlocated(refusal));
		for disk in Self::candidates(&devices, device) {
			out.push_str(&format!("disk       {}\n", disk.describe()));
			for partition in devices.partitions(disk) {
				let files =
					Self::root_entries(disk, partition).await.unwrap_or_else(
						|err| format!("unread, {}", unlocated(err)),
					);
				out.push_str(&Self::describe_partition(partition, &files));
			}
		}
		out.xok()
	}

	/// The disks a card is looked for among: the one named, else every
	/// removable one.
	fn candidates<'a>(
		devices: &'a BlockDevices,
		device: Option<&str>,
	) -> Vec<&'a BlockDevice> {
		devices
			.devices
			.iter()
			.filter(|disk| disk.kind == "disk")
			.filter(|disk| match device {
				Some(path) => disk.path == path,
				None => Self::is_card(disk),
			})
			.collect()
	}

	/// Whether `disk` is one a card could be.
	fn is_card(disk: &BlockDevice) -> bool {
		disk.removable && ["usb", "mmc"].contains(&disk.transport.as_str())
	}

	/// Whether `disk` holds a card, an empty reader being a disk of no size.
	fn is_loaded(disk: &BlockDevice) -> bool { disk.size > 0 }

	/// The files and folders at the root of `partition`, the first
	/// [`LISTED`](Self::LISTED) by name. Only a card's FAT is mounted to read
	/// it: a journaled filesystem is written to by even a read only mount.
	async fn root_entries(
		disk: &BlockDevice,
		partition: &BlockDevice,
	) -> Result<String> {
		let list = |root: &AbsPath| -> Result<String> {
			let mut names = ReadDir::all(root)?
				.iter()
				.filter_map(|path| path.file_name())
				.map(|name| name.to_string_lossy().into_owned())
				.collect::<Vec<_>>();
			names.sort();
			Self::list_names(&names).xok()
		};
		match &partition.mountpoint {
			Some(mountpoint) => list(&AbsPath::new(mountpoint.as_str())?),
			None if Self::is_card(disk) && partition.fstype == "vfat" => {
				partition.with_mount(true, list).await
			}
			None => "unread, not a card's FAT partition".to_string().xok(),
		}
	}

	/// `names` in one line, past [`LISTED`](Self::LISTED) of them only counted.
	fn list_names(names: &[String]) -> String {
		match names.len() {
			0 => "none".into(),
			count if count > Self::LISTED => format!(
				"{} and {} more",
				names[..Self::LISTED].join(", "),
				count - Self::LISTED
			),
			_ => names.join(", "),
		}
	}

	/// `partition` and its `files`, a line each.
	fn describe_partition(partition: &BlockDevice, files: &str) -> String {
		let mounted = match &partition.mountpoint {
			Some(mountpoint) => format!("mounted at {mountpoint}"),
			None => "not mounted".into(),
		};
		let fstype = match partition.fstype.as_str() {
			"" => "no filesystem",
			fstype => fstype,
		};
		format!(
			"partition  {}, {fstype}, {}, {mounted}\nfiles      {files}\n",
			partition.path,
			ByteSize(partition.size)
		)
	}

	/// The card among `devices`, or the disk named by `device`, with its
	/// one FAT partition, refusing a fixed disk, no card or several, and a
	/// card without exactly one FAT partition.
	pub fn select(
		devices: &BlockDevices,
		device: Option<&str>,
	) -> Result<(BlockDevice, BlockDevice)> {
		let disk = match device {
			Some(path) => {
				let Some(disk) =
					devices.get(path).filter(|disk| disk.kind == "disk")
				else {
					bevybail!("refused: {path} is not a disk");
				};
				if !Self::is_card(disk) {
					bevybail!(
						"refused: {} is not a removable usb or mmc disk",
						disk.describe()
					);
				}
				if !Self::is_loaded(disk) {
					bevybail!("no card: {} holds none", disk.describe());
				}
				disk
			}
			None => match Self::candidates(devices, None)
				.into_iter()
				.filter(|disk| Self::is_loaded(disk))
				.collect::<Vec<_>>()
				.as_slice()
			{
				[disk] => *disk,
				[] => bevybail!(
					"no card: no removable usb or mmc disk, or none with a card in it"
				),
				cards => bevybail!(
					"several removable disks, name one with --device:\n{}",
					cards
						.iter()
						.map(|disk| format!("  {}\n", disk.describe()))
						.collect::<String>()
				),
			},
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
			"card       {}\n{}",
			self.disk.describe(),
			Self::describe_partition(&self.partition, &files)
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
		// 1. write on a fresh mount, whose unmount flushes it
		self.partition
			.with_mount(false, |root| {
				fs_ext::write(root.join(Self::BOOTCODE), &bytes)?.xok()
			})
			.await?;
		log.push_str(&format!(
			"wrote      bootcode.bin, {} bytes\n",
			bytes.len()
		));
		// 2. read back from the card itself, not the page cache
		let read_back = self
			.partition
			.with_mount(true, |root| {
				fs_ext::read(root.join(Self::BOOTCODE))?.xok()
			})
			.await?;
		bootcode.verify(&read_back)?;
		log.push_str(&format!(
			"read back  sha256 {}, the pin\nthe card is unmounted and ready for the board\n",
			bootcode.sha256.as_deref().unwrap_or_default()
		));
		log.xok()
	}

	/// Every file and folder under `root`, hashing a `bootcode.bin`.
	fn files(root: &AbsPath) -> Result<Vec<CardFile>> {
		let root: &std::path::Path = root.as_ref();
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
	use super::super::test_fixture;
	use super::super::test_fixture::SHA256;
	use crate::prelude::*;
	use beet::prelude::*;

	const DEVICES: &str = concat!(
		"NAME=\"sda\" PATH=\"/dev/sda\" PKNAME=\"\" TYPE=\"disk\" SIZE=\"500107862016\" RM=\"0\" TRAN=\"sata\" FSTYPE=\"\" MOUNTPOINT=\"\" VENDOR=\"ATA\" MODEL=\"Disk\"\n",
		"NAME=\"sda1\" PATH=\"/dev/sda1\" PKNAME=\"sda\" TYPE=\"part\" SIZE=\"500107862016\" RM=\"0\" TRAN=\"\" FSTYPE=\"vfat\" MOUNTPOINT=\"\" VENDOR=\"\" MODEL=\"\"\n",
		"NAME=\"sdd\" PATH=\"/dev/sdd\" PKNAME=\"\" TYPE=\"disk\" SIZE=\"15931539456\" RM=\"1\" TRAN=\"usb\" FSTYPE=\"\" MOUNTPOINT=\"\" VENDOR=\"Mass\" MODEL=\"Storage_Device\"\n",
		"NAME=\"sdd1\" PATH=\"/dev/sdd1\" PKNAME=\"sdd\" TYPE=\"part\" SIZE=\"15930490880\" RM=\"1\" TRAN=\"\" FSTYPE=\"vfat\" MOUNTPOINT=\"/run/media/me/disk\" VENDOR=\"\" MODEL=\"\"\n",
	);

	/// A second partition on the card.
	const SECOND_PARTITION: &str = "NAME=\"sdd2\" PATH=\"/dev/sdd2\" PKNAME=\"sdd\" TYPE=\"part\" SIZE=\"1048576\" RM=\"1\" TRAN=\"\" FSTYPE=\"ext4\" MOUNTPOINT=\"\" VENDOR=\"\" MODEL=\"\"\n";

	fn bootcode() -> ImageSource {
		test_fixture::source(SourceRole::Bootcode, "bootcode.bin")
	}

	/// The card in [`DEVICES`] holding `files`.
	fn card(files: &[(&str, Option<&str>)]) -> NetbootCard {
		let devices = BlockDevices::parse(DEVICES).unwrap();
		let (disk, partition) = NetbootCard::select(&devices, None).unwrap();
		NetbootCard {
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
		NetbootCard::select(&devices, Some("/dev/sda"))
			.unwrap_err()
			.to_string()
			.xpect_contains("refused")
			.xpect_contains("not a removable");
		NetbootCard::select(&devices, Some("/dev/sdd1"))
			.unwrap_err()
			.to_string()
			.xpect_contains("not a disk");
		// only the card is a candidate when none is named
		NetbootCard::select(&devices, None)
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
		NetbootCard::select(&devices, None)
			.unwrap_err()
			.to_string()
			.xpect_contains("has 2 partitions");
	}

	#[beet::test]
	fn an_empty_reader_is_no_card() {
		const EMPTY: &str = "NAME=\"sde\" PATH=\"/dev/sde\" PKNAME=\"\" TYPE=\"disk\" SIZE=\"0\" RM=\"1\" TRAN=\"usb\" FSTYPE=\"\" MOUNTPOINT=\"\" VENDOR=\"Mass\" MODEL=\"Storage_Device\"\n";
		let empty = BlockDevices::parse(EMPTY).unwrap();
		for device in [None, Some("/dev/sde")] {
			NetbootCard::select(&empty, device)
				.unwrap_err()
				.to_string()
				.xpect_starts_with("no card: ");
			// still among what inspect describes
			NetbootCard::candidates(&empty, device).len().xpect_eq(1);
		}
		// nor does one stand beside a card as a second
		let beside = BlockDevices::parse(&format!("{DEVICES}{EMPTY}")).unwrap();
		let (disk, _) = NetbootCard::select(&beside, None).unwrap();
		disk.path.as_str().xpect_eq("/dev/sdd");
	}

	#[beet::test]
	fn describes_what_it_refuses() {
		let devices =
			BlockDevices::parse(&format!("{DEVICES}{SECOND_PARTITION}"))
				.unwrap();
		let paths = |device| {
			NetbootCard::candidates(&devices, device)
				.iter()
				.map(|disk| disk.path.as_str())
				.collect::<Vec<_>>()
		};
		// never a fixed disk but one named
		paths(None).xpect_eq(vec!["/dev/sdd"]);
		paths(Some("/dev/sda")).xpect_eq(vec!["/dev/sda"]);
		NetbootCard::describe_partition(
			devices.get("/dev/sdd2").unwrap(),
			"none",
		)
		.xpect_eq(
			"partition  /dev/sdd2, ext4, 1.0 MiB, not mounted\nfiles      none\n",
		);
		let names = (0..22).map(|i| i.to_string()).collect::<Vec<_>>();
		NetbootCard::list_names(&names).xpect_contains("18, 19 and 2 more");
		NetbootCard::list_names(&names[..2]).xpect_eq("0, 1");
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
		card(&[("bootcode.bin", Some(SHA256))])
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
			.xpect_contains(&format!(
				"write      bootcode.bin, sha256 {SHA256}"
			));
	}
}
