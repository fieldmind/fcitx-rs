//! Desktop-independent boundary between the input service and session adapters.

use fcitx_config::Config;

pub enum Event {
    /// A frontend hotkey selected a different input source.
    Engine(String),
}

pub trait Frontend {
    /// Where this frontend can present the candidate panel for new clients.
    fn placement(&self) -> &str;
    /// Consume pending frontend events without waiting for the display server.
    fn poll(&mut self) -> Vec<Event>;
    fn set_engine(&mut self, engine: String);
    fn reconfigure(&mut self, config: Config, engine: String);
}

pub struct Headless;

impl Frontend for Headless {
    fn placement(&self) -> &str {
        "client"
    }

    fn poll(&mut self) -> Vec<Event> {
        Vec::new()
    }

    fn set_engine(&mut self, _: String) {}

    fn reconfigure(&mut self, _: Config, _: String) {}
}
