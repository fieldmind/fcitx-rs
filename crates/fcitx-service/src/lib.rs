//! Desktop-independent resident input service. Session capabilities arrive
//! through the `fcitx_frontend::Frontend` contract.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::os::unix::io::AsRawFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use fcitx_config as config;
use fcitx_frontend::{Event as FrontendEvent, Frontend};

/// Poll cadence in milliseconds. Idle pruning and flushes run every
/// tick, so no connection waits longer than this for service.
const POLL_TIMEOUT_MS: i32 = 100;

/// Milliseconds after which a silent connection is retired.
const IDLE_TIMEOUT_MS: u64 = 30_000;

/// Maximum live connections, bounding the poll set and buffered bytes.
const MAX_CONNECTIONS: usize = 64;

/// Maximum frames decoded from one connection per tick.
const MAX_FRAMES_PER_TICK: usize = 32;

/// Bytes buffered per connection, including a frame's newline delimiter.
const MAX_INBOUND_BYTES: usize = fcitx_ipc::MAX_FRAME_BYTES + 1;

/// Maximum replies buffered for a client that is not reading them.
const MAX_OUTBOUND_BYTES: usize = 256 * 1024;

/// Effects for another context or a reload wait for its next key or refresh.
const MAX_PENDING_RESPONSES: usize = 64;

/// Bytes taken from a socket per read.
const READ_CHUNK: usize = 8192;

/// Bytes written to a socket per flush.
const WRITE_CHUNK: usize = 4096;

/// Start the service with an independently supplied session frontend.
pub fn run<F>(make_frontend: F) -> Result<(), String>
where
    F: FnOnce(config::Config, String, Arc<fcitx_core::Learning>) -> Box<dyn Frontend>,
{
    let Some(mut daemon) = Daemon::new(make_frontend) else {
        return Err("startup failed".into());
    };
    daemon.serve().map_err(|error| error.to_string())
}

/// The resident daemon: the bound listener, the signalfd, the core
/// instance, the resolved popup placement, and the live connections in
/// admission order.
struct Daemon {
    listener: fcitx_ipc::Listener,
    signalfd: i32,
    config: config::Config,
    instance: fcitx_core::Instance,
    frontend: Box<dyn Frontend>,
    connections: Vec<Connection>,
    learning_worker: Option<LearningWorker>,
    reload_result: Option<Receiver<Result<(config::Config, config::EngineRegistry), String>>>,
    reload_again: bool,
}

struct LearningWorker {
    stop: Arc<AtomicBool>,
    thread: std::thread::JoinHandle<()>,
}

impl LearningWorker {
    fn start(learning: Arc<fcitx_core::Learning>, file: std::path::PathBuf) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = stop.clone();
        let thread = std::thread::spawn(move || {
            let mut saved_revision = 0;
            loop {
                if let Some((revision, entries)) = learning.snapshot_since(saved_revision) {
                    match config::learning::save_at(&file, &entries) {
                        Ok(()) => saved_revision = revision,
                        Err(error) => eprintln!("fcitxd: cannot save learning history: {error}"),
                    }
                }
                if stopping.load(Ordering::Relaxed) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(500));
            }
        });
        Self { stop, thread }
    }

    fn finish(self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.thread.join();
    }
}

/// A compositor seat keeps focus and composition apart from every other
/// seat. The selected engine is synchronized with the IPC control state.
/// One accepted connection: the socket, the core context it owns, the
/// inbound partial-frame buffer, the outbound queue, and when it last
/// spoke.
struct Connection {
    stream: std::os::unix::net::UnixStream,
    id: fcitx_core::InputContextId,
    inbound: Vec<u8>,
    outbound: VecDeque<u8>,
    pending_effects: Vec<fcitx_ipc::Response>,
    last_frame: Instant,
}

impl Daemon {
    /// Binds the runtime-dir socket (pruning stale socket files), blocks
    /// SIGINT and SIGTERM into a signalfd, and creates the core instance.
    /// Returns `None` when a live daemon is already advertised or the
    /// runtime directory is unusable.
    fn new<F>(make_frontend: F) -> Option<Daemon>
    where
        F: FnOnce(config::Config, String, Arc<fcitx_core::Learning>) -> Box<dyn Frontend>,
    {
        let config = match config::load() {
            Ok(config) => config,
            Err(error) => {
                eprintln!("fcitxd: invalid configuration: {error}");
                return None;
            }
        };
        if fcitx_ipc::active_socket().is_some() {
            eprintln!("fcitxd: a daemon is already running; refusing to start a second");
            return None;
        }
        let listener = match fcitx_ipc::Listener::bind() {
            Ok(listener) => listener,
            Err(error) => {
                eprintln!("fcitxd: cannot bind IPC listener: {error}");
                return None;
            }
        };
        // A shell without job control blocks SIGTERM and ignores
        // SIGINT in background jobs. Reset both to their default
        // disposition before creating the signalfd, or the shutdown
        // signal is invisible, and ignore SIGPIPE so a vanished peer
        // never kills a write.
        unsafe {
            libc::signal(libc::SIGINT, libc::SIG_DFL);
            libc::signal(libc::SIGTERM, libc::SIG_DFL);
            libc::signal(libc::SIGHUP, libc::SIG_DFL);
            libc::signal(libc::SIGPIPE, libc::SIG_IGN);
        }
        match set_nonblocking(listener.inner().as_raw_fd()) {
            Ok(()) => {}
            Err(error) => {
                eprintln!("fcitxd: cannot make the listener non-blocking: {error}");
                return None;
            }
        }
        let signalfd = unsafe {
            let mut mask: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut mask);
            libc::sigaddset(&mut mask, libc::SIGINT);
            libc::sigaddset(&mut mask, libc::SIGTERM);
            libc::sigaddset(&mut mask, libc::SIGHUP);
            libc::sigprocmask(libc::SIG_BLOCK, &mask, std::ptr::null_mut());
            libc::signalfd(-1, &mask, libc::SFD_NONBLOCK | libc::SFD_CLOEXEC)
        };
        if signalfd < 0 {
            eprintln!("fcitxd: cannot create signalfd");
            return None;
        }
        let (engines, hotkeys) = match config.registry() {
            Ok(registry) => registry,
            Err(error) => {
                eprintln!("fcitxd: cannot load configured input sources: {error}");
                return None;
            }
        };
        let mut instance = fcitx_core::Instance::new(engines, hotkeys);
        instance.set_shift_tap_switch(
            config.hotkeys.toggle_direct == fcitx_config::DirectToggle::Shift,
        );
        instance.set_vertical_sources(config.vertical_sources());
        instance.set_candidate_appearance(config.candidate_appearance());
        instance.set_chinese_punctuation(config.chinese_punctuation());
        instance.set_punctuation_by_source(config.chinese_punctuation_by_source());
        instance.set_full_width_text(config.full_width_text());
        let (learning, learning_worker) = match config::learning::load() {
            Ok(entries) => {
                let learning = Arc::new(fcitx_core::Learning::from_entries(entries));
                let worker = LearningWorker::start(learning.clone(), config::learning::path());
                (learning, Some(worker))
            }
            Err(error) => {
                eprintln!("fcitxd: learning history is invalid; preserving file: {error}");
                (Arc::new(fcitx_core::Learning::default()), None)
            }
        };
        instance.set_learning(learning.clone());
        let frontend = make_frontend(config.clone(), instance.engine_id(), learning);
        let daemon = Daemon {
            listener,
            signalfd,
            config,
            instance,
            frontend,
            connections: Vec::new(),
            learning_worker,
            reload_result: None,
            reload_again: false,
        };
        if let Err(error) = daemon.listener.publish() {
            eprintln!("fcitxd: cannot publish IPC listener: {error}");
            return None;
        }
        Some(daemon)
    }

    /// Polls until a signal arrives, then removes the socket and pointer
    /// files.
    fn serve(&mut self) -> std::io::Result<()> {
        let result = loop {
            match self.tick() {
                Ok(true) => {}
                Ok(false) => break Ok(()),
                Err(error) => break Err(error),
            }
        };
        if let Some(worker) = self.learning_worker.take() {
            worker.finish();
        }
        let _ = self.listener.unregister();
        result
    }

    /// Runs one poll cycle. Returns `false` on an intentional shutdown.
    fn tick(&mut self) -> std::io::Result<bool> {
        let mut poll_fds = self.build_poll_set();
        let ready = unsafe {
            libc::poll(
                poll_fds.as_mut_ptr(),
                poll_fds.len() as libc::nfds_t,
                POLL_TIMEOUT_MS,
            )
        };
        if ready < 0 {
            let error = std::io::Error::last_os_error();
            if error.kind() == std::io::ErrorKind::Interrupted {
                return Ok(true);
            }
            return Err(error);
        }
        self.process_frontend_events();
        self.poll_reload();

        let listener_index = poll_fds.len() - 2;
        let signaled = poll_fds.last().is_some_and(|poll_fd| poll_fd.revents != 0);
        let listener_ready = poll_fds[listener_index].revents != 0;

        let mut retire = Vec::new();
        for (index, poll_fd) in poll_fds[..listener_index].iter().enumerate() {
            let revents = poll_fd.revents;
            if revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0 {
                retire.push(index);
                continue;
            }
            if revents == 0 && !self.connections[index].inbound.contains(&b'\n') {
                continue;
            }
            let previous_engine = self.instance.engine_id();
            match self.connections[index].service(&mut self.instance) {
                Ok(cross_effects) => {
                    for (context, response) in cross_effects {
                        if let Some(target) = self.connections.iter().position(|c| c.id == context)
                        {
                            let connection = &mut self.connections[target];
                            if connection.pending_effects.len() >= MAX_PENDING_RESPONSES {
                                retire.push(target);
                            } else {
                                connection.pending_effects.push(response);
                            }
                        }
                    }
                }
                Err(()) => retire.push(index),
            }
            if self.instance.engine_id() != previous_engine {
                self.frontend.set_engine(self.instance.engine_id());
            }
        }
        if listener_ready {
            self.accept();
        }
        retire.sort_unstable();
        retire.dedup();
        for index in retire.into_iter().rev() {
            self.retire(index);
        }
        let effects = self.instance.refresh_learning_if_changed();
        self.queue_cross_context_effects(effects);
        self.prune_idle();
        if signaled {
            return Ok(self.handle_signals());
        }
        Ok(true)
    }

    fn process_frontend_events(&mut self) {
        for event in self.frontend.poll() {
            match event {
                FrontendEvent::Engine(selected) => {
                    if let Some(effects) = self.instance.set_engine(&selected) {
                        self.queue_cross_context_effects(effects);
                    }
                }
            }
        }
    }

    fn queue_cross_context_effects(&mut self, effects: Vec<fcitx_core::Effect>) {
        let mut overflow = Vec::new();
        for effect in effects {
            let context = effect_context(&effect);
            if let Some(index) = self.connections.iter().position(|c| c.id == context) {
                let connection = &mut self.connections[index];
                if connection.pending_effects.len() >= MAX_PENDING_RESPONSES {
                    overflow.push(index);
                } else {
                    connection
                        .pending_effects
                        .push(fcitx_ipc::response_for(&effect));
                }
            }
        }
        overflow.sort_unstable();
        overflow.dedup();
        for index in overflow.into_iter().rev() {
            self.retire(index);
        }
    }

    fn handle_signals(&mut self) -> bool {
        loop {
            let mut info: libc::signalfd_siginfo = unsafe { std::mem::zeroed() };
            let bytes = unsafe {
                libc::read(
                    self.signalfd,
                    &mut info as *mut libc::signalfd_siginfo as *mut libc::c_void,
                    std::mem::size_of::<libc::signalfd_siginfo>(),
                )
            };
            if bytes <= 0 {
                return true;
            }
            match info.ssi_signo as i32 {
                libc::SIGHUP => self.request_reload(),
                libc::SIGINT | libc::SIGTERM => return false,
                _ => {}
            }
        }
    }

    fn request_reload(&mut self) {
        if self.reload_result.is_some() {
            self.reload_again = true;
            return;
        }
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let result = config::load()
                .and_then(|config| config.registry().map(|registry| (config, registry)));
            let _ = sender.send(result);
        });
        self.reload_result = Some(receiver);
    }

    fn poll_reload(&mut self) {
        let result = match self.reload_result.as_ref().map(Receiver::try_recv) {
            Some(Ok(result)) => result,
            Some(Err(TryRecvError::Disconnected)) => {
                self.reload_result = None;
                eprintln!("fcitxd: configuration reload worker stopped unexpectedly");
                if std::mem::take(&mut self.reload_again) {
                    self.request_reload();
                }
                return;
            }
            Some(Err(TryRecvError::Empty)) | None => return,
        };
        self.reload_result = None;
        if self.reload_again {
            self.reload_again = false;
            self.request_reload();
            return;
        }
        match result {
            Ok((config, (engines, hotkeys))) => {
                let registry_changed = self.config.engine_registry_changed(&config);
                self.instance
                    .set_vertical_sources(config.vertical_sources());
                self.instance
                    .set_candidate_appearance(config.candidate_appearance());
                self.instance
                    .set_chinese_punctuation(config.chinese_punctuation());
                self.instance
                    .set_punctuation_by_source(config.chinese_punctuation_by_source());
                self.instance.set_full_width_text(config.full_width_text());
                self.instance.set_shift_tap_switch(
                    config.hotkeys.toggle_direct == fcitx_config::DirectToggle::Shift,
                );
                let effects = if registry_changed {
                    self.instance.reconfigure(engines, hotkeys)
                } else {
                    self.instance.set_hotkeys(hotkeys);
                    self.instance.presentation_updates()
                };
                self.queue_cross_context_effects(effects);
                self.frontend
                    .reconfigure(config.clone(), self.instance.engine_id());
                self.config = config;
                eprintln!("fcitxd: configuration reloaded");
            }
            Err(error) => {
                eprintln!("fcitxd: invalid configuration; keeping active configuration: {error}")
            }
        }
    }

    /// Builds the poll set: one entry per live connection, then the
    /// listener, then the signalfd. A connection with queued output is
    /// polled for `POLLOUT` as well, so a blocked writer wakes as soon as
    /// it can write.
    fn build_poll_set(&self) -> Vec<libc::pollfd> {
        let mut fds: Vec<libc::pollfd> = self
            .connections
            .iter()
            .map(|connection| {
                let events = if connection.outbound.is_empty() {
                    libc::POLLIN
                } else {
                    libc::POLLIN | libc::POLLOUT
                };
                libc::pollfd {
                    fd: connection.stream.as_raw_fd(),
                    events,
                    revents: 0,
                }
            })
            .collect();
        fds.push(libc::pollfd {
            fd: self.listener.inner().as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        });
        fds.push(libc::pollfd {
            fd: self.signalfd,
            events: libc::POLLIN,
            revents: 0,
        });
        fds
    }

    /// Adopts every pending connection whose owner shares our uid,
    /// closing the rest. A newly adopted connection is serviced on the
    /// next tick, within `POLL_TIMEOUT_MS`.
    fn accept(&mut self) {
        while self.connections.len() < MAX_CONNECTIONS {
            let Ok((stream, _)) = self.listener.inner().accept() else {
                break;
            };
            if !same_user(stream.as_raw_fd()) {
                continue;
            }
            if set_nonblocking(stream.as_raw_fd()).is_err() {
                continue;
            }
            let id = self.instance.create_context();
            let ready = fcitx_ipc::Response::Ready {
                engines: self.instance.engine_ids(),
                version: fcitx_ipc::SCHEMA_VERSION,
                placement: self.frontend.placement().to_string(),
            };
            let mut outbound = VecDeque::new();
            outbound.extend(fcitx_ipc::encode_response(&ready).into_bytes());
            outbound.push_back(b'\n');
            let mut connection = Connection {
                stream,
                id,
                inbound: Vec::new(),
                outbound,
                pending_effects: Vec::new(),
                last_frame: Instant::now(),
            };
            // The new connection's first service happens on this same
            // tick, so its Ready frame must leave the daemon now; a
            // client connecting to an already-idle daemon must never
            // wait on the next tick for its handshake.
            let _ = connection.flush();
            self.connections.push(connection);
        }
    }

    /// Retires a connection: the core forgets its context and the socket
    /// closes with the value.
    fn retire(&mut self, index: usize) {
        let id = self.connections[index].id;
        self.instance.disconnect(id);
        self.connections.remove(index);
    }

    /// Retires unfocused connections idle past `IDLE_TIMEOUT_MS`.
    /// Keep the focused context and its open composition across pauses.
    fn prune_idle(&mut self) {
        let limit = Duration::from_millis(IDLE_TIMEOUT_MS);
        let mut index = self.connections.len();
        while index > 0 {
            index -= 1;
            if self.connections[index].pending_effects.is_empty()
                && !self.instance.is_focused(self.connections[index].id)
                && self.connections[index].last_frame.elapsed() >= limit
            {
                self.retire(index);
            }
        }
    }
}

impl Connection {
    /// Reads one chunk, routes every complete frame to the core, and
    /// flushes the queued responses. Returns `Err` when the connection
    /// must be retired.
    fn service(
        &mut self,
        instance: &mut fcitx_core::Instance,
    ) -> Result<Vec<(fcitx_core::InputContextId, fcitx_ipc::Response)>, ()> {
        let mut cross_effects = Vec::new();
        let mut scratch = [0u8; READ_CHUNK];
        match self.stream.read(&mut scratch) {
            Ok(0) => return Err(()),
            Ok(n) if self.inbound.len() + n > MAX_INBOUND_BYTES => return Err(()),
            Ok(n) => self.inbound.extend_from_slice(&scratch[..n]),
            // A non-blocking read with nothing buffered is a normal
            // empty event, not a failure: the connection stays live.
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted
                ) => {}
            Err(_) => return Err(()),
        }
        self.last_frame = Instant::now();
        let mut decoded = 0;
        while let Some(position) = self.inbound.iter().position(|byte| *byte == b'\n') {
            if decoded >= MAX_FRAMES_PER_TICK {
                break;
            }
            decoded += 1;
            let frame: Vec<u8> = self.inbound.drain(..=position).collect();
            let Ok(text) = std::str::from_utf8(&frame[..frame.len() - 1]) else {
                return Err(());
            };
            match fcitx_ipc::parse_request(text) {
                Some(request) => cross_effects.extend(self.route(instance, request)?),
                None => return Err(()),
            }
        }
        self.flush()?;
        Ok(cross_effects)
    }

    /// Converts one request into the core calls its fields name, queuing
    /// each resulting response on this socket and terminating the batch.
    /// The `Hello` frame carries identity only.
    fn route(
        &mut self,
        instance: &mut fcitx_core::Instance,
        request: fcitx_ipc::Request,
    ) -> Result<Vec<(fcitx_core::InputContextId, fcitx_ipc::Response)>, ()> {
        let source_key = matches!(
            request,
            fcitx_ipc::Request::Key { .. } | fcitx_ipc::Request::KeyRelease { .. }
        );
        let source_before = source_key.then(|| instance.engine_id());
        if matches!(request, fcitx_ipc::Request::CancelFocus {}) {
            self.pending_effects.clear();
        }
        if matches!(
            request,
            fcitx_ipc::Request::Key { .. } | fcitx_ipc::Request::Refresh {}
        ) {
            for response in std::mem::take(&mut self.pending_effects) {
                self.queue(&response)?;
            }
        }
        let effects = match request {
            fcitx_ipc::Request::Engine { set } => {
                let effects = match set {
                    Some(id) => instance.set_engine(&id).ok_or(())?,
                    None => Vec::new(),
                };
                self.queue(&fcitx_ipc::Response::EngineStatus {
                    active: instance.engine_id(),
                    engines: instance.engine_ids(),
                })?;
                effects
            }
            fcitx_ipc::Request::AddUserWord { engine, code, text } => {
                match instance.add_user_word(&engine, &code, &text) {
                    Ok((changed, effects)) => {
                        self.queue(&fcitx_ipc::Response::UserWordChanged {
                            changed,
                            error: None,
                        })?;
                        effects
                    }
                    Err(error) => {
                        self.queue(&fcitx_ipc::Response::UserWordChanged {
                            changed: false,
                            error: Some(error),
                        })?;
                        Vec::new()
                    }
                }
            }
            fcitx_ipc::Request::RemoveUserWord { engine, code, text } => {
                let (changed, effects) = instance.remove_user_word(&engine, &code, &text);
                self.queue(&fcitx_ipc::Response::UserWordChanged {
                    changed,
                    error: None,
                })?;
                effects
            }
            fcitx_ipc::Request::ListUserWords { offset, limit } => {
                let words = instance.user_words();
                let total = words.len();
                let entries = words
                    .into_iter()
                    .skip(offset)
                    .take(limit.clamp(1, 100))
                    .map(|entry| fcitx_ipc::UserWordEntry {
                        engine: entry.engine,
                        code: entry.code,
                        text: entry.text,
                        selections: entry.selections,
                    })
                    .collect();
                self.queue(&fcitx_ipc::Response::UserWords {
                    entries,
                    total,
                    offset,
                })?;
                Vec::new()
            }
            fcitx_ipc::Request::ClearLearning {} => {
                let (changed, effects) = instance.clear_learning();
                self.queue(&fcitx_ipc::Response::LearningCleared { changed })?;
                effects
            }
            fcitx_ipc::Request::Hello { .. } => Vec::new(),
            fcitx_ipc::Request::Refresh {} => Vec::new(),
            fcitx_ipc::Request::Focus {} => instance.focus_in(self.id),
            fcitx_ipc::Request::Unfocus {} => instance.focus_out(self.id),
            fcitx_ipc::Request::CancelFocus {} => instance.focus_out_cancel(self.id),
            fcitx_ipc::Request::SetLearningEnabled { enabled } => {
                instance.set_learning_enabled(self.id, enabled);
                Vec::new()
            }
            fcitx_ipc::Request::SetCursorRect {
                x,
                y,
                width,
                height,
            } => instance.set_cursor_rect(
                self.id,
                fcitx_core::CursorRect {
                    x,
                    y,
                    width,
                    height,
                },
            ),
            fcitx_ipc::Request::SetOutputHeight { logical_height } => {
                instance.set_context_output_height(self.id, Some(logical_height))
            }
            fcitx_ipc::Request::Key {
                keysym,
                modifiers,
                utf8,
            } => {
                let mut effects = instance.refresh_learning_if_changed();
                if !instance.is_focused(self.id) {
                    effects.extend(instance.focus_in(self.id));
                }
                effects.extend(instance.key(
                    self.id,
                    fcitx_core::KeyEvent {
                        key: normalize(keysym, utf8),
                        pressed: true,
                        modifiers,
                    },
                ));
                effects
            }
            fcitx_ipc::Request::KeyRelease { keysym, modifiers } => instance.key(
                self.id,
                fcitx_core::KeyEvent {
                    key: normalize(keysym, None),
                    pressed: false,
                    modifiers,
                },
            ),
            fcitx_ipc::Request::SelectCandidate {
                slot,
                page_index,
                input,
                text,
            } => {
                let snapshot = instance.snapshot(self.id);
                if instance.is_focused(self.id)
                    && snapshot.page_index == page_index
                    && snapshot.input == input
                    && snapshot
                        .page_candidates()
                        .get(slot)
                        .is_some_and(|candidate| candidate.text == text)
                {
                    instance.select_slot(self.id, slot)
                } else {
                    Vec::new()
                }
            }
            fcitx_ipc::Request::PageCandidates {
                forward,
                page_index,
                input,
            } => {
                let snapshot = instance.snapshot(self.id);
                if instance.is_focused(self.id)
                    && snapshot.page_index == page_index
                    && snapshot.input == input
                {
                    instance.page(self.id, forward)
                } else {
                    Vec::new()
                }
            }
            fcitx_ipc::Request::Surround { text, cursor } => {
                instance.surround_update(self.id, fcitx_core::SurroundInfo { text, cursor })
            }
        };
        let mut cross_effects = Vec::new();
        for effect in effects {
            let context = effect_context(&effect);
            let response = fcitx_ipc::response_for(&effect);
            if context == self.id {
                self.queue(&response)?;
            } else {
                cross_effects.push((context, response));
            }
        }
        if source_before.is_some_and(|before| before != instance.engine_id()) {
            let snapshot = instance.snapshot(self.id);
            self.queue(&fcitx_ipc::Response::SourceChanged {
                engine: snapshot.engine,
                theme: match snapshot.appearance.theme {
                    fcitx_core::CandidateTheme::Dark => "dark".into(),
                    fcitx_core::CandidateTheme::Light => "light".into(),
                },
                font_size: snapshot.appearance.font_size,
            })?;
        }
        self.queue(&fcitx_ipc::Response::Done)?;
        Ok(cross_effects)
    }

    /// Queues one encoded response frame plus its delimiter.
    fn queue(&mut self, response: &fcitx_ipc::Response) -> Result<(), ()> {
        let frame = fcitx_ipc::encode_response(response);
        if frame.len() > fcitx_ipc::MAX_FRAME_BYTES
            || self.outbound.len() + frame.len() + 1 > MAX_OUTBOUND_BYTES
        {
            return Err(());
        }
        self.outbound.extend(frame.into_bytes());
        self.outbound.push_back(b'\n');
        Ok(())
    }

    /// Writes queued bytes to the socket, at most `WRITE_CHUNK` per
    /// call. A full socket buffer is transient: the bytes stay queued
    /// and go out on the next tick. A dead peer retires the connection.
    fn flush(&mut self) -> Result<(), ()> {
        let chunk: Vec<u8> = self.outbound.iter().copied().take(WRITE_CHUNK).collect();
        if chunk.is_empty() {
            return Ok(());
        }
        match self.stream.write(&chunk) {
            Ok(n) => {
                for _ in 0..n {
                    self.outbound.pop_front();
                }
                Ok(())
            }
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted
                ) =>
            {
                Ok(())
            }
            Err(_) => Err(()),
        }
    }
}

fn effect_context(effect: &fcitx_core::Effect) -> fcitx_core::InputContextId {
    match effect {
        fcitx_core::Effect::Commit { context, .. }
        | fcitx_core::Effect::Update { context, .. }
        | fcitx_core::Effect::HideUi { context }
        | fcitx_core::Effect::ForwardKey { context, .. } => *context,
    }
}

/// Checks that the socket peer shares our effective uid. A foreign user is
/// closed, not served.
fn same_user(fd: i32) -> bool {
    let mut ucred: libc::ucred = unsafe { std::mem::zeroed() };
    let mut length = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    let ok = unsafe {
        libc::getsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            &mut ucred as *mut libc::ucred as *mut libc::c_void,
            &mut length,
        )
    };
    ok == 0 && ucred.uid == unsafe { libc::geteuid() }
}

/// Converts the wire keysym into the core's `Key`. The keysym is the
/// authoritative identity: a client module reports the key its toolkit
/// resolved, so the core sees the same character the application would
/// otherwise have received. Printable punctuation reaches the shared
/// core policy whether or not a composition is open. What cannot be
/// named becomes `Unknown` and is forwarded to the client unchanged.
fn normalize(keysym: u32, utf8: Option<String>) -> fcitx_core::Key {
    match keysym {
        xkeysym::key::space => return fcitx_core::Key::Space,
        xkeysym::key::Return | xkeysym::key::KP_Enter => return fcitx_core::Key::Enter,
        xkeysym::key::BackSpace => return fcitx_core::Key::Backspace,
        xkeysym::key::Up => return fcitx_core::Key::Up,
        xkeysym::key::Down => return fcitx_core::Key::Down,
        xkeysym::key::Left => return fcitx_core::Key::Left,
        xkeysym::key::Right => return fcitx_core::Key::Right,
        xkeysym::key::Escape => return fcitx_core::Key::Escape,
        xkeysym::key::Shift_L | xkeysym::key::Shift_R => return fcitx_core::Key::Shift,
        _ => {}
    }
    let resolved = xkeysym::Keysym::new(keysym).key_char().map(|ch| match ch {
        ' ' => fcitx_core::Key::Space,
        '\r' => fcitx_core::Key::Enter,
        '\u{1b}' => fcitx_core::Key::Escape,
        other => fcitx_core::Key::Character(other),
    });
    resolved
        .or_else(|| {
            utf8.as_deref()
                .and_then(|text| text.chars().next())
                .map(fcitx_core::Key::Character)
        })
        .unwrap_or(fcitx_core::Key::Unknown)
}

/// Sets `O_NONBLOCK` on a socket fd. The listener and every accepted
/// stream must be non-blocking: a blocking syscall inside the poll
/// loop can stall the whole daemon, and a stalled daemon is exactly
/// the failure the performance baseline records.
fn set_nonblocking(fd: i32) -> std::io::Result<()> {
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 {
        return Err(std::io::Error::last_os_error());
    }
    if unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn punctuation_normalizes_to_characters() {
        let comma = normalize(xkeysym::key::comma, Some("\u{ff0c}".into()));
        let period = normalize(xkeysym::key::period, Some("\u{3002}".into()));
        assert_eq!(comma, fcitx_core::Key::Character(','));
        assert_eq!(period, fcitx_core::Key::Character('.'));
    }
    #[test]
    fn control_keys_normalize_for_client_modules() {
        assert_eq!(
            normalize(xkeysym::key::BackSpace, None),
            fcitx_core::Key::Backspace
        );
        assert_eq!(normalize(xkeysym::key::space, None), fcitx_core::Key::Space);
        assert_eq!(
            normalize(xkeysym::key::Return, None),
            fcitx_core::Key::Enter
        );
        assert_eq!(normalize(xkeysym::key::Down, None), fcitx_core::Key::Down);
        assert_eq!(normalize(xkeysym::key::Up, None), fcitx_core::Key::Up);
    }
}
