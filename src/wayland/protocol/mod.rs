//! What one Wayland client says and is told, kept from the rest of the crate:
//! its display, its seat, its surfaces and their buffers.
//!
//! Smithay's types stop here. They hold what only the thread that made them
//! may read, so every display is kept as non send data of the world.
mod client_display;
mod keymap;
mod protocol_state;
mod surface_pixels;
pub(super) use client_display::*;
use keymap::*;
use protocol_state::*;
use surface_pixels::*;
