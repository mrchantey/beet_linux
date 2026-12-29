//! What one Wayland client says and is told, kept from the rest of the crate:
//! its display, its seat, its surfaces and their buffers.
//!
//! Smithay's types stop here.
mod activation;
mod client_display;
mod keymap;
mod protocol_state;
mod wayland_surface_pixels;
use activation::*;
pub(super) use client_display::*;
use keymap::*;
use protocol_state::*;
use wayland_surface_pixels::*;
