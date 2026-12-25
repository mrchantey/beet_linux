use beet::exports::futures_lite::future;
use beet::prelude::*;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

/// A client of sdb, the Smart Development Bridge a Tizen TV serves in
/// developer mode: adb's framing over TCP, answered only to the host its
/// developer mode names.
///
/// One stream is open at a time, which is all an install takes: open a
/// service, exchange writes each answered by an `OKAY`, and read until it
/// closes.
///
/// ```no_run
/// # use beet::prelude::*;
/// # use beet_linux::prelude::*;
/// # async fn install() -> Result {
/// let stream = AsyncIoDialer.dial("192.168.1.20", SdbClient::<AsyncIoStream>::PORT).await?;
/// let mut sdb = SdbClient::connect(stream).await?;
/// sdb.capabilities().await?;
/// # Ok(())
/// # }
/// ```
pub struct SdbClient<S> {
	stream: S,
	/// The largest payload both sides take.
	max_payload: usize,
	/// How the TV names itself, ie `device::QA55Q70CAWXXY::0`.
	banner: SmolStr,
	/// The id the last opened stream took on this side.
	last_id: u32,
}

impl<S: ByteStream> SdbClient<S> {
	/// The port developer mode serves sdb on.
	pub const PORT: u16 = 26101;
	/// The payload this side announces, sdb's own.
	const MAX_PAYLOAD: usize = 4096;
	/// adb's protocol version.
	const VERSION: u32 = 0x0100_0000;

	/// Greet the TV at the other end of `stream`. A host its developer mode
	/// does not name is hung up on.
	pub async fn connect(mut stream: S) -> Result<Self> {
		SdbPacket::new(
			SdbCommand::Connect,
			Self::VERSION,
			Self::MAX_PAYLOAD as u32,
			b"host::\0",
		)
		.write(&mut stream)
		.await?;
		let answer = SdbPacket::read(&mut stream).await?;
		if answer.command != SdbCommand::Connect {
			bevybail!("the TV answered {:?}, not a greeting", answer.command);
		}
		Self {
			stream,
			max_payload: (answer.arg1 as usize).min(Self::MAX_PAYLOAD),
			banner: Self::text(&answer.payload).into(),
			last_id: 0,
		}
		.xok()
	}

	/// How the TV names itself.
	pub fn banner(&self) -> &str { &self.banner }

	/// What the TV says of itself, ie `platform_version` and `sdk_toolpath`,
	/// the folder a package is pushed to.
	pub async fn capabilities(&mut self) -> Result<HashMap<SmolStr, SmolStr>> {
		self.service("capability:", |_| false)
			.await?
			.lines()
			.filter_map(|line| line.split_once(':'))
			.map(|(key, value)| (key.trim().into(), value.trim().into()))
			.collect::<HashMap<_, _>>()
			.xok()
	}

	/// Run `command`, one of the few a retail TV takes, ie
	/// `0 vd_appinstall`, answering what it printed. It ends where the TV
	/// closes the stream or `done` accepts the output so far, since a TV may
	/// leave a finished command's stream open.
	pub async fn shell(
		&mut self,
		command: &str,
		done: impl Fn(&str) -> bool,
	) -> Result<String> {
		self.service(&format!("shell:{command}"), done).await
	}

	/// The folder the TV takes pushed files in, ie
	/// `/home/owner/share/tmp/sdk_tools`.
	pub async fn tools_folder(&mut self) -> Result<String> {
		self.capabilities()
			.await?
			.get("sdk_toolpath")
			.ok_or_else(|| bevyhow!("the TV names no `sdk_toolpath`"))?
			.trim_end_matches('/')
			.to_string()
			.xok()
	}

	/// Run `command`, one of those managing apps, ie `0 was_execute`, answering
	/// what it printed.
	///
	/// The TV runs them one at a time with its own updates, which it starts on
	/// waking and which take ten minutes or more, so a queued one is waited for.
	pub async fn app_command(&mut self, command: &str) -> Result<String> {
		/// How long a command may take, an install included.
		const RUNNING: Duration = Duration::from_secs(60);
		/// How long one may wait its turn besides.
		const QUEUED: Duration = Duration::from_secs(20 * 60);
		let queued = AtomicBool::new(false);
		let running = self.shell(command, |out| {
			if out.contains("Work is queuing")
				&& !queued.swap(true, Ordering::Relaxed)
			{
				info!(
					"the TV is updating its own apps, waiting for it to finish, which can take ten minutes or more"
				);
			}
			// the last line, printed however the command ended
			out.contains("spend time")
		});
		let expiring = async {
			time_ext::sleep(RUNNING).await;
			if queued.load(Ordering::Relaxed) {
				time_ext::sleep(QUEUED).await;
			}
			bevybail!("the TV did not finish `{command}`")
		};
		future::or(running, expiring).await
	}

	/// Write `data` to `path` on the TV, last modified at `modified`, in
	/// seconds since the epoch.
	pub async fn push(
		&mut self,
		path: &str,
		data: &[u8],
		modified: u32,
	) -> Result {
		/// A regular file, `rw-r--r--`.
		const MODE: u32 = 0o100644;
		let mut stream = self.open("sync:").await?;
		let target = format!("{path},{MODE}");
		self.sync(&mut stream, b"SEND", target.len() as u32, target.as_bytes())
			.await?;
		// each chunk and its eight byte header fill one payload
		for chunk in data.chunks(self.max_payload - 8) {
			self.sync(&mut stream, b"DATA", chunk.len() as u32, chunk)
				.await?;
		}
		self.sync(&mut stream, b"DONE", modified, &[]).await?;
		while stream.received.len() < 8 && !stream.closed {
			self.pump(&mut stream).await?;
		}
		if !stream.received.starts_with(b"OKAY") {
			bevybail!(
				"the TV refused `{path}`: {}",
				Self::text(stream.received.get(8..).unwrap_or_default())
			);
		}
		self.close(stream).await
	}

	/// Open `service` and read what it says until it closes or `done`.
	async fn service(
		&mut self,
		service: &str,
		done: impl Fn(&str) -> bool,
	) -> Result<String> {
		let mut stream = self.open(service).await?;
		while !stream.closed && !done(&Self::text(&stream.received)) {
			self.pump(&mut stream).await?;
		}
		let text = Self::text(&stream.received);
		self.close(stream).await?;
		text.xok()
	}

	/// Open a stream to `service`.
	async fn open(&mut self, service: &str) -> Result<SdbStream> {
		self.last_id += 1;
		let mut stream = SdbStream {
			local: self.last_id,
			..default()
		};
		SdbPacket::new(
			SdbCommand::Open,
			stream.local,
			0,
			format!("{service}\0").as_bytes(),
		)
		.write(&mut self.stream)
		.await?;
		self.acknowledged(&mut stream).await.map_err(|error| {
			bevyhow!("the TV refused the service `{service}`: {error}")
		})?;
		stream.xok()
	}

	/// Send one `sync:` request, `id` with its `arg` and `payload`.
	async fn sync(
		&mut self,
		stream: &mut SdbStream,
		id: &[u8; 4],
		arg: u32,
		payload: &[u8],
	) -> Result {
		let request = [id.as_slice(), &arg.to_le_bytes(), payload].concat();
		for payload in request.chunks(self.max_payload) {
			SdbPacket::new(
				SdbCommand::Write,
				stream.local,
				stream.remote,
				payload,
			)
			.write(&mut self.stream)
			.await?;
			self.acknowledged(stream).await?;
		}
		Ok(())
	}

	/// Read until the TV acknowledges `stream`'s last packet.
	async fn acknowledged(&mut self, stream: &mut SdbStream) -> Result {
		stream.ready = false;
		while !stream.ready {
			if stream.closed {
				bevybail!("it closed the stream");
			}
			self.pump(stream).await?;
		}
		Ok(())
	}

	/// Read one packet into `stream`, acknowledging what it wrote. A packet
	/// for a stream already done with is dropped.
	async fn pump(&mut self, stream: &mut SdbStream) -> Result {
		let packet = SdbPacket::read(&mut self.stream).await?;
		if packet.arg1 != stream.local {
			return Ok(());
		}
		match packet.command {
			SdbCommand::Okay => {
				stream.remote = packet.arg0;
				stream.ready = true;
			}
			SdbCommand::Write => {
				stream.received.extend_from_slice(&packet.payload);
				SdbPacket::new(SdbCommand::Okay, stream.local, packet.arg0, &[
				])
				.write(&mut self.stream)
				.await?;
			}
			SdbCommand::Close => stream.closed = true,
			SdbCommand::Connect | SdbCommand::Open => {
				bevybail!("the TV sent an unexpected {:?}", packet.command)
			}
		}
		Ok(())
	}

	/// Close `stream` where the TV has not.
	async fn close(&mut self, stream: SdbStream) -> Result {
		if stream.closed {
			return Ok(());
		}
		SdbPacket::new(SdbCommand::Close, stream.local, stream.remote, &[])
			.write(&mut self.stream)
			.await
	}

	/// What the TV wrote as text, a terminating nul dropped.
	fn text(bytes: &[u8]) -> String {
		String::from_utf8_lossy(bytes)
			.trim_end_matches('\0')
			.to_string()
	}
}

/// One open stream of an [`SdbClient`].
#[derive(Default)]
struct SdbStream {
	/// Its id on this side.
	local: u32,
	/// Its id on the TV, learned from its first `OKAY`.
	remote: u32,
	/// The TV acknowledged the last packet.
	ready: bool,
	/// The TV closed it.
	closed: bool,
	/// Everything the TV wrote to it.
	received: Vec<u8>,
}

/// What an [`SdbPacket`] does, adb's own verbs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SdbCommand {
	/// `CNXN`, the greeting: a version and the largest payload.
	Connect,
	/// `OPEN`, a stream to a named service.
	Open,
	/// `OKAY`, ready for the next write.
	Okay,
	/// `WRTE`, a stream's data.
	Write,
	/// `CLSE`, a stream's end.
	Close,
}

impl SdbCommand {
	const ALL: [Self; 5] = [
		Self::Connect,
		Self::Open,
		Self::Okay,
		Self::Write,
		Self::Close,
	];

	/// The command on the wire, four ascii letters read little endian.
	fn word(self) -> u32 {
		u32::from_le_bytes(*match self {
			Self::Connect => b"CNXN",
			Self::Open => b"OPEN",
			Self::Okay => b"OKAY",
			Self::Write => b"WRTE",
			Self::Close => b"CLSE",
		})
	}
}

/// One adb packet: a 24 byte header of little endian words, then a payload
/// the header measures and sums.
#[derive(Debug, Clone, PartialEq, Eq)]
struct SdbPacket {
	command: SdbCommand,
	arg0: u32,
	arg1: u32,
	payload: Vec<u8>,
}

impl SdbPacket {
	/// The header's length.
	const HEADER: usize = 24;
	/// The longest payload read, adb's largest, so a corrupt header never
	/// asks for gigabytes.
	const MAX_READ: usize = 1024 * 1024;

	fn new(command: SdbCommand, arg0: u32, arg1: u32, payload: &[u8]) -> Self {
		Self {
			command,
			arg0,
			arg1,
			payload: payload.to_vec(),
		}
	}

	/// The payload's checksum, the sum of its bytes.
	fn checksum(payload: &[u8]) -> u32 {
		payload
			.iter()
			.fold(0, |sum: u32, byte| sum.wrapping_add(u32::from(*byte)))
	}

	/// The packet on the wire.
	fn encode(&self) -> Vec<u8> {
		let command = self.command.word();
		[
			command,
			self.arg0,
			self.arg1,
			self.payload.len() as u32,
			Self::checksum(&self.payload),
			!command,
		]
		.into_iter()
		.flat_map(u32::to_le_bytes)
		.chain(self.payload.iter().copied())
		.collect()
	}

	async fn write(&self, stream: &mut impl ByteStream) -> Result {
		stream.write_all(&self.encode()).await?;
		stream.flush().await
	}

	/// Read one packet, refusing an unknown command, a payload past
	/// [`Self::MAX_READ`] and a wrong checksum.
	async fn read(stream: &mut impl ByteStream) -> Result<Self> {
		let header = Self::read_exact(stream, Self::HEADER).await?;
		let mut words = header.chunks_exact(4).map(|word| {
			u32::from_le_bytes([word[0], word[1], word[2], word[3]])
		});
		let mut word = || words.next().unwrap_or_default();
		let (command, arg0, arg1) = (word(), word(), word());
		let (length, checksum, magic) = (word() as usize, word(), word());
		let command = SdbCommand::ALL
			.into_iter()
			.find(|known| known.word() == command && magic == !command)
			.ok_or_else(|| {
				bevyhow!("the TV sent no sdb packet: {command:#010x}")
			})?;
		if length > Self::MAX_READ {
			bevybail!("the TV announced a payload of {length} bytes");
		}
		let payload = Self::read_exact(stream, length).await?;
		if Self::checksum(&payload) != checksum {
			bevybail!("a payload of the TV's failed its checksum");
		}
		Self {
			command,
			arg0,
			arg1,
			payload,
		}
		.xok()
	}

	async fn read_exact(
		stream: &mut impl ByteStream,
		length: usize,
	) -> Result<Vec<u8>> {
		let mut bytes = vec![0; length];
		let mut filled = 0;
		while filled < length {
			match stream.read(&mut bytes[filled..]).await? {
				0 => bevybail!("the TV closed the connection"),
				read => filled += read,
			}
		}
		bytes.xok()
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use std::collections::VecDeque;

	/// A TV that plays back `answers`, a few bytes a read, and keeps what it
	/// is sent.
	#[derive(Default)]
	struct Recording {
		answers: VecDeque<u8>,
		sent: Vec<u8>,
	}

	impl Recording {
		fn new(answers: impl IntoIterator<Item = SdbPacket>) -> Self {
			Self {
				answers: answers
					.into_iter()
					.flat_map(|packet| packet.encode())
					.collect(),
				sent: default(),
			}
		}

		/// The packets it was sent.
		async fn packets(self) -> Vec<SdbPacket> {
			let mut sent = Self {
				answers: self.sent.into(),
				..default()
			};
			let mut packets = Vec::new();
			while !sent.answers.is_empty() {
				packets.push(SdbPacket::read(&mut sent).await.unwrap());
			}
			packets
		}
	}

	impl ByteStream for Recording {
		async fn read(&mut self, buf: &mut [u8]) -> Result<usize> {
			let read = buf.len().min(self.answers.len()).min(7);
			for (slot, byte) in buf.iter_mut().zip(self.answers.drain(..read)) {
				*slot = byte;
			}
			read.xok()
		}
		async fn write(&mut self, buf: &[u8]) -> Result<usize> {
			self.sent.extend_from_slice(buf);
			buf.len().xok()
		}
		async fn flush(&mut self) -> Result { Ok(()) }
		async fn shutdown_write(&mut self) -> Result { Ok(()) }
		fn peer_addr(&self) -> Result<StreamAddr> {
			StreamAddr::unix("recording").xok()
		}
		async fn wait_readable(&self) {}
		async fn wait_writable(&self) {}
	}

	fn packet(
		command: SdbCommand,
		arg0: u32,
		arg1: u32,
		payload: &[u8],
	) -> SdbPacket {
		SdbPacket::new(command, arg0, arg1, payload)
	}

	fn greeting() -> SdbPacket {
		packet(SdbCommand::Connect, 0x0100_0000, 4096, b"device::TV::0\0")
	}

	#[beet::test]
	fn frames_as_adb_does() {
		packet(SdbCommand::Connect, 0x0100_0000, 4096, b"host::\0")
			.encode()
			.xpect_eq(
				[
					b"CNXN".as_slice(),
					&[0, 0, 0, 1],
					&[0, 16, 0, 0],
					&[7, 0, 0, 0],
					// the sum of `host::`, 562
					&[0x32, 0x02, 0, 0],
					// `CNXN` inverted
					&[0xbc, 0xb1, 0xa7, 0xb1],
					b"host::\0",
				]
				.concat(),
			);
	}

	/// The TV leaves the stream open after its last line, so what it plays
	/// back ends here too.
	#[beet::test]
	async fn waits_its_turn() {
		SdbClient::connect(Recording::new([
			greeting(),
			packet(SdbCommand::Okay, 9, 1, &[]),
			packet(SdbCommand::Write, 9, 1, b"Work is queuing.\n"),
			packet(SdbCommand::Write, 9, 1, b"app_id[TestKiosk1] launched\n"),
			packet(
				SdbCommand::Write,
				9,
				1,
				b"spend time for wascmd is [1]ms\n",
			),
		]))
		.await
		.unwrap()
		.app_command("0 was_execute TestKiosk1.Kiosk")
		.await
		.unwrap()
		.xpect_contains("queuing")
		.xpect_contains("launched")
		.xpect_contains("spend time");
	}

	#[beet::test]
	async fn runs_a_command() {
		let mut sdb = SdbClient::connect(Recording::new([
			greeting(),
			packet(SdbCommand::Okay, 9, 1, &[]),
			packet(SdbCommand::Write, 9, 1, b"install "),
			packet(SdbCommand::Write, 9, 1, b"completed"),
		]))
		.await
		.unwrap();
		sdb.banner().xpect_eq("device::TV::0");
		sdb.shell("0 vd_appinstall", |out| out.contains("completed"))
			.await
			.unwrap()
			.xpect_eq("install completed");
		// every write is acknowledged, and the stream the TV left open closed
		sdb.stream.packets().await[1..].to_vec().xpect_eq(vec![
			packet(SdbCommand::Open, 1, 0, b"shell:0 vd_appinstall\0"),
			packet(SdbCommand::Okay, 1, 9, &[]),
			packet(SdbCommand::Okay, 1, 9, &[]),
			packet(SdbCommand::Close, 1, 9, &[]),
		]);
	}

	#[beet::test]
	async fn reads_capabilities() {
		SdbClient::connect(Recording::new([
			greeting(),
			packet(SdbCommand::Okay, 9, 1, &[]),
			packet(
				SdbCommand::Write,
				9,
				1,
				b"platform_version:7.0\nsdk_toolpath:/home/owner/share/tmp/sdk_tools\n",
			),
			packet(SdbCommand::Close, 9, 1, &[]),
		]))
		.await
		.unwrap()
		.capabilities()
		.await
		.unwrap()
		.get("sdk_toolpath")
		.unwrap()
		.as_str()
		.xpect_eq("/home/owner/share/tmp/sdk_tools");
	}

	#[beet::test]
	async fn pushes_a_file_in_chunks() {
		let okay = || packet(SdbCommand::Okay, 9, 1, &[]);
		let mut answers =
			vec![packet(SdbCommand::Connect, 0x0100_0000, 64, b"device::\0")];
		// the open, `SEND`, two of `DATA` and `DONE`
		answers.extend((0..5).map(|_| okay()));
		answers.push(packet(SdbCommand::Write, 9, 1, b"OKAY\0\0\0\0"));
		let mut sdb =
			SdbClient::connect(Recording::new(answers)).await.unwrap();
		sdb.push("/tmp/kiosk.wgt", &[7; 100], 5).await.unwrap();
		let sent = sdb.stream.packets().await;
		sent[2]
			.payload
			.xpect_eq(b"SEND\x14\0\0\0/tmp/kiosk.wgt,33188".to_vec());
		sent[3].payload.len().xpect_eq(64);
		sent[4].payload.len().xpect_eq(100 - 56 + 8);
		sent[5].payload.xpect_eq(b"DONE\x05\0\0\0".to_vec());
	}

	#[beet::test]
	async fn refuses_what_is_not_sdb() {
		// hung up on, as a host developer mode does not name is
		SdbClient::connect(Recording::default())
			.await
			.err()
			.unwrap()
			.to_string()
			.xpect_contains("closed the connection");
		let mut corrupt = greeting().encode();
		*corrupt.last_mut().unwrap() = 1;
		SdbClient::connect(Recording {
			answers: corrupt.into(),
			..default()
		})
		.await
		.err()
		.unwrap()
		.to_string()
		.xpect_contains("checksum");
		// a service the TV closes at once
		SdbClient::connect(Recording::new([
			greeting(),
			packet(SdbCommand::Close, 0, 1, &[]),
		]))
		.await
		.unwrap()
		.capabilities()
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("refused the service `capability:`");
	}
}
