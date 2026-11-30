//! Native Wayland seats live outside the IPC service loop. A compositor may
//! block a registry or seat-binding roundtrip indefinitely.

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use fcitx_config::Config;
use fcitx_core::{Instance, Learning};
use fcitx_wayland::native::NativeFrontend;

const RETRY_DELAY: Duration = Duration::from_secs(1);
const PUMP_DELAY: Duration = Duration::from_millis(20);
const MAX_SEATS: usize = 16;

pub enum Update {
    Engine { selected: String, revision: u64 },
    Available(bool),
}

struct Desired {
    config: Config,
    engine: String,
    config_revision: u64,
    engine_revision: u64,
    stopping: bool,
}

struct Seat {
    name: u32,
    frontend: Option<NativeFrontend>,
    instance: Instance,
}

pub struct NativeRuntime {
    desired: Arc<Mutex<Desired>>,
    updates: Receiver<Update>,
}

impl NativeRuntime {
    pub fn start(config: Config, engine: String, learning: Arc<Learning>) -> Self {
        let desired = Arc::new(Mutex::new(Desired {
            config,
            engine,
            config_revision: 0,
            engine_revision: 0,
            stopping: false,
        }));
        let (sender, updates) = mpsc::channel();
        let shared = desired.clone();
        std::thread::spawn(move || run(shared, learning, sender));
        Self { desired, updates }
    }

    pub fn set_engine(&self, engine: String) {
        let mut desired = self.desired.lock().unwrap_or_else(|p| p.into_inner());
        if desired.engine != engine {
            desired.engine = engine;
            desired.engine_revision = desired.engine_revision.wrapping_add(1);
        }
    }

    pub fn reconfigure(&self, config: Config, engine: String) {
        let mut desired = self.desired.lock().unwrap_or_else(|p| p.into_inner());
        desired.config = config;
        desired.config_revision = desired.config_revision.wrapping_add(1);
        if desired.engine != engine {
            desired.engine = engine;
            desired.engine_revision = desired.engine_revision.wrapping_add(1);
        }
    }

    pub fn updates(&self) -> &Receiver<Update> {
        &self.updates
    }

    pub fn is_current_engine(&self, selected: &str, revision: u64) -> bool {
        let desired = self.desired.lock().unwrap_or_else(|p| p.into_inner());
        desired.engine_revision == revision && desired.engine == selected
    }
}

impl Drop for NativeRuntime {
    fn drop(&mut self) {
        self.desired
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .stopping = true;
        // A broken compositor can hold a roundtrip forever. Joining that
        // thread would turn daemon shutdown into the same IPC outage.
    }
}

fn run(desired: Arc<Mutex<Desired>>, learning: Arc<Learning>, updates: Sender<Update>) {
    let mut seats: Vec<Seat> = Vec::new();
    let mut applied_config = desired
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .config
        .clone();
    let mut next_retry = Instant::now();
    let mut seen_config = 0;
    let mut seen_engine = 0;
    let mut seen_learning = learning.revision();
    let mut available = false;
    loop {
        let (config, engine, config_revision, engine_revision, stopping) = {
            let current = desired.lock().unwrap_or_else(|p| p.into_inner());
            (
                current.config.clone(),
                current.engine.clone(),
                current.config_revision,
                current.engine_revision,
                current.stopping,
            )
        };
        if stopping {
            break;
        }
        if seen_config != config_revision {
            let registry_changed = applied_config.engine_registry_changed(&config);
            for seat in &mut seats {
                let Ok((engines, hotkeys)) = config.registry() else {
                    continue;
                };
                seat.instance
                    .set_vertical_sources(config.vertical_sources());
                seat.instance
                    .set_candidate_appearance(config.candidate_appearance());
                seat.instance
                    .set_chinese_punctuation(config.chinese_punctuation());
                seat.instance
                    .set_punctuation_by_source(config.chinese_punctuation_by_source());
                seat.instance.set_full_width_text(config.full_width_text());
                seat.instance.set_shift_tap_switch(
                    config.hotkeys.toggle_direct == fcitx_config::DirectToggle::Shift,
                );
                let effects = if registry_changed {
                    seat.instance.reconfigure(engines, hotkeys)
                } else {
                    seat.instance.set_hotkeys(hotkeys);
                    seat.instance.presentation_updates()
                };
                if let Some(frontend) = seat.frontend.as_mut() {
                    match frontend.apply_reconfiguration(effects) {
                        Ok(()) => {
                            eprintln!("fcitxd: native seat {} configuration applied", seat.name)
                        }
                        Err(error) => {
                            eprintln!("fcitxd: native seat {} reload failed: {error}", seat.name);
                            seat.frontend.take().unwrap().disconnect(&mut seat.instance);
                        }
                    }
                }
            }
            seen_config = config_revision;
            applied_config = config.clone();
        }
        if seen_engine != engine_revision {
            for seat in &mut seats {
                let Some(effects) = seat.instance.set_engine(&engine) else {
                    continue;
                };
                if let Some(frontend) = seat.frontend.as_mut() {
                    if let Err(error) = frontend.apply_reconfiguration(effects) {
                        eprintln!(
                            "fcitxd: native seat {} engine update failed: {error}",
                            seat.name
                        );
                        seat.frontend.take().unwrap().disconnect(&mut seat.instance);
                    }
                }
            }
            seen_engine = engine_revision;
        }
        let learning_revision = learning.revision();
        if seen_learning != learning_revision {
            for seat in &mut seats {
                let effects = seat.instance.refresh_learning();
                if let Some(frontend) = seat.frontend.as_mut() {
                    if let Err(error) = frontend.apply_reconfiguration(effects) {
                        eprintln!(
                            "fcitxd: native seat {} candidate refresh failed: {error}",
                            seat.name
                        );
                        seat.frontend.take().unwrap().disconnect(&mut seat.instance);
                    }
                }
            }
            seen_learning = learning_revision;
        }
        if Instant::now() >= next_retry {
            next_retry = Instant::now() + RETRY_DELAY;
            retry_seats(&mut seats, &config, &engine, &learning);
        }
        for seat in &mut seats {
            let previous = seat.instance.engine_id();
            if let Some(frontend) = seat.frontend.as_mut() {
                if let Err(error) = frontend.pump(&mut seat.instance) {
                    eprintln!(
                        "fcitxd: native frontend lost on seat {}: {error}",
                        seat.name
                    );
                    seat.frontend.take().unwrap().disconnect(&mut seat.instance);
                }
            }
            let selected = seat.instance.engine_id();
            if selected != previous {
                let mut current = desired.lock().unwrap_or_else(|p| p.into_inner());
                // A control request can arrive while a native event is being
                // dispatched. Its newer revision wins over this stale event.
                if current.engine_revision == seen_engine && current.engine != selected {
                    current.engine = selected.clone();
                    current.engine_revision = current.engine_revision.wrapping_add(1);
                    let _ = updates.send(Update::Engine {
                        selected,
                        revision: current.engine_revision,
                    });
                }
            }
        }
        let now_available = seats.iter().any(|seat| seat.frontend.is_some());
        if now_available != available {
            available = now_available;
            let _ = updates.send(Update::Available(available));
        }
        std::thread::sleep(PUMP_DELAY);
    }
    for mut seat in seats {
        if let Some(frontend) = seat.frontend.take() {
            frontend.disconnect(&mut seat.instance);
        }
    }
}

fn retry_seats(seats: &mut Vec<Seat>, config: &Config, engine: &str, learning: &Arc<Learning>) {
    let names = match NativeFrontend::seat_globals() {
        Ok(names) => names,
        Err(_) => return,
    };
    let mut index = 0;
    while index < seats.len() {
        if names.contains(&seats[index].name) {
            index += 1;
        } else {
            let mut seat = seats.remove(index);
            if let Some(frontend) = seat.frontend.take() {
                frontend.disconnect(&mut seat.instance);
            }
        }
    }
    for name in names.into_iter().take(MAX_SEATS) {
        if let Some(seat) = seats.iter_mut().find(|seat| seat.name == name) {
            if seat.frontend.is_none() {
                match NativeFrontend::connect(&mut seat.instance, name) {
                    Ok(Some(frontend)) => {
                        eprintln!("fcitxd: native input-method-v2 seat reconnected {name}");
                        seat.frontend = Some(frontend);
                    }
                    Ok(None) => {}
                    Err(error) => eprintln!("fcitxd: native seat {name} binding failed: {error}"),
                }
            }
            continue;
        }
        let (engines, hotkeys) = match config.registry() {
            Ok(registry) => registry,
            Err(error) => {
                eprintln!("fcitxd: cannot bind native seat {name}: {error}");
                continue;
            }
        };
        let mut instance = Instance::new(engines, hotkeys);
        instance.set_vertical_sources(config.vertical_sources());
        instance.set_candidate_appearance(config.candidate_appearance());
        instance.set_chinese_punctuation(config.chinese_punctuation());
        instance.set_punctuation_by_source(config.chinese_punctuation_by_source());
        instance.set_full_width_text(config.full_width_text());
        instance.set_shift_tap_switch(
            config.hotkeys.toggle_direct == fcitx_config::DirectToggle::Shift,
        );
        instance.set_learning(learning.clone());
        let _ = instance.set_engine(engine);
        match NativeFrontend::connect(&mut instance, name) {
            Ok(Some(frontend)) => {
                eprintln!("fcitxd: bound native input-method-v2 seat {name}; awaiting activation");
                seats.push(Seat {
                    name,
                    frontend: Some(frontend),
                    instance,
                });
            }
            Ok(None) => {}
            Err(error) => eprintln!("fcitxd: native seat {name} binding failed: {error}"),
        }
    }
}
