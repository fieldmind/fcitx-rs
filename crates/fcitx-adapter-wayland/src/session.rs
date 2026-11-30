//! Wayland session adapter. The input service sees only the frontend trait.

use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::time::Duration;

use fcitx_config::Config;
use fcitx_core::Learning;
use fcitx_frontend::{Event, Frontend};

use crate::native_runtime::{NativeRuntime, Update};
use crate::{display, popup_strategy, resolve, snapshot, InputPath, PopupStrategy};

pub struct WaylandFrontend {
    config: Config,
    engine: String,
    learning: Arc<Learning>,
    native: Option<NativeRuntime>,
    placement: String,
    displays: Vec<display::Output>,
    display_updates: Option<Receiver<Vec<display::Output>>>,
    discovery_updates: Option<Receiver<Option<Vec<String>>>>,
}

impl WaylandFrontend {
    pub fn new(config: Config, engine: String, learning: Arc<Learning>) -> Self {
        // Never let a broken compositor roundtrip hold IPC startup.
        let (sender, receiver) = mpsc::sync_channel(1);
        std::thread::spawn(move || {
            let _ = sender.send(snapshot());
        });
        Self {
            config,
            engine,
            learning,
            native: None,
            placement: "client".to_string(),
            displays: Vec::new(),
            display_updates: None,
            discovery_updates: Some(receiver),
        }
    }

    fn process_discovery(&mut self) {
        let Some(receiver) = &self.discovery_updates else {
            return;
        };
        let globals = match receiver.try_recv() {
            Ok(globals) => globals,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => None,
        };
        self.discovery_updates = None;
        let Some(mut globals) = globals else {
            eprintln!("fcitxd: no Wayland session reachable; using client placement");
            return;
        };
        globals.sort();
        globals.dedup();
        self.placement = popup_strategy(&globals).name().to_string();
        if resolve(&globals) == InputPath::Native {
            self.native = Some(NativeRuntime::start(
                self.config.clone(),
                self.engine.clone(),
                self.learning.clone(),
            ));
            self.placement = PopupStrategy::NativeUnavailable.name().to_string();
        }
        // Output roundtrips also stay outside the IPC thread.
        let (sender, receiver) = mpsc::sync_channel(1);
        std::thread::spawn(move || loop {
            if let Ok(outputs) = display::snapshot() {
                if sender.send(outputs).is_err() {
                    break;
                }
            }
            std::thread::sleep(Duration::from_secs(10));
        });
        self.display_updates = Some(receiver);
    }

    fn process_native_updates(&mut self, events: &mut Vec<Event>) {
        let Some(native) = &self.native else {
            return;
        };
        for update in native.updates().try_iter() {
            match update {
                Update::Engine { selected, revision } => {
                    if native.is_current_engine(&selected, revision) {
                        self.engine = selected.clone();
                        events.push(Event::Engine(selected));
                    }
                }
                Update::Available(available) => {
                    self.placement = if available {
                        PopupStrategy::Native
                    } else {
                        PopupStrategy::NativeUnavailable
                    }
                    .name()
                    .to_string();
                }
            }
        }
    }

    fn process_displays(&mut self) {
        let Some(receiver) = &self.display_updates else {
            return;
        };
        while let Ok(displays) = receiver.try_recv() {
            if displays != self.displays {
                for output in &displays {
                    eprintln!("fcitxd: display {}", output.description());
                }
                self.displays = displays;
            }
        }
    }
}

impl Frontend for WaylandFrontend {
    fn placement(&self) -> &str {
        &self.placement
    }

    fn poll(&mut self) -> Vec<Event> {
        self.process_discovery();
        let mut events = Vec::new();
        self.process_native_updates(&mut events);
        self.process_displays();
        events
    }

    fn set_engine(&mut self, engine: String) {
        self.engine = engine.clone();
        if let Some(native) = &self.native {
            native.set_engine(engine);
        }
    }

    fn reconfigure(&mut self, config: Config, engine: String) {
        if let Some(native) = &self.native {
            native.reconfigure(config.clone(), engine.clone());
        }
        self.config = config;
        self.engine = engine;
    }
}
