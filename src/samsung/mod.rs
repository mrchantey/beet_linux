//! Samsung's Tizen TVs on the LAN: the TV a board declares, its IP Control
//! API and the routes that read it, pair with it and switch its power.
mod ip_control;
mod tizen_tv;
mod tv_routes;

pub use ip_control::*;
pub use tizen_tv::*;
pub use tv_routes::*;
