//! A board's stock Android over USB ADB: read without changing it, and
//! provisioned back to its declared profile only when asked, and the kiosk
//! APK it runs.
mod adb_transport;
mod capture;
mod inspect;
mod kiosk;
mod provision;
mod stock_android;

pub use adb_transport::*;
pub use capture::*;
pub use inspect::*;
pub use kiosk::*;
pub use provision::*;
pub use stock_android::*;
