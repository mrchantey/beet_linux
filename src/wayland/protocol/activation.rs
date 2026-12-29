//! `xdg_activation_v1`, by which a program says which launch a window of it is
//! for: the one whose token it was given, by its own process or by another of
//! the program's that handed its launch on.
//!
//! Its server is this crate's own, smithay's hearing only of a token that the
//! same display gave, where a launch's is given on another client's.
use super::*;
use beet::prelude::*;
use smithay::reexports::wayland_protocols::xdg::activation::v1::server::xdg_activation_token_v1;
use smithay::reexports::wayland_protocols::xdg::activation::v1::server::xdg_activation_token_v1::XdgActivationTokenV1;
use smithay::reexports::wayland_protocols::xdg::activation::v1::server::xdg_activation_v1;
use smithay::reexports::wayland_protocols::xdg::activation::v1::server::xdg_activation_v1::XdgActivationV1;
use smithay::reexports::wayland_server::Client;
use smithay::reexports::wayland_server::DataInit;
use smithay::reexports::wayland_server::Dispatch;
use smithay::reexports::wayland_server::DisplayHandle;
use smithay::reexports::wayland_server::GlobalDispatch;
use smithay::reexports::wayland_server::New;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;

/// What a client has said of the launches its windows are for.
#[derive(Default)]
pub(super) struct Activations {
	/// Whether it may say it at all, having bound the global.
	pub is_bound: bool,
	/// Each token and the surface it was said of, not yet taken.
	pub said: Vec<(SmolStr, WlSurface)>,
}

impl Activations {
	const VERSION: u32 = 1;

	/// Offers the global to the client.
	pub fn new(handle: &DisplayHandle) -> Self {
		handle.create_global::<ProtocolState, XdgActivationV1, _>(
			Self::VERSION,
			(),
		);
		default()
	}
}

impl GlobalDispatch<XdgActivationV1, ()> for ProtocolState {
	fn bind(
		state: &mut Self,
		_handle: &DisplayHandle,
		_client: &Client,
		resource: New<XdgActivationV1>,
		_data: &(),
		init: &mut DataInit<'_, Self>,
	) {
		state.activations.is_bound = true;
		init.init(resource, ());
	}
}

impl Dispatch<XdgActivationV1, ()> for ProtocolState {
	fn request(
		state: &mut Self,
		_client: &Client,
		_resource: &XdgActivationV1,
		request: xdg_activation_v1::Request,
		_data: &(),
		_handle: &DisplayHandle,
		init: &mut DataInit<'_, Self>,
	) {
		match request {
			xdg_activation_v1::Request::GetActivationToken { id } => {
				init.init(id, ());
			}
			xdg_activation_v1::Request::Activate { token, surface } => {
				state.activations.said.push((token.into(), surface));
			}
			_ => {}
		}
	}
}

impl Dispatch<XdgActivationTokenV1, ()> for ProtocolState {
	fn request(
		_state: &mut Self,
		_client: &Client,
		resource: &XdgActivationTokenV1,
		request: xdg_activation_token_v1::Request,
		_data: &(),
		_handle: &DisplayHandle,
		_init: &mut DataInit<'_, Self>,
	) {
		// one a client asks for is no launch's, so it does nothing
		if let xdg_activation_token_v1::Request::Commit = request {
			resource.done(uuid_ext::now_v7().to_string());
		}
	}
}
