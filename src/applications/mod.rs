//! The applications a person has installed, opened from a workspace.
//!
//! A distribution's packages each say what they offer in a **desktop entry**, a
//! file under `/usr/share/applications`, and a person adds, changes or hides
//! one with a file of the same name in their own data directory.
//! [`DesktopEntries`] reads them by the
//! [Desktop Entry Specification](https://specifications.freedesktop.org/desktop-entry-spec/1.5/)
//! and mounts each beneath its route, again as a file of theirs changes, so
//! what a package manager installs is there to open and what it removes is
//! gone.
//!
//! ```mermaid
//! flowchart TD
//!     files["desktop entries, the person's over the system's"] -->|DesktopEntryDirectories| entries[DesktopEntries]
//!     entries -->|"one with windows"| window[WaylandLauncher]
//!     entries -->|"Terminal=true"| shell[Shell]
//!     window --> list["ApplicationList, a control for each"]
//!     shell --> list
//!     list -->|"in its pane's place"| pane["a pane showing it"]
//! ```
//!
//! ```bsx
//! <Environment name="applications" home="~" network=Open {DirectEngine}>
//! 	<Route path="application">
//! 		<DesktopEntries page="/wayland-window" terminal_page="/terminal"/>
//! 	</Route>
//! </Environment>
//! ```
//!
//! A window it opens past its first, ie a dialog, is in a pane of its own that
//! goes as it does.
//!
//! **An application is trusted as its installer is.** It runs as the person
//! whose runtime this is, in the environment its route is beneath, from the
//! arguments its entry gives. No shell reads them.
//!
//! # What is not read
//!
//! An entry's icon, its actions, the files it opens and the bus name it may be
//! activated by.
mod application_list;
mod applications_plugin;
mod desktop_entries;
mod desktop_entry;
mod desktop_entry_directories;
mod later_window;
mod log_out;
pub use application_list::*;
pub use applications_plugin::*;
pub use desktop_entries::*;
pub use desktop_entry::*;
pub use desktop_entry_directories::*;
pub use log_out::*;
