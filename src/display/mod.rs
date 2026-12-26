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
//!     Surface -->|damage| Driver[ScreenDriver: two buffers, what each missed]
//!     Driver -->|page flips| Kms[ScreenDevice: the kernel's modesetting]
//! ```
//!
//! Every file a seat gives is held behind [`SeatDevice`] and [`ScreenDevice`],
//! which the tests stand in for.
mod display_plugin;
#[cfg(all(feature = "display", target_os = "linux"))]
mod keymap;
#[cfg(all(feature = "display", target_os = "linux"))]
mod kms_screen;
#[cfg(all(feature = "display", target_os = "linux"))]
mod linux_seat;
#[cfg(all(feature = "display", target_os = "linux"))]
mod screen;
#[cfg(all(feature = "display", target_os = "linux"))]
mod screen_driver;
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

pub use display_plugin::*;
#[cfg(all(feature = "display", target_os = "linux"))]
pub use screen::*;
#[cfg(all(feature = "display", target_os = "linux"))]
pub use screen_driver::*;
pub use screen_server::*;
pub use seat::*;
#[cfg(all(feature = "display", target_os = "linux"))]
pub use seat_device::*;
#[cfg(all(feature = "display", target_os = "linux"))]
pub use seat_systems::*;
