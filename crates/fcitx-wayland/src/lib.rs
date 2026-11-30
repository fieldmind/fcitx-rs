//! Wayland input-path resolution.
//!
//! This frontend currently supports `zwp_input_method_manager_v2` only.
//! KWin uses `zwp_input_method_v1` on a private connection it passes to
//! the process it launches; its normal session registry hides that global.
//! Stock GNOME coverage comes from client-side modules. The advertised list is
//! stable for a running session, which makes it a valid golden contract;
//! the list changes whenever the session changes.

pub mod display;
pub mod native;

use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::wl_registry;
use wayland_client::Dispatch;

/// How input reaches the running compositor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputPath {
    /// The compositor advertises `zwp_input_method_manager_v2`. This
    /// reports capability; registration and typing require a working
    /// native frontend.
    Native,
    /// A v1 endpoint is visible, but this frontend cannot speak it yet.
    /// KWin normally hides this endpoint from ordinary clients.
    UnsupportedNativeV1,
    /// No native endpoint. Clients use their toolkit's input module, which
    /// talks to the daemon over its local IPC.
    ClientModules,
}

/// The placement currently implemented by the daemon. A registry
/// global alone cannot prove that a popup is created or positioned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PopupStrategy {
    /// A native input-method-v2 seat and popup role were bound by the daemon.
    Native,
    /// The registry advertises an endpoint, but the daemon has not bound
    /// an authorized input-method seat and popup role.
    NativeUnavailable,
    /// An input-method-v1 endpoint requires a separately implemented panel.
    UnsupportedNativeV1,
    /// The client module draws candidates in the application process.
    Client,
}

impl PopupStrategy {
    /// Stable name recorded in the contract files.
    pub fn name(&self) -> &'static str {
        match self {
            PopupStrategy::Native => "native",
            PopupStrategy::NativeUnavailable => "native-unavailable",
            PopupStrategy::UnsupportedNativeV1 => "native-v1-unsupported",
            PopupStrategy::Client => "client",
        }
    }
}

/// Resolves the input path from the advertised globals.
pub fn resolve(globals: &[String]) -> InputPath {
    if globals
        .iter()
        .any(|name| name == "zwp_input_method_manager_v2")
    {
        InputPath::Native
    } else if globals.iter().any(|name| name == "zwp_input_method_v1") {
        InputPath::UnsupportedNativeV1
    } else {
        InputPath::ClientModules
    }
}

/// Resolves the popup placement strategy from the advertised globals.
/// A registry snapshot cannot establish whether binding and rendering
/// succeeded; the daemon changes this to `Native` only after binding.
pub fn popup_strategy(globals: &[String]) -> PopupStrategy {
    if globals
        .iter()
        .any(|name| name == "zwp_input_method_manager_v2")
    {
        PopupStrategy::NativeUnavailable
    } else if globals.iter().any(|name| name == "zwp_input_method_v1") {
        PopupStrategy::UnsupportedNativeV1
    } else {
        PopupStrategy::Client
    }
}

#[derive(Debug)]
pub struct State;

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &wayland_client::Connection,
        _: &wayland_client::QueueHandle<Self>,
    ) {
    }
}

/// Snapshots the session compositor's advertised globals, then exits.
pub fn snapshot() -> Option<Vec<String>> {
    let connection = wayland_client::Connection::connect_to_env().ok()?;
    let (list, _queue) = registry_queue_init::<State>(&connection).ok()?;
    let names = list
        .contents()
        .clone_list()
        .into_iter()
        .map(|global| global.interface)
        .collect();
    Some(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn globals(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| (*n).to_string()).collect()
    }

    #[test]
    fn native_path_requires_the_im_manager_global() {
        let g = globals(&[
            "wl_compositor",
            "zwp_input_method_manager_v2",
            "xdg_wm_base",
        ]);
        assert_eq!(resolve(&g), InputPath::Native);
    }

    #[test]
    fn gnome_style_sessions_fall_back_to_client_modules() {
        let g = globals(&["wl_compositor", "xdg_wm_base", "gtk_shell1"]);
        assert_eq!(resolve(&g), InputPath::ClientModules);
    }

    #[test]
    fn text_input_v3_alone_is_not_a_native_endpoint() {
        let g = globals(&["wl_compositor", "zwp_text_input_manager_v3"]);
        assert_eq!(resolve(&g), InputPath::ClientModules);
    }

    #[test]
    fn v1_endpoint_is_detected_but_not_claimed_as_supported() {
        let g = globals(&["wl_compositor", "zwp_input_method_v1", "zwp_input_panel_v1"]);
        assert_eq!(resolve(&g), InputPath::UnsupportedNativeV1);
        assert_eq!(popup_strategy(&g), PopupStrategy::UnsupportedNativeV1);
        assert_eq!(popup_strategy(&g).name(), "native-v1-unsupported");
    }

    #[test]
    fn im_manager_global_does_not_claim_an_unimplemented_popup() {
        let g = globals(&["wl_compositor", "zwp_input_method_manager_v2"]);
        assert_eq!(popup_strategy(&g), PopupStrategy::NativeUnavailable);
    }

    #[test]
    fn dialog_alone_is_not_a_supported_placement() {
        let g = globals(&["wl_compositor", "xdg_wm_base", "xdg_wm_dialog_v1"]);
        assert_eq!(popup_strategy(&g), PopupStrategy::Client);
    }

    #[test]
    fn no_anchor_falls_back_to_the_client_window() {
        let g = globals(&["wl_compositor", "wl_shm", "xdg_wm_base"]);
        assert_eq!(popup_strategy(&g), PopupStrategy::Client);
    }
}
