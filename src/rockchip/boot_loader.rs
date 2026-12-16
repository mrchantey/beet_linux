use beet::prelude::*;

/// A Rockchip boot loader, the format rkbin's `boot_merger` writes and
/// `rkdeveloptool db` sends to the BootROM's USB download: a header, one
/// entry per image, each image padded to 2 KiB, then a CRC32 of everything
/// before it.
///
/// `db` sends the [`RkEntryKind::Usb471`] entries, then the
/// [`RkEntryKind::Usb472`] entries, as they are, so RC4 is always off. The
/// release time is left zero, so a merge is a pure function of its images.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RkBootLoader {
	/// `boot_merger`'s chip name, ie `3326` for the RK3326.
	chip: [u8; 4],
	entries: Vec<RkLoaderEntry>,
}

/// One image of an [`RkBootLoader`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RkLoaderEntry {
	/// Which download request sends it.
	pub kind: RkEntryKind,
	/// Its name, ie `usb471`.
	pub name: SmolStr,
	/// The image, padded to [`RkBootLoader::ENTRY_ALIGN`].
	pub data: Vec<u8>,
	/// The milliseconds the host waits after sending it.
	pub delay_ms: u32,
}

/// The download request an [`RkLoaderEntry`] is sent by, named for its
/// `wIndex`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RkEntryKind {
	/// Runs from SRAM, ie the DDR init.
	Usb471,
	/// Runs from the DRAM the 471 entries brought up, ie SPL with BL31 and
	/// U-Boot.
	Usb472,
}

impl RkEntryKind {
	/// The entry type the header stores.
	fn code(&self) -> u32 {
		match self {
			Self::Usb471 => 1,
			Self::Usb472 => 2,
		}
	}
}

impl RkBootLoader {
	/// The header tag, `BOOT`.
	const TAG: u32 = 0x544F_4F42;
	/// The `boot_merger` version the header claims.
	const MERGER_VERSION: u32 = 0x0103_0000;
	const HEADER_SIZE: usize = 102;
	const ENTRY_SIZE: usize = 57;
	/// Each image is padded to this many bytes.
	pub const ENTRY_ALIGN: usize = 2048;
	/// The delay after the DDR init, as rkbin's RK3326 ini sets.
	const DDR_DELAY_MS: u32 = 1;

	/// An empty loader for `soc`, ie `rk3326`, whose `boot_merger` chip name
	/// is its number. A few SoCs use another name, ie `330C` for the RK3399,
	/// which this refuses until a board needs one.
	pub fn new(soc: &str) -> Result<Self> {
		let number = soc
			.strip_prefix("rk")
			.filter(|number| {
				number.len() == 4
					&& number.chars().all(|ch| ch.is_ascii_digit())
			})
			.ok_or_else(|| {
				bevyhow!("`{soc}` is not a Rockchip SoC like `rk3326`")
			})?;
		if soc == "rk3399" {
			bevybail!("the RK3399 loader's chip name is `330C`, not `3399`");
		}
		let mut chip = [0; 4];
		chip.copy_from_slice(number.as_bytes());
		Self {
			chip,
			entries: Vec::new(),
		}
		.xok()
	}

	/// U-Boot's maskrom images merged for `soc`: its `usb471` image, the DDR
	/// init, then its `usb472` image, SPL with BL31 and U-Boot.
	pub fn merge_u_boot(
		soc: &str,
		usb471: &[u8],
		usb472: &[u8],
	) -> Result<Self> {
		Self::new(soc)?
			.with_entry(
				RkEntryKind::Usb471,
				"usb471",
				usb471,
				Self::DDR_DELAY_MS,
			)
			.with_entry(RkEntryKind::Usb472, "usb472", usb472, 0)
			.xok()
	}

	/// Appends an image, padding it to [`Self::ENTRY_ALIGN`].
	pub fn with_entry(
		mut self,
		kind: RkEntryKind,
		name: &str,
		data: &[u8],
		delay_ms: u32,
	) -> Self {
		let mut data = data.to_vec();
		data.resize(data.len().next_multiple_of(Self::ENTRY_ALIGN), 0);
		self.entries.push(RkLoaderEntry {
			kind,
			name: name.into(),
			data,
			delay_ms,
		});
		self
	}

	/// `boot_merger`'s chip name, ie `3326`.
	pub fn chip(&self) -> &str {
		core::str::from_utf8(&self.chip).unwrap_or_default()
	}

	/// Every entry, the 471 entries first.
	pub fn entries(&self) -> impl Iterator<Item = &RkLoaderEntry> {
		[RkEntryKind::Usb471, RkEntryKind::Usb472]
			.into_iter()
			.flat_map(|kind| {
				self.entries.iter().filter(move |entry| entry.kind == kind)
			})
	}

	/// The loader as `rkdeveloptool db` reads it.
	pub fn to_bytes(&self) -> Vec<u8> {
		let count = |kind| {
			self.entries
				.iter()
				.filter(|entry| entry.kind == kind)
				.count()
		};
		let (count471, count472) =
			(count(RkEntryKind::Usb471), count(RkEntryKind::Usb472));
		let entry_table = |index: usize| {
			(Self::HEADER_SIZE + index * Self::ENTRY_SIZE) as u32
		};

		// 1. the header, with a zero release time
		let mut out = Vec::new();
		out.extend(Self::TAG.to_le_bytes());
		out.extend((Self::HEADER_SIZE as u16).to_le_bytes());
		out.extend(0u32.to_le_bytes());
		out.extend(Self::MERGER_VERSION.to_le_bytes());
		out.extend([0; 7]);
		out.extend(u32::from_be_bytes(self.chip).to_le_bytes());
		for (count, first) in [
			(count471, 0),
			(count472, count471),
			// no loader entries, `db` reads none
			(0, count471 + count472),
		] {
			out.push(count as u8);
			out.extend(entry_table(first).to_le_bytes());
			out.push(Self::ENTRY_SIZE as u8);
		}
		// unsigned, RC4 off
		out.extend([0, 1]);
		out.extend([0; 57]);

		// 2. the entry table, then the images in the same order
		let mut offset =
			Self::HEADER_SIZE + self.entries.len() * Self::ENTRY_SIZE;
		for entry in self.entries() {
			out.push(Self::ENTRY_SIZE as u8);
			out.extend(entry.kind.code().to_le_bytes());
			let mut name = [0u8; 40];
			for (slot, unit) in
				name.chunks_mut(2).zip(entry.name.encode_utf16())
			{
				slot.copy_from_slice(&unit.to_le_bytes());
			}
			out.extend(name);
			out.extend((offset as u32).to_le_bytes());
			out.extend((entry.data.len() as u32).to_le_bytes());
			out.extend(entry.delay_ms.to_le_bytes());
			offset += entry.data.len();
		}
		for entry in self.entries() {
			out.extend(&entry.data);
		}
		let crc = Self::crc32(&out);
		out.extend(crc.to_le_bytes());
		out
	}

	/// Reads a loader, refusing one `rkdeveloptool db` would refuse: a CRC
	/// mismatch, another tag, or an entry outside the file or of the wrong
	/// kind.
	pub fn parse(bytes: &[u8]) -> Result<Self> {
		if bytes.len() < Self::HEADER_SIZE + 4 {
			bevybail!(
				"refused: {} bytes is too short for a loader",
				bytes.len()
			);
		}
		let (body, crc) = bytes.split_at(bytes.len() - 4);
		if Self::crc32(body) != u32::from_le_bytes(crc.try_into()?) {
			bevybail!("refused: the loader's CRC does not match");
		}
		let u32_at = |offset: usize| -> Result<u32> {
			body.get(offset..offset + 4)
				.ok_or_else(|| bevyhow!("refused: a field past the end"))?
				.try_into()
				.map(u32::from_le_bytes)
				.map_err(Into::into)
		};
		if u32_at(0)? != Self::TAG {
			bevybail!("refused: not a Rockchip boot loader");
		}
		let chip = u32_at(21)?.to_be_bytes();
		let mut entries = Vec::new();
		for (kind, field) in
			[(RkEntryKind::Usb471, 25), (RkEntryKind::Usb472, 31)]
		{
			let count = body[field] as usize;
			let table = u32_at(field + 1)? as usize;
			for index in 0..count {
				let at = table + index * Self::ENTRY_SIZE;
				let name = body
					.get(at + 5..at + 45)
					.ok_or_else(|| bevyhow!("refused: an entry past the end"))?
					.chunks(2)
					.map(|unit| u16::from_le_bytes([unit[0], unit[1]]))
					.take_while(|unit| *unit != 0)
					.collect::<Vec<_>>();
				let (offset, size) =
					(u32_at(at + 45)? as usize, u32_at(at + 49)? as usize);
				if u32_at(at + 1)? != kind.code() || offset + size > body.len()
				{
					bevybail!("refused: a malformed entry");
				}
				entries.push(RkLoaderEntry {
					kind,
					name: String::from_utf16(&name)?.into(),
					data: body[offset..offset + size].to_vec(),
					delay_ms: u32_at(at + 53)?,
				});
			}
		}
		Self { chip, entries }.xok()
	}

	/// `boot_merger`'s CRC32: MSB first, polynomial `0x04C10DB7`, with no
	/// reflection or final xor.
	fn crc32(data: &[u8]) -> u32 {
		data.iter().fold(0u32, |crc, byte| {
			(0..8).fold(crc ^ ((*byte as u32) << 24), |crc, _| {
				if crc & 0x8000_0000 != 0 {
					(crc << 1) ^ 0x04C1_0DB7
				} else {
					crc << 1
				}
			})
		})
	}
}

impl core::fmt::Display for RkBootLoader {
	/// One line per entry, ie `471 usb471 2048 bytes, 1 ms`.
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		for entry in self.entries() {
			let code = match entry.kind {
				RkEntryKind::Usb471 => 471,
				RkEntryKind::Usb472 => 472,
			};
			writeln!(
				f,
				"{code} {} {} bytes, {} ms",
				entry.name,
				entry.data.len(),
				entry.delay_ms
			)?;
		}
		Ok(())
	}
}

#[cfg(test)]
mod test {
	use super::*;

	fn loader() -> RkBootLoader {
		RkBootLoader::merge_u_boot("rk3326", &[0xaa; 3000], &[0xbb; 100])
			.unwrap()
	}

	#[beet::test]
	fn computes_the_boot_merger_crc() {
		// the MSB-first CRC with this polynomial over the standard check input
		RkBootLoader::crc32(b"123456789").xpect_eq(0x889A_9615);
	}

	#[beet::test]
	fn round_trips_a_merge() {
		let bytes = loader().to_bytes();
		bytes[..4].to_vec().xpect_eq(b"BOOT".to_vec());
		let parsed = RkBootLoader::parse(&bytes).unwrap();
		parsed.chip().xpect_eq("3326");
		parsed.to_string().xpect_eq(
			"471 usb471 4096 bytes, 1 ms\n472 usb472 2048 bytes, 0 ms\n",
		);
		parsed.xpect_eq(loader());
	}

	#[beet::test]
	fn refuses_what_db_would() {
		let mut bytes = loader().to_bytes();
		let last = bytes.len() - 10;
		bytes[last] ^= 1;
		RkBootLoader::parse(&bytes)
			.unwrap_err()
			.to_string()
			.xpect_contains("CRC");
		RkBootLoader::parse(b"short")
			.unwrap_err()
			.to_string()
			.xpect_contains("too short");
	}

	#[beet::test]
	fn names_the_chip_by_number() {
		RkBootLoader::new("rk3566").unwrap().chip().xpect_eq("3566");
		RkBootLoader::new("px30").unwrap_err();
		RkBootLoader::new("rk3399").unwrap_err();
	}
}
