//! KWin's input-method-v1 connection is private to the process it starts.
//! This process adapts that connection to the resident fcitxd's own IPC.
//! It never creates an engine or a second daemon.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::fd::AsFd;

use fcitx_core::modifiers;
use fcitx_ipc::{Client, Request, Response};
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::{
    wl_buffer, wl_compositor, wl_keyboard, wl_output, wl_registry, wl_shm, wl_shm_pool, wl_surface,
};
use wayland_client::{
    backend::ObjectId, delegate_noop, event_created_child, Connection, Dispatch, EventQueue, Proxy,
    QueueHandle, WEnum,
};
use wayland_protocols::wp::input_method::zv1::client::{
    zwp_input_method_context_v1 as context, zwp_input_method_v1 as method,
    zwp_input_panel_surface_v1 as panel_surface, zwp_input_panel_v1 as panel,
};
use xkbcommon::xkb;

const MAX_POPUP_BUFFER_BYTES: usize = 64 * 1024 * 1024;

fn content_type_is_sensitive(hint: u32, purpose: u32) -> bool {
    hint & (0x40 | 0x80) != 0 || matches!(purpose, 8 | 9)
}

enum Event {
    Activate(context::ZwpInputMethodContextV1),
    Deactivate(ObjectId),
    Serial(ObjectId, u32),
    Surround(ObjectId, String, usize),
    Sensitive(ObjectId, bool),
    Reset(ObjectId),
    Modifiers {
        keyboard: ObjectId,
        serial: u32,
        depressed: u32,
        latched: u32,
        locked: u32,
        group: u32,
    },
    Key {
        keyboard: ObjectId,
        serial: u32,
        time: u32,
        raw: u32,
        pressed: bool,
        keysym: u32,
        modifiers: u32,
    },
}

fn stale_keys_before_sensitive(events: &[Event], initial_sensitive: bool) -> Vec<bool> {
    let mut current_sensitive = initial_sensitive;
    let mut transitions = vec![false; events.len()];
    for (index, event) in events.iter().enumerate() {
        match event {
            Event::Activate(_) | Event::Deactivate(_) => current_sensitive = false,
            Event::Sensitive(_, sensitive) => {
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
            Event::Activate(_) | Event::Deactivate(_) => next_is_sensitive = false,
            Event::Sensitive(_, _) if transitions[index] => next_is_sensitive = true,
            Event::Key { .. } => stale[index] = next_is_sensitive,
            _ => {}
        }
    }
    stale
}

#[derive(Default)]
struct State {
    events: Vec<Event>,
    xkb: Option<xkb::State>,
    modifiers: u32,
    keyboard: Option<ObjectId>,
    released: Vec<ObjectId>,
    outputs: Vec<(u32, wl_output::WlOutput)>,
    output_scales: HashMap<ObjectId, i32>,
    popup_outputs: HashSet<ObjectId>,
    last_popup_output: Option<ObjectId>,
}

impl State {
    fn popup_scale(&self) -> i32 {
        self.outputs
            .iter()
            .filter(|(_, output)| self.popup_outputs.contains(&output.id()))
            .map(|(_, output)| self.output_scales.get(&output.id()).copied().unwrap_or(1))
            .max()
            .or_else(|| {
                self.last_popup_output
                    .as_ref()
                    .and_then(|id| self.output_scales.get(id).copied())
            })
            .unwrap_or(1)
            .clamp(1, 8)
    }
}

struct Buffer {
    buffer: wl_buffer::WlBuffer,
    pool: wl_shm_pool::WlShmPool,
    bytes: usize,
    _file: std::fs::File,
}

struct Popup {
    surface: wl_surface::WlSurface,
    _role: panel_surface::ZwpInputPanelSurfaceV1,
    shm: wl_shm::WlShm,
    buffers: Vec<Buffer>,
    scale: i32,
    current: Option<PanelData>,
    pending: bool,
}

#[derive(Clone)]
struct PanelData {
    engine: String,
    input: String,
    candidates: Vec<String>,
    page_index: usize,
    page_count: usize,
    selected_slot: usize,
    vertical_candidates: bool,
    theme: String,
    font_size: u8,
}

struct Active {
    context: context::ZwpInputMethodContextV1,
    keyboard: wl_keyboard::WlKeyboard,
    client: Option<Client>,
    serial: u32,
    forwarded: HashSet<u32>,
    surround: Option<(String, usize)>,
    pending_surround: Option<(String, usize)>,
    sensitive: bool,
}

struct Adapter {
    connection: Connection,
    queue: EventQueue<State>,
    state: State,
    active: Option<Active>,
    popup: Popup,
}

impl Adapter {
    fn connect() -> Result<Self, String> {
        if std::env::var_os("WAYLAND_SOCKET").is_none() {
            return Err("KWin must launch this adapter with its private WAYLAND_SOCKET".into());
        }
        let connection = Connection::connect_to_env().map_err(|e| e.to_string())?;
        let (globals, mut queue) =
            registry_queue_init::<State>(&connection).map_err(|e| e.to_string())?;
        let qh = queue.handle();
        let _method = globals
            .bind::<method::ZwpInputMethodV1, _, _>(&qh, 1..=1, ())
            .map_err(|_| "KWin did not expose input-method-v1 on its private socket")?;
        let panel = globals
            .bind::<panel::ZwpInputPanelV1, _, _>(&qh, 1..=1, ())
            .map_err(|_| "KWin did not expose input-panel-v1 on its private socket")?;
        let compositor = globals
            .bind::<wl_compositor::WlCompositor, _, _>(&qh, 4..=4, ())
            .map_err(|_| "KWin did not expose wl_compositor v4")?;
        let shm = globals
            .bind::<wl_shm::WlShm, _, _>(&qh, 1..=1, ())
            .map_err(|_| "KWin did not expose wl_shm")?;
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
        let surface = compositor.create_surface(&qh, ());
        let role = panel.get_input_panel_surface(&surface, &qh, ());
        role.set_overlay_panel();
        let mut state = State {
            outputs,
            ..Default::default()
        };
        queue.roundtrip(&mut state).map_err(|e| e.to_string())?;
        Ok(Self {
            connection,
            queue,
            state,
            active: None,
            popup: Popup {
                surface,
                _role: role,
                shm,
                buffers: Vec::new(),
                scale: 1,
                current: None,
                pending: false,
            },
        })
    }

    fn run(&mut self) -> Result<(), String> {
        loop {
            let released = self.popup.reap(&mut self.state.released);
            let scale = self.state.popup_scale();
            let scale_changed = scale != self.popup.scale;
            self.popup.scale = scale;
            if scale_changed || (released && self.popup.pending) {
                self.popup.render_current(&self.queue.handle())?;
            }
            let events = std::mem::take(&mut self.state.events);
            let stale_keys = stale_keys_before_sensitive(
                &events,
                self.active.as_ref().is_some_and(|active| active.sensitive),
            );
            for (index, event) in events.into_iter().enumerate() {
                if stale_keys[index] {
                    if let Event::Key {
                        keyboard,
                        serial,
                        time,
                        raw,
                        pressed: false,
                        ..
                    } = event
                    {
                        if let Some(active) = self
                            .active
                            .as_mut()
                            .filter(|active| active.keyboard.id() == keyboard)
                        {
                            if active.forwarded.remove(&raw) {
                                active.context.key(serial, time, raw, 0);
                            }
                        }
                    }
                    continue;
                }
                self.handle(event)?;
            }
            self.connection.flush().map_err(|e| e.to_string())?;
            self.queue
                .blocking_dispatch(&mut self.state)
                .map_err(|e| e.to_string())?;
        }
    }

    fn handle(&mut self, event: Event) -> Result<(), String> {
        match event {
            Event::Activate(context) => {
                self.deactivate();
                let keyboard = context.grab_keyboard(&self.queue.handle(), ());
                self.state.keyboard = Some(keyboard.id());
                self.state.xkb = None;
                self.state.modifiers = 0;
                self.active = Some(Active {
                    context,
                    keyboard,
                    client: None,
                    serial: 0,
                    forwarded: HashSet::new(),
                    surround: None,
                    pending_surround: None,
                    sensitive: false,
                });
                self.reconnect()?;
            }
            Event::Deactivate(id) => {
                if self
                    .active
                    .as_ref()
                    .is_some_and(|active| active.context.id() == id)
                {
                    self.deactivate();
                }
            }
            Event::Serial(id, serial) => {
                if let Some(active) = self
                    .active
                    .as_mut()
                    .filter(|active| active.context.id() == id)
                {
                    active.serial = serial;
                }
                let update = self.active.as_mut().and_then(|active| {
                    if active.context.id() == id && !active.sensitive {
                        let update = active.pending_surround.take();
                        if let Some(info) = &update {
                            active.surround = Some(info.clone());
                        }
                        update
                    } else {
                        active.pending_surround = None;
                        None
                    }
                });
                if let Some((text, cursor)) = update {
                    if let Some(effects) =
                        self.request_active(&Request::Surround { text, cursor })?
                    {
                        self.apply(effects)?;
                    }
                }
            }
            Event::Surround(id, text, cursor) => {
                if let Some(active) = self
                    .active
                    .as_mut()
                    .filter(|active| active.context.id() == id)
                {
                    active.pending_surround = Some((text, cursor));
                }
            }
            Event::Sensitive(id, sensitive) => {
                let Some(active) = self.active.as_mut().filter(|a| a.context.id() == id) else {
                    return Ok(());
                };
                if active.sensitive != sensitive {
                    active.sensitive = sensitive;
                    if sensitive {
                        active.surround = None;
                        active.pending_surround = None;
                        let effects = active
                            .client
                            .as_mut()
                            .and_then(|c| c.request(&Request::CancelFocus {}));
                        if let Some(effects) = effects {
                            self.apply(effects)?;
                        }
                        if let Some(active) = self.active.as_ref() {
                            active.context.preedit_string(
                                active.serial,
                                String::new(),
                                String::new(),
                            );
                        }
                        self.popup.hide();
                    } else if let Some(effects) = self.request_active(&Request::Focus {})? {
                        self.apply(effects)?;
                    }
                }
            }
            Event::Reset(id) => {
                if let Some(active) = self
                    .active
                    .as_mut()
                    .filter(|active| active.context.id() == id)
                {
                    if active.sensitive {
                        return Ok(());
                    }
                    let _ = active;
                    if let Some(effects) = self.request_active(&Request::CancelFocus {})? {
                        self.apply(effects)?;
                    }
                    if let Some(effects) = self.request_active(&Request::Focus {})? {
                        self.apply(effects)?;
                    }
                }
            }
            Event::Modifiers {
                keyboard,
                serial,
                depressed,
                latched,
                locked,
                group,
            } => {
                if let Some(active) = self
                    .active
                    .as_ref()
                    .filter(|active| active.keyboard.id() == keyboard)
                {
                    active
                        .context
                        .modifiers(serial, depressed, latched, locked, group);
                }
            }
            Event::Key {
                keyboard,
                serial,
                time,
                raw,
                pressed,
                keysym,
                modifiers,
            } => {
                let Some(active) = self
                    .active
                    .as_mut()
                    .filter(|active| active.keyboard.id() == keyboard)
                else {
                    return Ok(());
                };
                if pressed {
                    if active.sensitive {
                        active.context.key(serial, time, raw, 1);
                        active.forwarded.insert(raw);
                        return Ok(());
                    }
                    let _ = active;
                    let effects = self.request_active(&Request::Key {
                        keysym,
                        modifiers,
                        utf8: xkb::Keysym::new(keysym).key_char().map(|c| c.to_string()),
                    })?;
                    let forwarded = effects.as_ref().is_none_or(|effects| {
                        effects
                            .iter()
                            .any(|effect| matches!(effect, Response::ForwardKey))
                    });
                    if let Some(effects) = effects {
                        self.apply(effects)?;
                    }
                    if forwarded {
                        let active = self.active.as_mut().expect("active context");
                        active.context.key(serial, time, raw, 1);
                        active.forwarded.insert(raw);
                    }
                } else {
                    let shift_release = !active.sensitive && matches!(keysym, 0xffe1 | 0xffe2);
                    if active.forwarded.remove(&raw) {
                        active.context.key(serial, time, raw, 0);
                    }
                    if shift_release {
                        let effects =
                            self.request_active(&Request::KeyRelease { keysym, modifiers })?;
                        if let Some(effects) = effects {
                            self.apply(effects)?;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn request_active(&mut self, request: &Request) -> Result<Option<Vec<Response>>, String> {
        let needs_reconnect = self.active.as_ref().is_some_and(|active| {
            active
                .client
                .as_ref()
                .is_none_or(|client| !client.connection_is_current())
        });
        if needs_reconnect && !self.reconnect()? {
            return Ok(None);
        }
        if let Some(effects) = self
            .active
            .as_mut()
            .and_then(|active| active.client.as_mut())
            .and_then(|client| client.request(request))
        {
            return Ok(Some(effects));
        }
        if !self.reconnect()? {
            return Ok(None);
        }
        let effects = self
            .active
            .as_mut()
            .and_then(|active| active.client.as_mut())
            .and_then(|client| client.request(request));
        if effects.is_none() {
            self.invalidate_daemon();
        }
        Ok(effects)
    }

    fn invalidate_daemon(&mut self) {
        if let Some(active) = self.active.as_mut() {
            active.client = None;
            active
                .context
                .preedit_string(active.serial, String::new(), String::new());
        }
        self.popup.hide();
    }

    fn reconnect(&mut self) -> Result<bool, String> {
        let Some(active) = self.active.as_ref() else {
            return Ok(false);
        };
        let surround = active.surround.clone();
        self.invalidate_daemon();
        let Some(mut client) = Client::connect() else {
            return Ok(false);
        };
        if client
            .request(&Request::Hello {
                client: "kwin-v1".into(),
                app_id: None,
            })
            .is_none()
        {
            return Ok(false);
        }
        let Some(mut effects) = client.request(&Request::Focus {}) else {
            return Ok(false);
        };
        if let Some((text, cursor)) = surround {
            let Some(update) = client.request(&Request::Surround { text, cursor }) else {
                return Ok(false);
            };
            effects.extend(update);
        }
        self.active.as_mut().expect("active context").client = Some(client);
        self.apply(effects)?;
        Ok(true)
    }

    fn apply(&mut self, effects: Vec<Response>) -> Result<(), String> {
        let Some(active) = self.active.as_mut() else {
            return Ok(());
        };
        for effect in effects {
            match effect {
                Response::Commit { text } => active.context.commit_string(active.serial, text),
                Response::Update {
                    preedit,
                    cursor_byte,
                    engine,
                    input,
                    candidates,
                    page_index,
                    page_count,
                    selected_slot,
                    vertical_candidates,
                    theme,
                    font_size,
                } => {
                    active
                        .context
                        .preedit_cursor(cursor_byte.min(i32::MAX as usize) as i32);
                    active
                        .context
                        .preedit_string(active.serial, preedit, String::new());
                    self.popup.render(
                        &self.queue.handle(),
                        PanelData {
                            engine,
                            input,
                            candidates,
                            page_index,
                            page_count,
                            selected_slot,
                            vertical_candidates,
                            theme,
                            font_size,
                        },
                    )?;
                }
                Response::Hide => {
                    active
                        .context
                        .preedit_string(active.serial, String::new(), String::new());
                    self.popup.hide();
                }
                Response::ForwardKey
                | Response::SourceChanged { .. }
                | Response::EngineStatus { .. }
                | Response::UserWordChanged { .. }
                | Response::UserWords { .. }
                | Response::LearningCleared { .. } => {}
                Response::Ready { .. } | Response::Done => {
                    return Err("unexpected daemon response".into())
                }
            }
        }
        Ok(())
    }

    fn deactivate(&mut self) {
        if let Some(mut active) = self.active.take() {
            if let Some(mut client) = active.client.take() {
                if client.connection_is_current() {
                    let _ = client.request(&Request::CancelFocus {});
                }
            }
            active.context.destroy();
        }
        self.state.keyboard = None;
        self.state.xkb = None;
        self.state.modifiers = 0;
        self.popup.hide();
    }
}

impl Popup {
    fn hide(&mut self) {
        self.current = None;
        self.pending = false;
        self.surface.attach(None, 0, 0);
        self.surface.commit();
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

    fn render(&mut self, qh: &QueueHandle<State>, panel: PanelData) -> Result<(), String> {
        if panel.candidates.is_empty() {
            self.hide();
            return Ok(());
        }
        self.current = Some(panel);
        self.render_current(qh)
    }

    fn render_current(&mut self, qh: &QueueHandle<State>) -> Result<(), String> {
        let Some(panel) = &self.current else {
            return Ok(());
        };
        // Keep a stalled compositor from retaining too many SHM buffers.
        if self.buffers.len() >= 16 {
            self.pending = true;
            return Ok(());
        }
        let image = fcitx_panel::render(
            &fcitx_panel::Panel {
                engine: &panel.engine,
                input: &panel.input,
                candidates: &panel.candidates,
                page_index: panel.page_index,
                page_count: panel.page_count,
                selected_slot: panel.selected_slot,
                vertical_candidates: panel.vertical_candidates,
                appearance: fcitx_panel::appearance(&panel.theme, panel.font_size),
            },
            self.scale,
        )?
        .ok_or_else(|| "candidate image unexpectedly empty".to_string())?;
        self.pending = false;
        let size = image.pixels.len();
        let outstanding: usize = self.buffers.iter().map(|item| item.bytes).sum();
        if outstanding.saturating_add(size) > MAX_POPUP_BUFFER_BYTES {
            self.pending = true;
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
        self.buffers.push(Buffer {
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

delegate_noop!(State: ignore wl_compositor::WlCompositor);
delegate_noop!(State: ignore wl_shm::WlShm);
delegate_noop!(State: ignore wl_shm_pool::WlShmPool);
delegate_noop!(State: ignore panel::ZwpInputPanelV1);
delegate_noop!(State: ignore panel_surface::ZwpInputPanelSurfaceV1);

impl Dispatch<wl_output::WlOutput, ()> for State {
    fn event(
        state: &mut Self,
        output: &wl_output::WlOutput,
        event: wl_output::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Scale { factor } = event {
            if state
                .outputs
                .iter()
                .any(|(_, bound)| bound.id() == output.id())
            {
                state.output_scales.insert(output.id(), factor.max(1));
            }
        }
    }
}

impl Dispatch<wl_surface::WlSurface, ()> for State {
    fn event(
        state: &mut Self,
        _: &wl_surface::WlSurface,
        event: wl_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_surface::Event::Enter { output } => {
                state.last_popup_output = Some(output.id());
                state.popup_outputs.insert(output.id());
            }
            wl_surface::Event::Leave { output } => {
                state.popup_outputs.remove(&output.id());
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_buffer::WlBuffer, ()> for State {
    fn event(
        state: &mut Self,
        buffer: &wl_buffer::WlBuffer,
        event: wl_buffer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = event {
            state.released.push(buffer.id());
        }
    }
}

impl Dispatch<method::ZwpInputMethodV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &method::ZwpInputMethodV1,
        event: method::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            method::Event::Activate { id } => state.events.push(Event::Activate(id)),
            method::Event::Deactivate { context } => {
                state.events.push(Event::Deactivate(context.id()))
            }
            _ => {}
        }
    }

    event_created_child!(State, method::ZwpInputMethodV1, [
        method::EVT_ACTIVATE_OPCODE => (context::ZwpInputMethodContextV1, ()),
    ]);
}

impl Dispatch<context::ZwpInputMethodContextV1, ()> for State {
    fn event(
        state: &mut Self,
        context: &context::ZwpInputMethodContextV1,
        event: context::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            context::Event::CommitState { serial } => {
                state.events.push(Event::Serial(context.id(), serial))
            }
            context::Event::SurroundingText { text, cursor, .. } => {
                let cursor = cursor as usize;
                if cursor <= text.len() && text.is_char_boundary(cursor) {
                    state
                        .events
                        .push(Event::Surround(context.id(), text, cursor));
                }
            }
            context::Event::ContentType { hint, purpose } => state.events.push(Event::Sensitive(
                context.id(),
                content_type_is_sensitive(hint, purpose),
            )),
            context::Event::Reset => state.events.push(Event::Reset(context.id())),
            _ => {}
        }
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for State {
    fn event(
        state: &mut Self,
        keyboard: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if state.keyboard.as_ref() != Some(&keyboard.id()) {
            return;
        }
        match event {
            wl_keyboard::Event::Keymap { format, fd, size } => {
                state.xkb = None;
                if !matches!(format, WEnum::Value(wl_keyboard::KeymapFormat::XkbV1))
                    || size == 0
                    || size > 1_048_576
                {
                    return;
                }
                let mut file = std::fs::File::from(fd);
                let mut bytes = vec![0; size as usize];
                if file.seek(SeekFrom::Start(0)).is_err()
                    || file.read_exact(&mut bytes).is_err()
                    || bytes.last() != Some(&0)
                {
                    return;
                }
                bytes.pop();
                let Ok(text) = String::from_utf8(bytes) else {
                    return;
                };
                let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
                if let Some(keymap) = xkb::Keymap::new_from_string(
                    &context,
                    text,
                    xkb::KEYMAP_FORMAT_TEXT_V1,
                    xkb::KEYMAP_COMPILE_NO_FLAGS,
                ) {
                    state.xkb = Some(xkb::State::new(&keymap));
                }
            }
            wl_keyboard::Event::Modifiers {
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
                ..
            } => {
                if let Some(xkb) = &mut state.xkb {
                    xkb.update_mask(mods_depressed, mods_latched, mods_locked, 0, 0, group);
                    let mut mask = 0;
                    for (name, bit) in [
                        (xkb::MOD_NAME_SHIFT, modifiers::SHIFT),
                        (xkb::MOD_NAME_CAPS, modifiers::CAPS_LOCK),
                        (xkb::MOD_NAME_CTRL, modifiers::CTRL),
                        (xkb::MOD_NAME_ALT, modifiers::ALT),
                        (xkb::MOD_NAME_LOGO, modifiers::SUPER),
                    ] {
                        if xkb.mod_name_is_active(name, xkb::STATE_MODS_EFFECTIVE) {
                            mask |= bit;
                        }
                    }
                    state.modifiers = mask;
                }
                if let wl_keyboard::Event::Modifiers { serial, .. } = event {
                    state.events.push(Event::Modifiers {
                        keyboard: keyboard.id(),
                        serial,
                        depressed: mods_depressed,
                        latched: mods_latched,
                        locked: mods_locked,
                        group,
                    });
                }
            }
            wl_keyboard::Event::Key {
                serial,
                time,
                key,
                state: key_state,
            } => {
                let keysym = state
                    .xkb
                    .as_ref()
                    .map(|xkb| xkb.key_get_one_sym(xkb::Keycode::new(key + 8)).raw())
                    .unwrap_or(0);
                state.events.push(Event::Key {
                    keyboard: keyboard.id(),
                    serial,
                    time,
                    raw: key,
                    pressed: matches!(key_state, WEnum::Value(wl_keyboard::KeyState::Pressed)),
                    keysym,
                    modifiers: state.modifiers,
                });
            }
            _ => {}
        }
    }
}

fn main() {
    let result = Adapter::connect().and_then(|mut adapter| adapter.run());
    if let Err(error) = result {
        eprintln!("fcitx-kwin: {error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::{content_type_is_sensitive, stale_keys_before_sensitive, Event};
    use wayland_client::backend::ObjectId;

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
        let key = || Event::Key {
            keyboard: ObjectId::null(),
            serial: 1,
            time: 0,
            raw: 31,
            pressed: true,
            keysym: 0,
            modifiers: 0,
        };
        let events = vec![key(), Event::Sensitive(ObjectId::null(), true), key()];
        assert_eq!(
            stale_keys_before_sensitive(&events, false),
            vec![true, false, false]
        );
        assert_eq!(
            stale_keys_before_sensitive(&events, true),
            vec![false, false, false]
        );
    }
}
