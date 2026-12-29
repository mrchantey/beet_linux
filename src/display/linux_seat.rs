use super::kms_screen::*;
use super::read_ahead::*;
use crate::prelude::*;
use beet::exports::bevy::input::mouse::MouseScrollUnit;
use beet::exports::bevy::math::Vec2;
use beet::prelude::*;
use input::Event;
use input::Libinput;
use input::LibinputInterface;
use input::event::KeyboardEvent;
use input::event::PointerEvent;
use input::event::keyboard::KeyState;
use input::event::keyboard::KeyboardEventTrait;
use input::event::pointer::Axis;
use input::event::pointer::ButtonState;
use input::event::pointer::PointerScrollEvent;
use std::os::fd::AsFd;
use std::os::fd::AsRawFd;
use std::os::fd::BorrowedFd;
use std::os::fd::FromRawFd;
use std::os::fd::OwnedFd;
use std::os::fd::RawFd;
use std::path::Path;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::PoisonError;

/// A seat of this machine: libseat asks seatd or logind for it, libinput reads
/// its keyboards and pointers, and udev tells of its screens.
pub(super) struct LinuxSeat {
	// dropped in this order, libseat last, whose files the others hold
	/// What is typed and pointed at, taken in however long an update takes.
	input: ReadAhead<SeatDevices, SeatEvent>,
	screens: udev::MonitorSocket,
	seat: SeatHandle,
	/// The seat's name, as udev assigns devices to it.
	name: SmolStr,
	/// Whether libinput has been given the seat, which it takes once.
	has_input: bool,
}

/// Shows virtual terminal `terminal`, asked of the one this process runs on.
fn activate_terminal(terminal: i32) -> std::io::Result<()> {
	const VT_ACTIVATE: libc::c_ulong = 0x5606;
	let own = std::fs::File::open("/dev/tty")?;
	// safety: the file is open for the call, which takes a number
	match unsafe { libc::ioctl(own.as_raw_fd(), VT_ACTIVATE as _, terminal) } {
		-1 => Err(std::io::Error::last_os_error()),
		_ => Ok(()),
	}
}

/// The libseat seat, shared by everything opening a device through it. Held
/// for one call at a time, and never as [`SeatDevices`] are asked for, which
/// hold it in turn.
#[derive(Clone)]
pub(super) struct SeatHandle {
	seat: Arc<Mutex<HeldSeat>>,
	/// What libseat has called back with, not yet answered.
	events: Arc<Mutex<Vec<libseat::SeatEvent>>>,
}

struct HeldSeat(libseat::Seat);

// safety: libseat keeps nothing of the thread that calls it, and the mutex
// around the only one has them call it by turns
unsafe impl Send for HeldSeat {}

/// The keyboards and pointers of a seat, as libinput reads them.
struct SeatDevices(Libinput);

// safety: as libseat's. The files libinput opens and closes, whichever thread
// has it do so, are the seat's by a handle that any may use
unsafe impl Send for SeatDevices {}

impl AsFd for SeatDevices {
	fn as_fd(&self) -> BorrowedFd<'_> { self.0.as_fd() }
}

impl SeatDevices {
	/// What the keyboards and pointers have said.
	fn read(&mut self) -> std::io::Result<Vec<SeatEvent>> {
		self.0.dispatch()?;
		(&mut self.0)
			.filter_map(Self::event)
			.collect::<Vec<_>>()
			.xok()
	}

	/// `None` for what no surface is told of, ie a device plugged in.
	fn event(event: Event) -> Option<SeatEvent> {
		match event {
			Event::Keyboard(KeyboardEvent::Key(key)) => SeatEvent::Key {
				code: key.key(),
				pressed: key.key_state() == KeyState::Pressed,
			}
			.xsome(),
			Event::Pointer(PointerEvent::Motion(motion)) => {
				SeatEvent::PointerMoved(Vec2::new(
					motion.dx() as f32,
					motion.dy() as f32,
				))
				.xsome()
			}
			Event::Pointer(PointerEvent::MotionAbsolute(motion)) => {
				// a screen one pixel wide, so each axis is from 0 to 1
				SeatEvent::PointerAt(Vec2::new(
					motion.absolute_x_transformed(1) as f32,
					motion.absolute_y_transformed(1) as f32,
				))
				.xsome()
			}
			Event::Pointer(PointerEvent::Button(button)) => SeatEvent::Button {
				code: button.button(),
				pressed: button.button_state() == ButtonState::Pressed,
			}
			.xsome(),
			Event::Pointer(PointerEvent::ScrollWheel(wheel)) => {
				// a notch is 120
				let notches =
					|axis| wheel.scroll_value_v120(axis) as f32 / 120.;
				Self::scroll(MouseScrollUnit::Line, notches)
			}
			Event::Pointer(PointerEvent::ScrollFinger(finger)) => {
				Self::scroll(MouseScrollUnit::Pixel, |axis| {
					finger.scroll_value(axis) as f32
				})
			}
			Event::Pointer(PointerEvent::ScrollContinuous(continuous)) => {
				Self::scroll(MouseScrollUnit::Pixel, |axis| {
					continuous.scroll_value(axis) as f32
				})
			}
			_ => None,
		}
	}

	/// libinput counts down and right as positive, bevy up and right.
	fn scroll(
		unit: MouseScrollUnit,
		value: impl Fn(Axis) -> f32,
	) -> Option<SeatEvent> {
		let delta = Vec2::new(value(Axis::Horizontal), -value(Axis::Vertical));
		(delta != Vec2::ZERO).then_some(SeatEvent::Wheel(unit, delta))
	}
}

impl LinuxSeat {
	/// Asks for `seat`.
	///
	/// ## Errors
	/// Errors where neither seatd nor logind gives it, or it is another than
	/// the one named.
	pub fn open(seat: &Seat) -> Result<Self> {
		let handle = SeatHandle::open(seat)?;
		let input = Libinput::new_with_udev(SeatFiles {
			seat: handle.clone(),
			devices: default(),
		})
		.xmap(SeatDevices)
		.xmap(|devices| ReadAhead::new(devices, SeatDevices::read))?;
		let screens = udev::MonitorBuilder::new()?
			.match_subsystem("drm")?
			.listen()?;
		Self {
			input,
			screens,
			seat: handle,
			name: seat.name.clone(),
			has_input: false,
		}
		.xok()
	}

	/// The input devices are this process's to read.
	fn take_input(&mut self) -> Result {
		let is_taken = self.input.change(|devices| match self.has_input {
			true => devices.0.resume(),
			false => devices.0.udev_assign_seat(&self.name),
		});
		self.has_input = true;
		is_taken.map_err(|()| {
			bevyhow!("libinput refused the devices of the seat `{}`", self.name)
		})
	}

	/// The path of each screen device of this seat.
	fn screen_paths(&self) -> Result<Vec<std::path::PathBuf>> {
		let mut devices = udev::Enumerator::new()?;
		devices.match_subsystem("drm")?;
		devices.match_sysname("card[0-9]*")?;
		devices
			.scan_devices()?
			.filter(|device| {
				device
					.property_value("ID_SEAT")
					.and_then(|seat| seat.to_str())
					.unwrap_or(&Seat::default().name)
					== self.name
			})
			// a connector is `card0-HDMI-A-1`, which has no node
			.filter_map(|device| device.devnode().map(Path::to_path_buf))
			.collect::<Vec<_>>()
			.xok()
	}
}

impl SeatDevice for LinuxSeat {
	fn events(&mut self) -> Result<Vec<SeatEvent>> {
		let mut events = Vec::new();
		for event in self.seat.dispatch()? {
			match event {
				libseat::SeatEvent::Enable => {
					self.take_input()?;
					events.push(SeatEvent::Held);
				}
				libseat::SeatEvent::Disable => {
					self.input.change(|devices| devices.0.suspend());
					events.extend(self.input.said()?);
					events.push(SeatEvent::Away);
				}
			}
		}
		events.extend(self.input.said()?);
		if self.screens.iter().count() > 0 {
			events.push(SeatEvent::ScreensChanged);
		}
		events.xok()
	}

	fn release(&mut self) -> Result {
		self.seat.hold().0.disable()?;
		OK
	}

	fn switch_to(&mut self, terminal: i32) -> Result {
		let asked = self.seat.hold().0.switch_session(terminal);
		let Err(refusal) = asked else {
			return OK;
		};
		// logind has polkit vouch for whoever asks, and a machine may have
		// none. The kernel takes the word of a process on the terminal shown
		activate_terminal(terminal).map_err(|err| {
			bevyhow!(
				"the seat refused, {refusal}, and so did the terminal this \
				 process runs on, {err}"
			)
		})
	}

	fn open_screen(
		&mut self,
		screen: &Screen,
	) -> Result<Box<dyn ScreenDevice>> {
		let mut refusals = Vec::new();
		for path in self.screen_paths()? {
			let opened = self
				.seat
				.open_file(&path)
				.and_then(|file| KmsScreen::open(file, screen));
			match opened {
				Ok(screen) => {
					return (Box::new(screen) as Box<dyn ScreenDevice>).xok();
				}
				Err(err) => refusals.push(format!(
					"{}: {}",
					path.display(),
					BevyhowError::unlocated(&err.to_string())
				)),
			}
		}
		match refusals.is_empty() {
			true => bevybail!(
				"the seat `{}` has no screen device: the kernel has no driver \
				 for one, or udev has not found it",
				self.name
			),
			false => bevybail!(
				"no screen of the seat `{}` could be opened, {}",
				self.name,
				refusals.join(", ")
			),
		}
	}

	fn watched(&self) -> Result<Vec<OwnedFd>> {
		vec![
			self.seat.watched()?,
			self.input.watched()?,
			self.screens.as_fd().try_clone_to_owned()?,
		]
		.xok()
	}
}

impl SeatHandle {
	fn open(seat: &Seat) -> Result<Self> {
		let events = Arc::new(Mutex::new(Vec::new()));
		let received = events.clone();
		let mut opened = libseat::Seat::open(move |_, event| {
			received
				.lock()
				.unwrap_or_else(PoisonError::into_inner)
				.push(event)
		})
		.map_err(|err| {
			bevyhow!(
				"the seat `{}` was refused, {err}: a process takes one \
						 through seatd, as a user in its `seat` group, or from a \
						 login of logind's",
				seat.name
			)
		})?;
		if opened.name() != seat.name {
			bevybail!(
				"asked for the seat `{}` and was given `{}`: `XDG_SEAT` names \
				 the one a login session is on",
				seat.name,
				opened.name()
			);
		}
		Self {
			seat: Arc::new(Mutex::new(HeldSeat(opened))),
			events,
		}
		.xok()
	}

	/// libseat, for as long as it takes to ask it something.
	fn hold(&self) -> MutexGuard<'_, HeldSeat> {
		self.seat.lock().unwrap_or_else(PoisonError::into_inner)
	}

	/// What libseat has to say.
	fn dispatch(&self) -> Result<Vec<libseat::SeatEvent>> {
		self.hold()
			.0
			.dispatch(0)
			.map_err(|err| bevyhow!("the seat was lost: {err}"))?;
		self.events
			.lock()
			.unwrap_or_else(PoisonError::into_inner)
			.xmap(|mut events| core::mem::take(&mut *events))
			.xok()
	}

	pub fn watched(&self) -> Result<OwnedFd> {
		self.hold().0.get_fd()?.try_clone_to_owned()?.xok()
	}

	/// Opens the device at `path` through the seat: its descriptor, and what
	/// [`Self::close_device`] is given once done with it.
	fn open_device(
		&self,
		path: &Path,
	) -> Result<(OwnedFd, libseat::Device), std::io::Error> {
		let device = self
			.hold()
			.0
			.open_device(&path)
			.map_err(|err| std::io::Error::from_raw_os_error(err.0))?;
		// safety: libseat gives the descriptor to its caller, who closes it
		let file = unsafe { OwnedFd::from_raw_fd(device.as_fd().as_raw_fd()) };
		Ok((file, device))
	}

	/// Closes `device` through the seat, one already lost having done so.
	fn close_device(&self, device: libseat::Device) {
		self.hold().0.close_device(device).ok();
	}

	/// Opens the device at `path` until it is dropped.
	fn open_file(&self, path: &Path) -> Result<SeatFile> {
		let (file, device) = self.open_device(path)?;
		SeatFile {
			file,
			device: Some(device),
			seat: self.clone(),
		}
		.xok()
	}
}

/// A device opened through a seat, closed through it as this drops.
pub(super) struct SeatFile {
	file: OwnedFd,
	device: Option<libseat::Device>,
	seat: SeatHandle,
}

impl SeatFile {
	/// The seat it was opened through.
	pub fn seat(&self) -> &SeatHandle { &self.seat }
}

impl AsFd for SeatFile {
	fn as_fd(&self) -> BorrowedFd<'_> { self.file.as_fd() }
}

impl Drop for SeatFile {
	fn drop(&mut self) {
		if let Some(device) = self.device.take() {
			self.seat.close_device(device);
		}
	}
}

/// How libinput opens a keyboard or a pointer: through the seat.
struct SeatFiles {
	seat: SeatHandle,
	/// The devices open, by descriptor.
	devices: HashMap<RawFd, libseat::Device>,
}

impl LibinputInterface for SeatFiles {
	fn open_restricted(
		&mut self,
		path: &Path,
		_flags: i32,
	) -> Result<OwnedFd, i32> {
		let (file, device) = self
			.seat
			.open_device(path)
			.map_err(|err| err.raw_os_error().unwrap_or_default())?;
		self.devices.insert(file.as_raw_fd(), device);
		Ok(file)
	}

	fn close_restricted(&mut self, file: OwnedFd) {
		if let Some(device) = self.devices.remove(&file.as_raw_fd()) {
			self.seat.close_device(device);
		}
	}
}
