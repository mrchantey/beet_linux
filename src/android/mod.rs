//! A board's stock Android over USB ADB: read without changing it, and
//! provisioned back to its declared profile and onto its one network only
//! when asked, and the kiosk APK it runs.
mod adb_transport;
mod box_network;
mod capture;
mod inspect;
mod kiosk;
mod provision;
mod stock_android;

pub use adb_transport::*;
pub use box_network::*;
pub use capture::*;
pub use inspect::*;
pub use kiosk::*;
pub use provision::*;
pub use stock_android::*;
