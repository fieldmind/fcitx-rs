//! Native input-method-v2 frontend for one compositor seat.
//! The daemon owns one frontend and core instance per advertised seat.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::fd::{AsFd, AsRawFd};

use fcitx_core::{
    modifiers, Effect, InputContextId, Instance, Key, KeyEvent, Snapshot, SurroundInfo,
};
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::{
    wl_buffer, wl_compositor, wl_keyboard, wl_output, wl_pointer, wl_registry, wl_seat, wl_shm,
    wl_shm_pool, wl_surface,
};
use wayland_client::{
    backend::ObjectId, delegate_noop, Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum,
};
use wayland_protocols_misc::zwp_input_method_v2::client::{
    zwp_input_method_keyboard_grab_v2 as grab, zwp_input_method_manager_v2 as manager,
    zwp_input_method_v2 as method, zwp_input_popup_surface_v2 as popup_surface,
};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1 as virtual_manager, zwp_virtual_keyboard_v1 as virtual_keyboard,
};
use xkbcommon::xkb;

const MAX_POPUP_BUFFER_BYTES: usize = 64 * 1024 * 1024;

fn content_type_is_sensitive(hint: u32, purpose: u32) -> bool {
    hint & (0x40 | 0x80) != 0 || matches!(purpose, 8 | 9)
}

enum NativeEvent {
    Activate {
        serial: u32,
    },
    Deactivate {
        serial: u32,
    },
    Surround(SurroundInfo),
    Sensitive {
        sensitive: bool,
        serial: u32,
    },
    Key {
        grab_id: ObjectId,
        raw: u32,
        time: u32,
        pressed: bool,
        event: KeyEvent,
    },
    PointerPress {
        x: f64,
        y: f64,
        time: u32,
    },
    PointerScroll {
        forward: bool,
    },
    Unavailable,
}

// The compositor can deliver keys and a later sensitive-field switch in the
// same read. By the time we reply, it may already have applied the new field
// state. Do not send preedit generated from those older keys into that field.
fn stale_input_before_sensitive(events: &[NativeEvent], initial_sensitive: bool) -> Vec<bool> {
    let mut current_sensitive = initial_sensitive;
    let mut transitions = vec![false; events.len()];
    for (index, event) in events.iter().enumerate() {
        match event {
            NativeEvent::Activate { .. } | NativeEvent::Deactivate { .. } => {
                current_sensitive = false;
            }
            NativeEvent::Sensitive { sensitive, .. } => {
                transitions[index] = *sensitive && !current_sensitive;
                current_sensitive = *sensitive;
            }
            _ => {}
        }
    }
    let mut next_is_sensitive = false;
    let mut stale = vec![false; events.len()];
    for (index, event) in events.iter().enumerate().rev() {
        match event {
            NativeEvent::Activate { .. } | NativeEvent::Deactivate { .. } => {
                next_is_sensitive = false;
            }
            NativeEvent::Sensitive { .. } if transitions[index] => next_is_sensitive = true,
            NativeEvent::Key { .. }
            | NativeEvent::PointerPress { .. }
            | NativeEvent::PointerScroll { .. } => stale[index] = next_is_sensitive,
            _ => {}
        }
    }
    stale
}

#[derive(Default)]
struct State {
    serial: u32,
    pending_active: Option<bool>,
    pending_surround: Option<SurroundInfo>,
    pending_sensitive: Option<bool>,
    sensitive: bool,
    events: Vec<NativeEvent>,
    xkb: Option<xkb::State>,
    grab: Option<grab::ZwpInputMethodKeyboardGrabV2>,
    virtual_keyboard: Option<virtual_keyboard::ZwpVirtualKeyboardV1>,
    virtual_manager: Option<virtual_manager::ZwpVirtualKeyboardManagerV1>,
    seat: Option<wl_seat::WlSeat>,
    pointer: Option<wl_pointer::WlPointer>,
    pointer_surface: Option<ObjectId>,
    pointer_position: (f64, f64),
    pointer_button_down: bool,
    popup_surface: Option<ObjectId>,
    forwarded: HashSet<u32>,
    modifiers: u32,
    virtual_ready: bool,
    released: Vec<ObjectId>,
    popup_rect_seen: bool,
    outputs: Vec<(u32, wl_output::WlOutput)>,
    output_scales: HashMap<ObjectId, i32>,
    output_modes: HashMap<ObjectId, (i32, i32)>,
    output_transforms: HashMap<ObjectId, u32>,
    popup_outputs: HashSet<ObjectId>,
    last_popup_output: Option<ObjectId>,
}

impl State {
    fn output_logical_height(&self, id: &ObjectId) -> Option<i32> {
        let mode = *self.output_modes.get(id)?;
        let scale = self.output_scales.get(id).copied().unwrap_or(1);
        let transform = self.output_transforms.get(id).copied().unwrap_or(0);
        Some(logical_output_height(mode, scale, transform))
    }

    fn popup_logical_height(&self) -> Option<i32> {
        let active = self
            .outputs
            .iter()
            .filter(|(_, output)| self.popup_outputs.contains(&output.id()))
            .filter_map(|(_, output)| self.output_logical_height(&output.id()))
            .min();
        active
            .or_else(|| {
                self.last_popup_output
                    .as_ref()
                    .and_then(|id| self.output_logical_height(id))
            })
            .or_else(|| {
                self.outputs
                    .iter()
                    .filter_map(|(_, output)| self.output_logical_height(&output.id()))
                    .min()
            })
    }

    fn popup_scale(&self) -> i32 {
        let active_scale = self
            .outputs
            .iter()
            .filter(|(_, output)| self.popup_outputs.contains(&output.id()))
            .map(|(_, output)| self.output_scales.get(&output.id()).copied().unwrap_or(1))
            .max();
        active_scale
            .or_else(|| {
                // Some compositors briefly send leave without a matching enter
                // while changing output scale. Keep the popup at the last
                // output's new scale until placement is reported again.
                self.last_popup_output
                    .as_ref()
                    .and_then(|id| self.output_scales.get(id).copied())
            })
            .unwrap_or(1)
            .clamp(1, 8)
    }
}

fn logical_output_height((width, height): (i32, i32), scale: i32, transform: u32) -> i32 {
    let physical_height = match transform {
        1 | 3 | 5 | 7 => width,
        _ => height,
    };
    physical_height / scale.max(1)
}

struct PopupBuffer {
    buffer: wl_buffer::WlBuffer,
    pool: wl_shm_pool::WlShmPool,
    bytes: usize,
    _file: std::fs::File,
}

struct Popup {
    surface: wl_surface::WlSurface,
    role: Option<popup_surface::ZwpInputPopupSurfaceV2>,
    shm: wl_shm::WlShm,
    buffers: Vec<PopupBuffer>,
    pending: Option<Snapshot>,
    current_snapshot: Option<Snapshot>,
    displayed_snapshot: Option<Snapshot>,
    displayed_scale: i32,
    candidate_regions: Vec<fcitx_panel::CandidateRegion>,
    scale: i32,
}

/// The daemon polls this frontend from its existing event loop and passes
/// its shared core instance to `pump`.
pub struct NativeFrontend {
    connection: Connection,
    queue: EventQueue<State>,
    state: State,
    method: method::ZwpInputMethodV2,
    context: InputContextId,
    popup: Popup,
    last_pointer_press: Option<(u32, usize, String, usize)>,
}

impl NativeFrontend {
    /// Snapshot the seat registry names in the current compositor.
    pub fn seat_globals() -> Result<Vec<u32>, String> {
        let connection = Connection::connect_to_env().map_err(|e| e.to_string())?;
        let (globals, _queue) =
            registry_queue_init::<State>(&connection).map_err(|e| e.to_string())?;
        Ok(globals
            .contents()
            .clone_list()
            .into_iter()
            .filter(|global| global.interface == "wl_seat")
            .map(|global| global.name)
            .collect())
    }

    /// Bind one named compositor seat. A removed seat or compositor
    /// without a native endpoint returns `None`.
    pub fn connect(instance: &mut Instance, seat_name: u32) -> Result<Option<Self>, String> {
        let connection = Connection::connect_to_env().map_err(|e| e.to_string())?;
        let (globals, mut queue) =
            registry_queue_init::<State>(&connection).map_err(|e| e.to_string())?;
        let qh = queue.handle();
        let Ok(manager) = globals.bind::<manager::ZwpInputMethodManagerV2, _, _>(&qh, 1..=1, ())
        else {
            return Ok(None);
        };
        let Some(seat_global) = globals
            .contents()
            .clone_list()
            .into_iter()
            .find(|global| global.interface == "wl_seat" && global.name == seat_name)
        else {
            return Ok(None);
        };
        let seat = globals.registry().bind::<wl_seat::WlSeat, _, _>(
            seat_global.name,
            seat_global.version.min(5),
            &qh,
            (),
        );
        let virtual_manager = globals
            .bind::<virtual_manager::ZwpVirtualKeyboardManagerV1, _, _>(&qh, 1..=1, ())
            .map_err(|_| {
                "native input method needs virtual-keyboard-v1 to forward keys".to_string()
            })?;
        let compositor = globals
            .bind::<wl_compositor::WlCompositor, _, _>(&qh, 4..=4, ())
            .map_err(|_| "native popup needs wl_compositor v4".to_string())?;
        let shm = globals
            .bind::<wl_shm::WlShm, _, _>(&qh, 1..=1, ())
            .map_err(|_| "native popup needs wl_shm".to_string())?;
        let outputs = globals
            .contents()
            .clone_list()
            .into_iter()
            .filter(|global| global.interface == "wl_output")
            .map(|global| {
                (
                    global.name,
                    globals.registry().bind::<wl_output::WlOutput, _, _>(
                        global.name,
                        global.version.min(4),
                        &qh,
                        (),
                    ),
                )
            })
            .collect();
        let method = manager.get_input_method(&seat, &qh, ());
        let surface = compositor.create_surface(&qh, ());
        let popup = Popup {
            surface,
            role: None,
            shm,
            buffers: Vec::new(),
            pending: None,
            current_snapshot: None,
            displayed_snapshot: None,
            displayed_scale: 1,
            candidate_regions: Vec::new(),
            scale: 1,
        };
        let mut state = State {
            popup_surface: Some(popup.surface.id()),
            seat: Some(seat),
            virtual_manager: Some(virtual_manager),
            outputs,
            ..Default::default()
        };
        queue.roundtrip(&mut state).map_err(|e| e.to_string())?;
        if state
            .events
            .iter()
            .any(|e| matches!(e, NativeEvent::Unavailable))
        {
            return Err("compositor rejected the input method".into());
        }
        let context = instance.create_context();
        Ok(Some(Self {
            connection,
            queue,
            state,
            method,
            context,
            popup,
            last_pointer_press: None,
        }))
    }

    /// Read and dispatch without blocking local IPC clients.
    pub fn pump(&mut self, instance: &mut Instance) -> Result<(), String> {
        self.queue
            .dispatch_pending(&mut self.state)
            .map_err(|e| e.to_string())?;
        self.connection.flush().map_err(|e| e.to_string())?;
        if let Some(guard) = self.queue.prepare_read() {
            let mut fd = libc::pollfd {
                fd: self.connection.as_fd().as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            if unsafe { libc::poll(&mut fd, 1, 0) } > 0 {
                guard.read().map_err(|e| e.to_string())?;
            }
        }
        self.queue
            .dispatch_pending(&mut self.state)
            .map_err(|e| e.to_string())?;
        let output_rows = self.state.popup_logical_height().map(|height| {
            fcitx_panel::vertical_rows_for_output(
                height,
                instance.snapshot(self.context).appearance.font_size,
            )
        });
        if instance.set_vertical_page_limit(output_rows) {
            self.apply(instance.presentation_updates(), self.state.serial)?;
        }
        let released = self.popup.reap(&mut self.state.released);
        let scale = self.state.popup_scale();
        let scale_changed = scale != self.popup.scale;
        if scale_changed {
            self.popup.scale = scale;
        }
        if released || scale_changed {
            if let Some(snapshot) = self.popup.pending.take().or_else(|| {
                scale_changed
                    .then(|| self.popup.current_snapshot.clone())
                    .flatten()
            }) {
                self.popup.render(&self.queue.handle(), &snapshot)?;
            }
        }
        let events = std::mem::take(&mut self.state.events);
        let stale_input = stale_input_before_sensitive(&events, self.state.sensitive);
        for (index, event) in events.into_iter().enumerate() {
            match event {
                NativeEvent::Activate { serial } => {
                    self.state.sensitive = false;
                    if self.state.virtual_keyboard.is_none() {
                        self.state.virtual_ready = false;
                        self.state.xkb = None;
                        if let (Some(manager), Some(seat)) =
                            (&self.state.virtual_manager, &self.state.seat)
                        {
                            self.state.virtual_keyboard = Some(manager.create_virtual_keyboard(
                                seat,
                                &self.queue.handle(),
                                (),
                            ));
                        }
                    }
                    if self.state.grab.is_none() {
                        self.state.grab = Some(self.method.grab_keyboard(&self.queue.handle(), ()));
                    }
                    self.apply(instance.focus_in(self.context), serial)?;
                }
                NativeEvent::Deactivate { serial } => {
                    self.last_pointer_press = None;
                    self.apply(instance.focus_out_cancel(self.context), serial)?;
                    self.state.sensitive = false;
                    self.state.forwarded.clear();
                    self.state.virtual_ready = false;
                    if let Some(grab) = self.state.grab.take() {
                        grab.release();
                    }
                    if let Some(keyboard) = self.state.virtual_keyboard.take() {
                        keyboard.destroy();
                    }
                }
                NativeEvent::Surround(info) => {
                    if !self.state.sensitive {
                        instance.surround_update(self.context, info);
                    }
                }
                NativeEvent::Sensitive { sensitive, serial } => {
                    if sensitive != self.state.sensitive {
                        self.last_pointer_press = None;
                        self.state.sensitive = sensitive;
                        if sensitive {
                            self.apply(instance.focus_out_cancel(self.context), serial)?;
                            instance.surround_update(self.context, SurroundInfo::default());
                        } else {
                            self.apply(instance.focus_in(self.context), serial)?;
                        }
                    }
                }
                NativeEvent::Key {
                    grab_id,
                    raw,
                    time,
                    pressed,
                    event,
                } => {
                    if self.state.grab.as_ref().map(Proxy::id) != Some(grab_id) {
                        continue;
                    }
                    if stale_input[index] {
                        if !pressed && self.state.forwarded.remove(&raw) {
                            self.forward_raw(time, raw, false)?;
                        }
                        continue;
                    }
                    if pressed {
                        if self.state.sensitive {
                            self.forward_raw(time, raw, true)?;
                            self.state.forwarded.insert(raw);
                            continue;
                        }
                        let effects = instance.key(self.context, event);
                        let forwarded = effects
                            .iter()
                            .any(|e| matches!(e, Effect::ForwardKey { .. }));
                        self.apply(effects, self.state.serial)?;
                        if forwarded {
                            self.forward_raw(time, raw, true)?;
                            self.state.forwarded.insert(raw);
                        }
                    } else {
                        if self.state.forwarded.remove(&raw) {
                            self.forward_raw(time, raw, false)?;
                        }
                        if !self.state.sensitive {
                            self.apply(instance.key(self.context, event), self.state.serial)?;
                        }
                    }
                }
                NativeEvent::PointerPress { x, y, time } => {
                    if stale_input[index]
                        || self.state.sensitive
                        || !instance.is_focused(self.context)
                    {
                        self.last_pointer_press = None;
                        continue;
                    }
                    let Some(displayed) = self.popup.displayed_snapshot.as_ref() else {
                        self.last_pointer_press = None;
                        continue;
                    };
                    let Some(slot) = self.popup.candidate_at(x, y) else {
                        self.last_pointer_press = None;
                        continue;
                    };
                    let current = instance.snapshot(self.context);
                    let same_page = current.engine == displayed.engine
                        && current.input == displayed.input
                        && current.page_index == displayed.page_index
                        && current.page_candidates().get(slot).map(|c| &c.text)
                            == displayed.page_candidates().get(slot).map(|c| &c.text);
                    if !same_page {
                        self.last_pointer_press = None;
                        continue;
                    }
                    let second_press = self.last_pointer_press.as_ref().is_some_and(
                        |(previous_time, previous_slot, previous_input, previous_page)| {
                            time.wrapping_sub(*previous_time) <= 400
                                && *previous_slot == slot
                                && previous_input == &displayed.input
                                && *previous_page == displayed.page_index
                        },
                    );
                    if second_press {
                        self.last_pointer_press = None;
                        self.apply(instance.select_slot(self.context, slot), self.state.serial)?;
                    } else {
                        self.last_pointer_press =
                            Some((time, slot, displayed.input.clone(), displayed.page_index));
                    }
                }
                NativeEvent::PointerScroll { forward } => {
                    self.last_pointer_press = None;
                    if stale_input[index]
                        || self.state.sensitive
                        || !instance.is_focused(self.context)
                    {
                        continue;
                    }
                    let Some(displayed) = self.popup.displayed_snapshot.as_ref() else {
                        continue;
                    };
                    let current = instance.snapshot(self.context);
                    if current.engine != displayed.engine
                        || current.input != displayed.input
                        || current.page_index != displayed.page_index
                    {
                        continue;
                    }
                    self.apply(instance.page(self.context, forward), self.state.serial)?;
                }
                NativeEvent::Unavailable => {
                    return Err("native input method became unavailable".into())
                }
            }
        }
        self.connection.flush().map_err(|e| e.to_string())
    }

    /// Release the core context after compositor loss.
    pub fn disconnect(self, instance: &mut Instance) {
        instance.disconnect(self.context);
    }

    pub fn context_id(&self) -> InputContextId {
        self.context
    }

    pub fn apply_reconfiguration(&mut self, effects: Vec<Effect>) -> Result<(), String> {
        self.apply(effects, self.state.serial)?;
        self.connection.flush().map_err(|e| e.to_string())
    }

    fn forward_raw(&self, time: u32, raw: u32, pressed: bool) -> Result<(), String> {
        if !self.state.virtual_ready {
            return Err("virtual keyboard keymap is unavailable for forwarding".into());
        }
        let keyboard = self
            .state
            .virtual_keyboard
            .as_ref()
            .ok_or("virtual keyboard is unavailable")?;
        keyboard.key(time, raw, u32::from(pressed));
        Ok(())
    }

    fn apply(&mut self, effects: Vec<Effect>, serial: u32) -> Result<(), String> {
        let mut commit = String::new();
        let mut preedit = None;
        let mut latest_snapshot = None;
        let mut hide = false;
        for effect in effects {
            match effect {
                Effect::Commit { text, .. } => {
                    commit.push_str(&text);
                }
                Effect::Update { snapshot, .. } => {
                    let cursor = snapshot.cursor_byte.min(i32::MAX as usize) as i32;
                    preedit = Some((snapshot.preedit.clone(), cursor));
                    latest_snapshot = Some(snapshot);
                    hide = false;
                }
                Effect::HideUi { .. } => {
                    preedit = Some((String::new(), 0));
                    hide = true;
                }
                Effect::ForwardKey { .. } => {}
            }
        }
        let changed = !commit.is_empty() || preedit.is_some();
        if !commit.is_empty() {
            self.method.commit_string(commit);
        }
        if let Some((text, cursor)) = preedit {
            self.method.set_preedit_string(text, cursor, cursor);
        }
        if changed {
            self.method.commit(serial);
        }
        if hide
            || latest_snapshot
                .as_ref()
                .is_some_and(|s: &Snapshot| s.candidates.is_empty())
        {
            self.last_pointer_press = None;
            self.popup.hide();
        } else if let Some(snapshot) = latest_snapshot {
            if self.popup.role.is_none() {
                self.popup.role = Some(self.method.get_input_popup_surface(
                    &self.popup.surface,
                    &self.queue.handle(),
                    (),
                ));
            }
            self.popup.render(&self.queue.handle(), &snapshot)?;
        }
        Ok(())
    }
}

impl Popup {
    fn hide(&mut self) {
        self.pending = None;
        self.current_snapshot = None;
        self.displayed_snapshot = None;
        self.candidate_regions.clear();
        if self.role.is_some() {
            self.surface.attach(None, 0, 0);
            self.surface.commit();
        }
    }

    fn reap(&mut self, released: &mut Vec<ObjectId>) -> bool {
        let had_releases = !released.is_empty();
        for id in released.drain(..) {
            if let Some(index) = self.buffers.iter().position(|item| item.buffer.id() == id) {
                let item = self.buffers.remove(index);
                item.buffer.destroy();
                item.pool.destroy();
            }
        }
        had_releases
    }

    fn candidate_at(&self, x: f64, y: f64) -> Option<usize> {
        self.candidate_regions
            .iter()
            .position(|region| region.contains_logical(x, y, self.displayed_scale))
    }

    fn render(&mut self, qh: &QueueHandle<State>, snapshot: &Snapshot) -> Result<(), String> {
        let candidates = snapshot.page_candidates();
        if candidates.is_empty() {
            self.hide();
            return Ok(());
        }
        self.current_snapshot = Some(snapshot.clone());
        // Bound both the number and total bytes of SHM buffers while a
        // compositor is slow to release them.
        if self.buffers.len() >= 16 {
            self.pending = Some(snapshot.clone());
            return Ok(());
        }
        self.pending = None;
        let labels: Vec<String> = candidates
            .iter()
            .map(|candidate| candidate.text.clone())
            .collect();
        let image = fcitx_panel::render(
            &fcitx_panel::Panel {
                engine: &snapshot.engine,
                input: &snapshot.input,
                candidates: &labels,
                page_index: snapshot.page_index,
                page_count: snapshot.page_count(),
                selected_slot: snapshot.selected_slot,
                vertical_candidates: snapshot.vertical_candidates,
                appearance: snapshot.appearance,
            },
            self.scale,
        )?
        .ok_or_else(|| "candidate image unexpectedly empty".to_string())?;
        let size = image.pixels.len();
        let outstanding: usize = self.buffers.iter().map(|item| item.bytes).sum();
        if outstanding.saturating_add(size) > MAX_POPUP_BUFFER_BYTES {
            self.pending = Some(snapshot.clone());
            return Ok(());
        }
        let mut file = tempfile::tempfile().map_err(|e| e.to_string())?;
        file.write_all(&image.pixels).map_err(|e| e.to_string())?;
        let pool = self.shm.create_pool(file.as_fd(), size as i32, qh, ());
        let buffer = pool.create_buffer(
            0,
            image.width,
            image.height,
            image.stride,
            wl_shm::Format::Argb8888,
            qh,
            (),
        );
        self.surface.set_buffer_scale(self.scale);
        self.surface.attach(Some(&buffer), 0, 0);
        self.surface.damage_buffer(0, 0, image.width, image.height);
        self.surface.commit();
        self.candidate_regions = image.candidate_regions;
        self.displayed_snapshot = Some(snapshot.clone());
        self.displayed_scale = self.scale;
        self.buffers.push(PopupBuffer {
            buffer,
            pool,
            bytes: size,
            _file: file,
        });
        Ok(())
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            wl_registry::Event::Global {
                name,
                interface,
                version,
            } if interface == "wl_output" && !state.outputs.iter().any(|(id, _)| *id == name) => {
                let output =
                    registry.bind::<wl_output::WlOutput, _, _>(name, version.min(4), qh, ());
                state.outputs.push((name, output));
            }
            wl_registry::Event::GlobalRemove { name } => {
                if let Some(index) = state.outputs.iter().position(|(id, _)| *id == name) {
                    let (_, output) = state.outputs.remove(index);
                    let id = output.id();
                    state.output_scales.remove(&id);
                    state.output_modes.remove(&id);
                    state.output_transforms.remove(&id);
                    state.popup_outputs.remove(&id);
                    if state.last_popup_output.as_ref() == Some(&id) {
                        state.last_popup_output = None;
                    }
                    if output.version() >= 3 {
                        output.release();
                    }
                }
            }
            _ => {}
        }
    }
}

delegate_noop!(State: ignore manager::ZwpInputMethodManagerV2);
delegate_noop!(State: ignore virtual_manager::ZwpVirtualKeyboardManagerV1);
delegate_noop!(State: ignore virtual_keyboard::ZwpVirtualKeyboardV1);
delegate_noop!(State: ignore wl_compositor::WlCompositor);
delegate_noop!(State: ignore wl_shm::WlShm);
delegate_noop!(State: ignore wl_shm_pool::WlShmPool);

impl Dispatch<wl_seat::WlSeat, ()> for State {
    fn event(
        state: &mut Self,
        seat: &wl_seat::WlSeat,
        event: wl_seat::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities { capabilities } = event {
            let has_pointer = matches!(capabilities, WEnum::Value(caps) if caps.contains(wl_seat::Capability::Pointer));
            if has_pointer && state.pointer.is_none() {
                state.pointer = Some(seat.get_pointer(qh, ()));
            } else if !has_pointer {
                if let Some(pointer) = state.pointer.take() {
                    if pointer.version() >= 3 {
                        pointer.release();
                    }
                }
                state.pointer_surface = None;
                state.pointer_button_down = false;
            }
        }
    }
}

impl Dispatch<wl_pointer::WlPointer, ()> for State {
    fn event(
        state: &mut Self,
        pointer: &wl_pointer::WlPointer,
        event: wl_pointer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if state.pointer.as_ref().map(Proxy::id) != Some(pointer.id()) {
            return;
        }
        match event {
            wl_pointer::Event::Enter {
                surface,
                surface_x,
                surface_y,
                ..
            } => {
                state.pointer_surface = Some(surface.id());
                state.pointer_position = (surface_x, surface_y);
            }
            wl_pointer::Event::Leave { surface, .. } => {
                if state.pointer_surface.as_ref() == Some(&surface.id()) {
                    state.pointer_surface = None;
                    state.pointer_button_down = false;
                }
            }
            wl_pointer::Event::Motion {
                surface_x,
                surface_y,
                ..
            } => state.pointer_position = (surface_x, surface_y),
            wl_pointer::Event::Button {
                time,
                button: 0x110,
                state: button_state,
                ..
            } => {
                let pressed =
                    matches!(button_state, WEnum::Value(wl_pointer::ButtonState::Pressed));
                if pressed
                    && !state.pointer_button_down
                    && state.pointer_surface == state.popup_surface
                {
                    let (x, y) = state.pointer_position;
                    state.events.push(NativeEvent::PointerPress { x, y, time });
                }
                state.pointer_button_down = pressed;
            }
            wl_pointer::Event::Axis { axis, value, .. }
                if matches!(axis, WEnum::Value(wl_pointer::Axis::VerticalScroll))
                    && state.pointer_surface == state.popup_surface
                    && value != 0.0 =>
            {
                state.events.push(NativeEvent::PointerScroll {
                    forward: value > 0.0,
                });
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_output::WlOutput, ()> for State {
    fn event(
        app: &mut Self,
        output: &wl_output::WlOutput,
        event: wl_output::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if !app
            .outputs
            .iter()
            .any(|(_, bound)| bound.id() == output.id())
        {
            return;
        }
        match event {
            wl_output::Event::Scale { factor } => {
                app.output_scales.insert(output.id(), factor.max(1));
            }
            wl_output::Event::Geometry { transform, .. } => {
                app.output_transforms
                    .insert(output.id(), u32::from(transform));
            }
            wl_output::Event::Mode {
                flags,
                width,
                height,
                ..
            } if u32::from(flags) & 1 != 0 && width > 0 && height > 0 => {
                app.output_modes.insert(output.id(), (width, height));
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_surface::WlSurface, ()> for State {
    fn event(
        app: &mut Self,
        _: &wl_surface::WlSurface,
        event: wl_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_surface::Event::Enter { output } => {
                app.last_popup_output = Some(output.id());
                app.popup_outputs.insert(output.id());
            }
            wl_surface::Event::Leave { output } => {
                app.popup_outputs.remove(&output.id());
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_buffer::WlBuffer, ()> for State {
    fn event(
        app: &mut Self,
        buffer: &wl_buffer::WlBuffer,
        event: wl_buffer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = event {
            app.released.push(buffer.id());
        }
    }
}

impl Dispatch<popup_surface::ZwpInputPopupSurfaceV2, ()> for State {
    fn event(
        app: &mut Self,
        _: &popup_surface::ZwpInputPopupSurfaceV2,
        event: popup_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let popup_surface::Event::TextInputRectangle { .. } = event {
            app.popup_rect_seen = true;
        }
    }
}

impl Dispatch<method::ZwpInputMethodV2, ()> for State {
    fn event(
        app: &mut Self,
        _: &method::ZwpInputMethodV2,
        event: method::Event,
        _: &(),
        _: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            method::Event::Activate => {
                app.pending_active = Some(true);
                app.pending_sensitive = Some(false);
            }
            method::Event::Deactivate => {
                app.pending_active = Some(false);
                app.pending_surround = None;
                app.pending_sensitive = None;
            }
            method::Event::SurroundingText { text, cursor, .. } => {
                let cursor = cursor as usize;
                if cursor <= text.len() && text.is_char_boundary(cursor) {
                    app.pending_surround = Some(SurroundInfo { text, cursor });
                }
            }
            method::Event::ContentType { hint, purpose } => {
                app.pending_sensitive =
                    Some(content_type_is_sensitive(hint.into(), purpose.into()));
            }
            method::Event::Done => {
                app.serial = app.serial.wrapping_add(1);
                if let Some(active) = app.pending_active.take() {
                    if active {
                        app.events
                            .push(NativeEvent::Activate { serial: app.serial });
                    } else {
                        app.events
                            .push(NativeEvent::Deactivate { serial: app.serial });
                    }
                }
                if let Some(sensitive) = app.pending_sensitive.take() {
                    app.events.push(NativeEvent::Sensitive {
                        sensitive,
                        serial: app.serial,
                    });
                }
                if let Some(info) = app.pending_surround.take() {
                    app.events.push(NativeEvent::Surround(info));
                }
            }
            method::Event::Unavailable => app.events.push(NativeEvent::Unavailable),
            _ => {}
        }
    }
}

impl Dispatch<grab::ZwpInputMethodKeyboardGrabV2, ()> for State {
    fn event(
        app: &mut Self,
        keyboard_grab: &grab::ZwpInputMethodKeyboardGrabV2,
        event: grab::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if app.grab.as_ref().map(Proxy::id) != Some(keyboard_grab.id()) {
            return;
        }
        match event {
            grab::Event::Keymap { format, fd, size } => {
                app.xkb = None;
                app.virtual_ready = false;
                // wl_keyboard may report no keymap while a seat has no
                // configured keyboard, or when its last virtual keyboard
                // disappears. A later keymap can make the grab usable.
                if matches!(format, WEnum::Value(wl_keyboard::KeymapFormat::NoKeymap)) {
                    return;
                }
                if !matches!(format, WEnum::Value(wl_keyboard::KeymapFormat::XkbV1))
                    || size == 0
                    || size > 1_048_576
                {
                    app.events.push(NativeEvent::Unavailable);
                    return;
                }
                let mut file = std::fs::File::from(fd);
                let mut bytes = vec![0; size as usize];
                if file.seek(SeekFrom::Start(0)).is_err()
                    || file.read_exact(&mut bytes).is_err()
                    || bytes.last() != Some(&0)
                {
                    app.events.push(NativeEvent::Unavailable);
                    return;
                }
                bytes.pop();
                if let Ok(text) = String::from_utf8(bytes) {
                    let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
                    if let Some(keymap) = xkb::Keymap::new_from_string(
                        &context,
                        text,
                        xkb::KEYMAP_FORMAT_TEXT_V1,
                        xkb::KEYMAP_COMPILE_NO_FLAGS,
                    ) {
                        app.xkb = Some(xkb::State::new(&keymap));
                    }
                }
                if app.xkb.is_some() {
                    if let Some(keyboard) = &app.virtual_keyboard {
                        keyboard.keymap(1, file.as_fd(), size);
                        app.virtual_ready = true;
                    }
                }
                if !app.virtual_ready {
                    app.events.push(NativeEvent::Unavailable);
                }
            }
            grab::Event::Modifiers {
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
                ..
            } => {
                if app.virtual_ready {
                    let keyboard = app
                        .virtual_keyboard
                        .as_ref()
                        .expect("ready keyboard exists");
                    keyboard.modifiers(mods_depressed, mods_latched, mods_locked, group);
                }
                if let Some(state) = &mut app.xkb {
                    state.update_mask(mods_depressed, mods_latched, mods_locked, 0, 0, group);
                    let mut mask = 0;
                    for (name, bit) in [
                        (xkb::MOD_NAME_SHIFT, modifiers::SHIFT),
                        (xkb::MOD_NAME_CAPS, modifiers::CAPS_LOCK),
                        (xkb::MOD_NAME_CTRL, modifiers::CTRL),
                        (xkb::MOD_NAME_ALT, modifiers::ALT),
                        (xkb::MOD_NAME_LOGO, modifiers::SUPER),
                    ] {
                        if state.mod_name_is_active(name, xkb::STATE_MODS_EFFECTIVE) {
                            mask |= bit;
                        }
                    }
                    app.modifiers = mask;
                }
            }
            grab::Event::Key {
                time, key, state, ..
            } => {
                let pressed = matches!(state, WEnum::Value(wl_keyboard::KeyState::Pressed));
                let Some(xkb) = &app.xkb else {
                    return;
                };
                let code = xkb::Keycode::new(key + 8);
                let symbol = xkb.key_get_one_sym(code).raw();
                app.events.push(NativeEvent::Key {
                    grab_id: keyboard_grab.id(),
                    raw: key,
                    time,
                    pressed,
                    event: KeyEvent {
                        key: normalize(symbol),
                        pressed,
                        modifiers: app.modifiers,
                    },
                });
            }
            _ => {}
        }
    }
}

fn normalize(symbol: u32) -> Key {
    match symbol {
        xkeysym::key::space => Key::Space,
        xkeysym::key::Return | xkeysym::key::KP_Enter => Key::Enter,
        xkeysym::key::BackSpace => Key::Backspace,
        xkeysym::key::Up => Key::Up,
        xkeysym::key::Down => Key::Down,
        xkeysym::key::Left => Key::Left,
        xkeysym::key::Right => Key::Right,
        xkeysym::key::Escape => Key::Escape,
        xkeysym::key::Shift_L | xkeysym::key::Shift_R => Key::Shift,
        _ => xkeysym::Keysym::new(symbol)
            .key_char()
            .map(Key::Character)
            .unwrap_or(Key::Unknown),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        content_type_is_sensitive, logical_output_height, stale_input_before_sensitive, NativeEvent,
    };
    use fcitx_core::{Key, KeyEvent};
    use wayland_client::backend::ObjectId;

    #[test]
    fn rotated_output_uses_the_transformed_logical_height() {
        assert_eq!(logical_output_height((2560, 1440), 2, 0), 720);
        for transform in [1, 3, 5, 7] {
            assert_eq!(logical_output_height((2560, 1440), 2, transform), 1280);
        }
        assert_eq!(logical_output_height((2560, 1440), 2, 2), 720);
        assert_eq!(logical_output_height((2560, 1440), 2, 4), 720);
        assert_eq!(logical_output_height((2560, 1440), 2, 6), 720);
    }

    #[test]
    fn sensitive_wayland_content_types() {
        assert!(content_type_is_sensitive(0, 8));
        assert!(content_type_is_sensitive(0, 9));
        assert!(content_type_is_sensitive(0x40, 0));
        assert!(content_type_is_sensitive(0x80, 0));
        assert!(!content_type_is_sensitive(0, 0));
        assert!(!content_type_is_sensitive(0x100, 0));
    }

    #[test]
    fn repeated_sensitive_state_does_not_discard_password_keys() {
        let key = || NativeEvent::Key {
            grab_id: ObjectId::null(),
            raw: 31,
            time: 0,
            pressed: true,
            event: KeyEvent {
                key: Key::Character('s'),
                pressed: true,
                modifiers: 0,
            },
        };
        let events = vec![
            key(),
            NativeEvent::Sensitive {
                sensitive: true,
                serial: 1,
            },
            key(),
        ];
        assert_eq!(
            stale_input_before_sensitive(&events, false),
            vec![true, false, false]
        );
        assert_eq!(
            stale_input_before_sensitive(&events, true),
            vec![false, false, false]
        );
    }

    #[test]
    fn pointer_actions_before_sensitive_field_are_stale() {
        let events = vec![
            NativeEvent::PointerPress {
                x: 20.0,
                y: 40.0,
                time: 1,
            },
            NativeEvent::PointerScroll { forward: true },
            NativeEvent::Sensitive {
                sensitive: true,
                serial: 1,
            },
        ];
        assert_eq!(
            stale_input_before_sensitive(&events, false),
            vec![true, true, false]
        );
    }
}
