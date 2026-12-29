//! Wayland clients in a page: this runtime is their **Wayland server**, and
//! each of their windows is a [`Subject`](beet::prelude::Subject) a
//! [`WaylandView`] shows, as a terminal is.
//!
//! ```mermaid
//! flowchart TD
//!     server["WaylandServer, --server=wayland"] -->|WaylandClients| client
//!     client["WaylandClient, a program in its environment"]
//!     client -->|its own socket| display[a display of its own]
//!     client --> window["WaylandWindow, a Subject"]
//!     window --> popup["WaylandPopup"]
//!     view["WaylandView, in a page"] -->|by its key| window
//! ```
//!
//! A Wayland client is a program drawing through the protocol, a Wayland
//! surface one thing it commits buffers to and a Wayland window a top level
//! one. The words are always qualified, a bare surface being where a runtime
//! shows a page.
//!
//! # Three ways one goes
//!
//! | To | Do | Which |
//! | --- | --- | --- |
//! | stop looking at a window | despawn its view | ends nothing |
//! | close a window | [`EndSubject`](beet::prelude::EndSubject), [`WaylandClientQuery::close_window`] | asks its client, which may ask its user first |
//! | end its client | [`WaylandClientQuery::kill_client`] | kills the program and all it started |
//!
//! The last two are a [`WaylandLauncher`]'s routes too.
//!
//! # What a client is kept from
//!
//! - Every other client: each has a display, a seat and a selection of its
//!   own, on a socket in a directory shared with its environment alone, read
//!   only but by an engine that runs a program on the machine as it is, which
//!   can enter the directory of another too.
//! - Every other user of the machine: that directory is this user's alone, in
//!   the runtime directory of their login session where there is one.
//! - Whatever its user does elsewhere: it is told only of input in a view of
//!   its window that has focus and holds the lease.
//! - The page around it: it is painted in its view's box, its menus too.
//! - This process: its pixels, pools, buffers and connections are each
//!   counted, a window past what it may have shown empty, and a request the
//!   protocol's code panics on ends the one client that made it, in a runtime
//!   built to unwind. How many windows, regions and the like it makes is not
//!   counted, nor the time answering it takes.
//! - The machine, as far as its [`Environment`](beet::prelude::Environment)
//!   says, whose engine starts it.
//!
//! A client that forks shares its display with what it starts, being one
//! program to whoever launched it.
//!
//! # What is served
//!
//! | Global | Version | Of it |
//! | --- | --- | --- |
//! | `wl_compositor`, `wl_subcompositor` | 5, 1 | all but `set_buffer_transform`, which is read as none |
//! | `wl_shm` | 2 | `argb8888` and `xrgb8888` |
//! | `xdg_wm_base` | 6 | windows and popups; a window is told it is never maximized, minimized, made fullscreen or given a menu, and its client neither moves nor resizes it, its view being its size |
//! | `zxdg_decoration_manager_v1` | 1 | always server side, so a client draws no title bar |
//! | `wl_seat` | 9 | a keyboard and a pointer |
//! | `wl_data_device_manager` | 3 | what a user pastes, and copying and dragging within one client |
//! | `xdg_activation_v1` | 1 | which launch a window is for, by the `XDG_ACTIVATION_TOKEN` that launch was given; it never takes focus |
//! | `wl_output` | 4 | one, of the largest scale of any of the client's windows, each that of the view holding its lease, rounded to a whole one |
//!
//! # What is not
//!
//! Each is absent from the registry, so a client asking does without it as it
//! would on any other server lacking it:
//!
//! - `zwp_linux_dmabuf_v1` and `wl_drm`: no buffer on a gpu. A client drawing
//!   by OpenGL or Vulkan falls back to drawing on the cpu, where it can.
//! - `zwp_text_input_manager_v3` and any input method: a character the
//!   server's keyboard layout lacks is typed as nothing, and may be pasted.
//! - `zwp_primary_selection_device_manager_v1`: no paste by a middle click.
//! - What a client copies stays with it: pasting it elsewhere in Beet is not
//!   served.
//! - `wp_viewporter`, `wp_fractional_scale_manager_v1`: no scale but whole
//!   ones. A client drawing at another than its window's is as large and
//!   coarser.
//! - `wp_cursor_shape_manager_v1`: a cursor a client sets is never shown.
//! - `zwp_pointer_constraints_v1`, `zwp_relative_pointer_manager_v1`,
//!   `wl_touch`, tablets and gestures.
//! - `zwlr_layer_shell_v1`, `ext_session_lock_v1`, `zwlr_screencopy_manager_v1`
//!   and whatever else is a desktop's own, none of which a program is given.
//! - Xwayland, so no X11 program.
mod protocol;
#[cfg(test)]
mod test;
mod wayland_client;
mod wayland_plugin;
mod wayland_routes;
mod wayland_server;
mod wayland_window;
use protocol::*;
pub use wayland_client::*;
pub use wayland_plugin::*;
pub use wayland_routes::*;
pub use wayland_server::*;
pub use wayland_window::*;
