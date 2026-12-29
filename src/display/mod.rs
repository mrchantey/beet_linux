//! A page on this machine's own screen, worked by its keyboard and pointer with
//! no window server beneath it.
//!
//! A [`Seat`] is taken for as long as a surface names it with a [`SeatRef`],
//! through whichever of seatd and logind the machine runs, and its keyboard and
//! pointer are written as bevy's input messages with `window` that surface. A
//! surface also holding a [`Screen`] has its `PixelBuffer` shown there. The
//! [`ScreenServer`] opens one, and what a screen is painted by is no part of the
//! seat's.
//!
//! ```mermaid
//! flowchart TD
//!     Server[ScreenServer and its Seat] -->|SeatRef| Surface[surface: Screen, PixelBuffer]
//!     Provider[SeatProvider] -->|opens| Device[SeatDevice: libseat, libinput, udev]
//!     Device -->|events| Input[SeatInput: keymap, key repeat, pointer]
//!     Input -->|KeyboardInput, CursorMoved, ..| Surface
//!     Surface -->|damage| Driver[CpuDriver: two buffers, what each missed]
//!     Driver -->|page flips| Kms[ScreenDevice: the kernel's modesetting]
//!     Surface -->|a Window on the screen| Gpu[ScreenGpu: bevy's renderer, Vulkan]
//!     Gpu -->|the driver's page flips| Kms
//! ```
//!
//! The two that show a page are a [`ScreenDriver`] apart, `--screen-driver`, and
//! share all the rest: the cpu's [`CpuDriver`], and with the `gpu_screen`
//! feature the gpu's (`GpuScreenPlugin`), which must let go of a screen before
//! its seat does and is given it anew on return.
//!
//! The keyboard and pointer are read on a thread of their own as they are
//! worked, so an update as long as a slow frame takes loses none of what the
//! kernel could not have held, and answers it all in turn.
//!
//! Every file a seat gives is held behind [`SeatDevice`] and [`ScreenDevice`],
//! which the tests stand in for.
#[cfg(all(feature = "display", target_os = "linux"))]
mod cpu_driver;
mod display_plugin;
#[cfg(all(feature = "gpu_screen", target_os = "linux"))]
mod gpu_adapter;
#[cfg(all(feature = "gpu_screen", target_os = "linux"))]
mod gpu_screen_plugin;
#[cfg(all(feature = "display", target_os = "linux"))]
mod keymap;
#[cfg(all(feature = "display", target_os = "linux"))]
mod kms_screen;
#[cfg(all(feature = "display", target_os = "linux"))]
mod linux_seat;
#[cfg(all(feature = "display", target_os = "linux"))]
mod read_ahead;
#[cfg(all(feature = "display", target_os = "linux"))]
mod screen;
mod screen_driver;
#[cfg(all(feature = "display", target_os = "linux"))]
mod screen_gpu;
#[cfg(all(feature = "gpu_screen", target_os = "linux"))]
mod screen_guard;
mod screen_server;
mod seat;
#[cfg(all(feature = "display", target_os = "linux"))]
mod seat_device;
#[cfg(all(feature = "display", target_os = "linux"))]
mod seat_input;
#[cfg(all(feature = "display", target_os = "linux"))]
mod seat_systems;
#[cfg(all(test, feature = "display", target_os = "linux"))]
mod test_seat;

#[cfg(all(feature = "display", target_os = "linux"))]
pub use cpu_driver::*;
pub use display_plugin::*;
#[cfg(all(feature = "gpu_screen", target_os = "linux"))]
pub use gpu_screen_plugin::*;
#[cfg(all(feature = "display", target_os = "linux"))]
pub use screen::*;
pub use screen_driver::*;
#[cfg(all(feature = "display", target_os = "linux"))]
pub use screen_gpu::*;
pub use screen_server::*;
pub use seat::*;
#[cfg(all(feature = "display", target_os = "linux"))]
pub use seat_device::*;
#[cfg(all(feature = "display", target_os = "linux"))]
pub use seat_systems::*;
