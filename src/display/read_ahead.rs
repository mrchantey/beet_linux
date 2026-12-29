use beet::exports::async_channel;
use beet::prelude::*;
use std::io::Read;
use std::io::Write;
use std::os::fd::AsFd;
use std::os::fd::AsRawFd;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::PoisonError;
use std::thread::JoinHandle;

/// A `Source` read on a thread of its own as soon as its file is readable, each
/// thing it `Said` kept until it is asked for.
///
/// The kernel holds 64 events of an input device, 16 keys pressed and let go,
/// and forgets them all where more come before they are read. An update may
/// take as long as a slow frame does, so one that did the reading would lose
/// what was typed through it, which a barcode scanner does in no time.
///
/// The reader waits for nobody, however long whoever takes what was said is kept
/// from running halfway: neither for a lock nor for the files' own events.
pub(super) struct ReadAhead<Source, Said> {
	source: Arc<Mutex<ReadSource<Source, Said>>>,
	said: async_channel::Receiver<std::io::Result<Said>>,
	/// Readable once the source has said something, and shut down to end the
	/// reader.
	woken: UnixStream,
	reader: Option<JoinHandle<()>>,
}

/// A source, and where what is read of it goes, in the order it was said.
struct ReadSource<Source, Said> {
	source: Source,
	read: fn(&mut Source) -> std::io::Result<Vec<Said>>,
	saying: async_channel::Sender<std::io::Result<Said>>,
	waking: UnixStream,
}

impl<Source, Said> ReadSource<Source, Said> {
	/// Takes in what the source holds, answering whether there may be more to
	/// come. One refusing to be read is told of as the last it said.
	fn read(&mut self) -> bool {
		let (said, is_read) = match (self.read)(&mut self.source) {
			Ok(said) => (said.into_iter().map(Ok).collect(), true),
			Err(err) => (vec![Err(err)], false),
		};
		if !said.is_empty() {
			for said in said {
				self.saying.try_send(said).ok();
			}
			// one word is as good as many, so a pipe already full is enough
			(&self.waking).write(&[1]).ok();
		}
		is_read
	}
}

impl<Source, Said> ReadAhead<Source, Said>
where
	Source: 'static + Send + AsFd,
	Said: 'static + Send,
{
	/// Has `read` answer what `source` holds each time there is something.
	pub fn new(
		source: Source,
		read: fn(&mut Source) -> std::io::Result<Vec<Said>>,
	) -> Result<Self> {
		let file = source.as_fd().try_clone_to_owned()?;
		let (saying, said) = async_channel::unbounded();
		let (woken, waking) = UnixStream::pair()?;
		woken.set_nonblocking(true)?;
		waking.set_nonblocking(true)?;
		let ended = waking.try_clone()?;
		let source = Arc::new(Mutex::new(ReadSource {
			source,
			read,
			saying,
			waking,
		}));
		let read_by = source.clone();
		let reader = std::thread::Builder::new()
			.name("read-ahead".into())
			.spawn(move || {
				while !Self::wait_for_end(&ended, &file)
					&& Self::hold(&read_by, ReadSource::read)
				{}
			})?;
		Self {
			source,
			said,
			woken,
			reader: Some(reader),
		}
		.xok()
	}

	/// What the source has said since this was last asked, without waiting.
	///
	/// ## Errors
	/// Errors once where the source refused to be read, after which it says
	/// nothing more.
	pub fn said(&self) -> std::io::Result<Vec<Said>> {
		// before what woke it is taken, so what comes meanwhile wakes it again
		let mut words = [0; 64];
		while (&self.woken).read(&mut words).is_ok_and(|read| read > 0) {}
		std::iter::from_fn(|| self.said.try_recv().ok()).collect()
	}

	/// Has `func` change the source, its reader waiting meanwhile. What it said
	/// before and by this is kept as any other.
	pub fn change<Out>(&self, func: impl FnOnce(&mut Source) -> Out) -> Out {
		Self::hold(&self.source, |read| {
			read.read();
			let out = func(&mut read.source);
			read.read();
			out
		})
	}

	/// A duplicate of the file that is readable while the source has something
	/// to answer.
	pub fn watched(&self) -> Result<OwnedFd> {
		self.woken.as_fd().try_clone_to_owned()?.xok()
	}

	/// Waits for `file` to have something to read, answering whether the reader
	/// was ended first.
	///
	/// Asked of the kernel, since `async_io` has one thread wait for the files
	/// of the whole process, which may be the very one this reads apart from.
	fn wait_for_end(ended: &UnixStream, file: &OwnedFd) -> bool {
		// an end is told of whatever is asked for
		let mut files =
			[(ended.as_raw_fd(), 0), (file.as_raw_fd(), libc::POLLIN)].map(
				|(fd, events)| libc::pollfd {
					fd,
					events,
					revents: 0,
				},
			);
		// safety: the files are open for the call and the array is its length.
		// Interrupted, there is nothing to read and the caller asks again
		unsafe {
			libc::poll(files.as_mut_ptr(), files.len() as libc::nfds_t, -1)
		};
		files[0].revents & libc::POLLHUP != 0
	}

	/// A thread that panicked leaves the source as it was.
	fn hold<Out>(
		source: &Mutex<ReadSource<Source, Said>>,
		func: impl FnOnce(&mut ReadSource<Source, Said>) -> Out,
	) -> Out {
		func(&mut source.lock().unwrap_or_else(PoisonError::into_inner))
	}
}

impl<Source, Said> Drop for ReadAhead<Source, Said> {
	fn drop(&mut self) {
		// whatever watches the other duplicates of it
		self.woken.shutdown(std::net::Shutdown::Both).ok();
		if let Some(reader) = self.reader.take() {
			reader.join().ok();
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use std::os::fd::BorrowedFd;
	use std::os::unix::net::UnixDatagram;

	/// A device that says a word at a time.
	struct Device(UnixDatagram);

	impl AsFd for Device {
		fn as_fd(&self) -> BorrowedFd<'_> { self.0.as_fd() }
	}

	impl Device {
		fn read(&mut self) -> std::io::Result<Vec<u8>> {
			let mut read = Vec::new();
			let mut word = [0; 1];
			loop {
				match self.0.recv(&mut word) {
					Ok(0) => return Err(std::io::ErrorKind::NotFound.into()),
					Ok(_) => read.push(word[0]),
					Err(err)
						if err.kind() == std::io::ErrorKind::WouldBlock =>
					{
						return Ok(read);
					}
					Err(err) => return Err(err),
				}
			}
		}
	}

	/// A device, read ahead, and the keys pressed on it.
	fn device() -> (ReadAhead<Device, u8>, UnixDatagram) {
		let (file, keys) = UnixDatagram::pair().unwrap();
		file.set_nonblocking(true).unwrap();
		keys.set_write_timeout(Some(Duration::from_secs(10)))
			.unwrap();
		(ReadAhead::new(Device(file), Device::read).unwrap(), keys)
	}

	/// The kernel holds a few of a socket's words and has the next wait, so
	/// more are taken only as they are read, which nobody here asks for.
	#[beet::test]
	fn takes_in_more_than_the_kernel_holds() {
		let (device, keys) = device();
		let typed = (0..=255).cycle().take(5_000).collect::<Vec<u8>>();
		for key in &typed {
			keys.send(&[*key]).unwrap();
		}
		// the last few may still be the kernel's
		device.change(|_| {});
		device.said().unwrap().xpect_eq(typed);
	}

	/// Each word wakes whoever watches, whose pipe holds a few hundred.
	#[beet::test]
	fn is_never_held_up_by_who_is_not_woken() {
		let (device, keys) = device();
		for _ in 0..2_000 {
			keys.send(&[1]).unwrap();
			device.change(|_| {});
		}
		device.said().unwrap().len().xpect_eq(2_000);
	}

	#[beet::test]
	async fn wakes_whoever_watches_until_it_is_answered() {
		let (device, keys) = device();
		let watched =
			async_io::Async::new_nonblocking(device.watched().unwrap())
				.unwrap();
		keys.send(&[7]).unwrap();
		watched.readable().await.unwrap();
		device.said().unwrap().xpect_eq(vec![7]);
		async_ext::timeout(Duration::from_millis(50), watched.readable())
			.await
			.is_err()
			.xpect_true();
		keys.send(&[8]).unwrap();
		watched.readable().await.unwrap();
		device.said().unwrap().xpect_eq(vec![8]);
	}

	/// Said once, after what came before it.
	#[beet::test]
	fn tells_of_a_source_refusing_to_be_read() {
		let (device, keys) = device();
		keys.send(&[7]).unwrap();
		device.change(|_| {});
		keys.send(&[]).unwrap();
		device.change(|_| {});
		device.said().is_err().xpect_true();
	}

	/// Dropped with a duplicate still watched, and with its device gone.
	#[beet::test]
	fn ends_its_reader() {
		let (device, keys) = device();
		let _watched = device.watched().unwrap();
		let source = Arc::downgrade(&device.source);
		drop(device);
		source.upgrade().is_none().xpect_true();
		keys.send(&[1]).is_err().xpect_true();
	}
}
