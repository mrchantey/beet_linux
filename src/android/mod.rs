//! A board's stock Android, read over USB ADB without changing it.
mod adb_transport;
mod capture;
mod inspect;
mod stock_android;

pub use adb_transport::*;
pub use capture::*;
pub use inspect::*;
pub use stock_android::*;
