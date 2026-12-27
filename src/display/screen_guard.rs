use beet::prelude::*;
use drm::Device;
use std::io;
use std::io::ErrorKind;
use std::io::Write;
use std::net::Shutdown;
use std::os::fd::AsFd;
use std::os::fd::AsRawFd;
use std::os::fd::BorrowedFd;
use std::os::fd::FromRawFd;
use std::os::fd::OwnedFd;
use std::os::fd::RawFd;
use std::os::unix::net::UnixStream;
use std::thread::JoinHandle;
use std::time::Duration;

/// Ends a driver's wait for a screen another login session has taken, for as long as
/// the driver holds it.
///
/// logind takes a screen away and only then says so, so a frame on its way is
/// refused by the kernel. Mesa's driver then asks again each second until the
/// screen is back, holding what every other call of the renderer's waits on,
/// and the thread that would hear of the loss and let go is among them. It
/// gives up at any other refusal, so its descriptor is replaced by one that
/// refuses everything.
///
/// seatd waits to be answered before it takes a screen, so nothing is replaced
/// where it gives the seat.
pub(super) struct ScreenGuard {
	/// Written to have the thread ask after the card, shut down to end it.
	thread_end: UnixStream,
	thread: Option<JoinHandle<()>>,
}

impl ScreenGuard {
	/// How long the renderer is given to let go by itself.
	const GRACE: Duration = Duration::from_millis(250);

	/// Guards `driver_fd`, the number of the driver's own descriptor of `card`,
	/// asking after the card once `seat` has something to say or the guard is
	/// [`alerted`](Self::alert): what the seat says may be read elsewhere
	/// before the thread it wakes has looked.
	///
	/// ## Errors
	/// Errors where the thread it waits in does not start.
	pub fn new(card: OwnedFd, seat: OwnedFd, driver_fd: RawFd) -> Result<Self> {
		let card = Card(card);
		Self::watch(seat, driver_fd, Self::GRACE, move || card.is_lost())
	}

	fn watch(
		seat: OwnedFd,
		driver_fd: RawFd,
		grace: Duration,
		is_lost: impl 'static + Send + Fn() -> bool,
	) -> Result<Self> {
		let (thread_end, alerts) = UnixStream::pair()?;
		// opened now, while a failure can still refuse the screen
		let refusal = Self::refusal()?;
		let thread = std::thread::Builder::new()
			.name("screen guard".into())
			.spawn(move || {
				loop {
					// asleep until there is reason to ask, then once a grace
					// while there is
					if Self::wait_for_end(&alerts, Some(&seat), None)
						|| Self::wait_for_end(&alerts, None, Some(grace))
					{
						return;
					}
					if is_lost() {
						break;
					}
				}
				info!(
					"the screen was taken with a frame on its way, which is \
					 given up"
				);
				// safety: the number is the driver's until it releases the
				// display, which waits on this thread
				if unsafe {
					libc::dup3(refusal.as_raw_fd(), driver_fd, libc::O_CLOEXEC)
				} < 0
				{
					warn!(
						"a screen lost to another login session was not let go: {}",
						io::Error::last_os_error()
					);
				}
			})?;
		Self {
			thread_end,
			thread: Some(thread),
		}
		.xok()
	}

	/// What has the thread ask after the card, once and from anywhere.
	pub fn alert(&self) -> io::Result<impl 'static + Fn() + use<>> {
		let thread_end = self.thread_end.try_clone()?;
		// refused only once the thread has ended
		Ok(move || drop((&thread_end).write(&[1])))
	}

	/// A descriptor with nothing to read, said at once and never waited for,
	/// that refuses whatever a screen is asked.
	fn refusal() -> io::Result<OwnedFd> {
		// safety: a new descriptor, owned here alone
		match unsafe {
			libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK)
		} {
			-1 => Err(io::Error::last_os_error()),
			file => Ok(unsafe { OwnedFd::from_raw_fd(file) }),
		}
	}

	/// Waits for `seat` or an alert, or else for `timeout`, answering whether
	/// the guard ended first.
	fn wait_for_end(
		alerts: &UnixStream,
		seat: Option<&OwnedFd>,
		timeout: Option<Duration>,
	) -> bool {
		let mut files =
			[Some(alerts.as_raw_fd()), seat.map(AsRawFd::as_raw_fd)].map(
				|file| libc::pollfd {
					// a negative one is skipped
					fd: file.unwrap_or(-1),
					// an end is told of whatever is asked for
					events: match timeout {
						Some(_) => 0,
						None => libc::POLLIN,
					},
					revents: 0,
				},
			);
		let timeout =
			timeout.map_or(-1, |timeout| timeout.as_millis() as libc::c_int);
		// safety: the files are open for the call and the array is its length.
		// Interrupted, nothing is ready and the caller asks again
		unsafe {
			libc::poll(files.as_mut_ptr(), files.len() as libc::nfds_t, timeout)
		};
		files[0].revents & libc::POLLHUP != 0
	}
}

impl Drop for ScreenGuard {
	fn drop(&mut self) {
		// every alert holds the socket open
		self.thread_end.shutdown(Shutdown::Both).ok();
		if let Some(thread) = self.thread.take() {
			thread.join().ok();
		}
	}
}

/// The device a screen is plugged into, by a descriptor of it.
pub(super) struct Card<File>(pub File);

impl<File: AsFd> AsFd for Card<File> {
	fn as_fd(&self) -> BorrowedFd<'_> { self.0.as_fd() }
}

impl<File: AsFd> Device for Card<File> {}

impl<File: AsFd> Card<File> {
	/// Whether its screens are no longer this process's to show on: only who
	/// they are may vouch for another, here itself.
	#[expect(deprecated, reason = "a render node says nothing of a screen")]
	pub fn is_lost(&self) -> bool {
		self.generate_auth_token()
			.and_then(|token| self.authenticate_auth_token(token))
			.is_err_and(|err| err.kind() == ErrorKind::PermissionDenied)
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use std::fs::File;
	use std::sync::mpsc;

	/// What the descriptor numbered `file` is of.
	fn target(file: &OwnedFd) -> String {
		std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))
			.unwrap()
			.display()
			.to_string()
	}

	/// Has a seat speak to a guard that finds its card `is_lost`, or the guard
	/// alerted, answering what the driver's descriptor is once the guard has
	/// asked and ended.
	fn guarded(is_lost: bool, is_alerted: bool) -> String {
		let driver = OwnedFd::from(File::open("/dev/null").unwrap());
		let (mut speaker, seat) = UnixStream::pair().unwrap();
		let (asked, asks) = mpsc::channel();
		let guard = ScreenGuard::watch(
			seat.into(),
			driver.as_raw_fd(),
			Duration::from_millis(1),
			move || {
				asked.send(()).ok();
				is_lost
			},
		)
		.unwrap();
		target(&driver).xpect_eq("/dev/null");
		match is_alerted {
			true => guard.alert().unwrap()(),
			false => speaker.write_all(b"away").unwrap(),
		}
		asks.recv().unwrap();
		drop(guard);
		target(&driver)
	}

	#[beet::test]
	fn a_lost_screen_refuses_its_driver() {
		guarded(true, false).xpect_contains("eventfd");
		guarded(true, true).xpect_contains("eventfd");
	}

	#[beet::test]
	fn a_screen_still_held_is_left_alone() {
		guarded(false, false).xpect_eq("/dev/null");
		guarded(false, true).xpect_eq("/dev/null");
	}

	#[beet::test]
	fn ends_with_a_seat_that_never_spoke() {
		let (_speaker, seat) = UnixStream::pair().unwrap();
		let driver = OwnedFd::from(File::open("/dev/null").unwrap());
		ScreenGuard::watch(
			seat.into(),
			driver.as_raw_fd(),
			Duration::from_millis(1),
			|| true,
		)
		.unwrap()
		.xmap(drop);
		target(&driver).xpect_eq("/dev/null");
	}
}
