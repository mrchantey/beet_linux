//! The Raspberry Pi's network boot: a card holding `bootcode.bin` alone,
//! the server's DHCP and TFTP on a USB Ethernet adapter, and the routes that
//! inspect, write and serve them.
mod netboot_card;
mod netboot_inspect;
mod netboot_link;
mod netboot_serve;
mod netboot_server;
#[cfg(test)]
mod test_fixture;

pub use netboot_card::*;
pub use netboot_inspect::*;
pub use netboot_link::*;
pub use netboot_serve::*;
pub use netboot_server::*;
