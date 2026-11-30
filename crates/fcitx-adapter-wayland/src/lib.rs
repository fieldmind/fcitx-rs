//! Native Wayland session adapter for the desktop-independent fcitx service.

pub mod native_runtime;
mod session;

pub use session::WaylandFrontend;

pub use fcitx_wayland::{popup_strategy, resolve, snapshot, InputPath, PopupStrategy};

pub mod display {
    pub use fcitx_wayland::display::{snapshot, Output};
}
