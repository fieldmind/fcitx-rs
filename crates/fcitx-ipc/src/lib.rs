//! Local IPC between client-side modules and the resident daemon.
//!
//! # Topology
//!
//! Stock GNOME advertises no `zwp_input_method_manager_v2`, so GNOME
//! application coverage comes from client-side modules inside each
//! application process. Those modules talk to the resident `fcitxd`
//! over a Unix socket in `$XDG_RUNTIME_DIR/fcitx-rs/`. The daemon
//! publishes its socket path in the `socket` pointer file; modules read
//! it, verify the publishing process is alive, and connect. Stale
//! sockets are pruned at bind time.
//!
//! # Framing
//!
//! One JSON object per line (`\n` delimited) in both directions. Frames
//! are bounded by [`MAX_FRAME_BYTES`] so a runaway peer cannot exhaust
//! memory. Ordering is FIFO per connection. The daemon never waits for
//! a module. Client reads and writes have bounded timeouts, and a
//! module that finds no live daemon falls back to plain keyboard input.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use std::{fs, io};

use serde::{Deserialize, Serialize};

/// Wire schema version. Bump on any incompatible shape change.
/// Version 3 terminates every request's response batch with `Done`.
pub const SCHEMA_VERSION: u32 = 11;

/// Runtime subdirectory name under `$XDG_RUNTIME_DIR`.
pub const SOCKET_DIR_NAME: &str = "fcitx-rs";

/// Pointer file naming the live socket.
pub const POINTER_NAME: &str = "socket";

/// Maximum accepted frame size in bytes; oversized frames are rejected
/// before parsing so a runaway peer cannot exhaust memory.
pub const MAX_FRAME_BYTES: usize = 64 * 1024;

/// Limit toolkit-reported surrounding text to the caret neighborhood.
/// JSON may expand one control byte to six ASCII bytes, so 8 KiB leaves
/// ample room for escaping and request metadata inside a 64 KiB frame.
const MAX_SURROUNDING_BYTES: usize = 8 * 1024;

/// A malformed daemon must not keep a client waiting or accumulating
/// effects forever.
const CLIENT_IO_TIMEOUT: Duration = Duration::from_millis(500);
const MAX_RESPONSES_PER_REQUEST: usize = 256;

/// The directory the daemon binds sockets in. Without `XDG_RUNTIME_DIR`,
/// use the conventional per-user path under `/run/user`; binding still
/// requires that path to exist and be private.
pub fn runtime_dir() -> PathBuf {
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(format!("/run/user/{}", unsafe { libc::geteuid() })));
    base.join(SOCKET_DIR_NAME)
}

fn validate_private_dir(path: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    if !path.is_absolute()
        || !metadata.file_type().is_dir()
        || metadata.uid() != unsafe { libc::geteuid() }
        || metadata.mode() & 0o077 != 0
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "runtime directory is not private and user-owned: {}",
                path.display()
            ),
        ));
    }
    Ok(())
}

fn existing_private_runtime_dir() -> io::Result<PathBuf> {
    let dir = runtime_dir();
    validate_private_dir(dir.parent().expect("runtime subdirectory has a parent"))?;
    validate_private_dir(&dir)?;
    Ok(dir)
}

/// Create the user-owned IPC directory before either the daemon or tray
/// starts. Both processes may race at login; neither requires the other to
/// create it first.
pub fn ensure_runtime_dir() -> io::Result<PathBuf> {
    let dir = runtime_dir();
    validate_private_dir(dir.parent().expect("runtime subdirectory has a parent"))?;
    match fs::create_dir(&dir) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }
    let metadata = fs::symlink_metadata(&dir)?;
    if !metadata.file_type().is_dir() || metadata.uid() != unsafe { libc::geteuid() } {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "IPC socket directory is not user-owned",
        ));
    }
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
    validate_private_dir(&dir)?;
    Ok(dir)
}

/// The pointer file path.
pub fn pointer_file() -> PathBuf {
    runtime_dir().join(POINTER_NAME)
}

/// A process is alive when `/proc/<pid>/stat` exists and is not a zombie.
fn pid_alive(pid: u32) -> bool {
    match fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(contents) => {
            let state = contents.split_whitespace().nth(2).unwrap_or_default();
            state != "Z" && state != "x"
        }
        Err(_) => false,
    }
}

/// Extracts the pid encoded in a `socket_<pid>` file name.
fn socket_pid(path: &Path) -> Option<u32> {
    path.file_name()?
        .to_string_lossy()
        .strip_prefix("socket_")?
        .parse::<u32>()
        .ok()
}

/// Removes socket files that no longer accept connections. A PID can be
/// reused after a crash, so checking `/proc` alone is insufficient.
fn cleanup_stale(dir: &Path) -> io::Result<()> {
    for entry in fs::read_dir(dir)?.flatten() {
        let path = entry.path();
        if socket_pid(&path).is_some() && std::os::unix::net::UnixStream::connect(&path).is_err() {
            let _ = fs::remove_file(&path);
        }
    }
    Ok(())
}

fn lock_listener(dir: &Path) -> io::Result<fs::File> {
    let mut lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(dir.join("daemon.lock"))?;
    if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "another daemon owns the IPC listener",
        ));
    }
    lock.set_len(0)?;
    writeln!(lock, "{}", std::process::id())?;
    Ok(lock)
}

fn listener_lock_held(dir: &Path, expected_pid: u32) -> bool {
    let Ok(mut lock) = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(dir.join("daemon.lock"))
    else {
        return false;
    };
    if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_SH | libc::LOCK_NB) } == 0 {
        false
    } else {
        let would_block = io::Error::last_os_error().raw_os_error() == Some(libc::EWOULDBLOCK);
        let mut owner = String::new();
        would_block
            && lock.read_to_string(&mut owner).is_ok()
            && owner.trim().parse::<u32>().ok() == Some(expected_pid)
    }
}

/// An idle daemon may close a client context without replacing its
/// advertised socket. Detect that EOF before a toolkit sends its next
/// key, so it can reconnect and focus the new context first.
fn peer_connected(stream: &std::os::unix::net::UnixStream) -> bool {
    let mut byte = 0u8;
    let received = unsafe {
        libc::recv(
            stream.as_raw_fd(),
            (&mut byte as *mut u8).cast(),
            1,
            libc::MSG_PEEK | libc::MSG_DONTWAIT,
        )
    };
    if received > 0 {
        return true;
    }
    if received == 0 {
        return false;
    }
    matches!(
        io::Error::last_os_error().kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
    )
}

/// The live daemon socket advertised by the pointer file, if the
/// advertising process is alive.
pub fn active_socket() -> Option<PathBuf> {
    let dir = existing_private_runtime_dir().ok()?;
    let target = fs::read_to_string(pointer_file()).ok()?;
    let socket = PathBuf::from(target.trim());
    let is_socket = fs::symlink_metadata(&socket).ok()?.file_type().is_socket();
    (socket.parent() == Some(dir.as_path())
        && is_socket
        && socket_pid(&socket).is_some_and(|pid| {
            pid_alive(pid)
                && (listener_lock_held(&dir, pid)
                    || std::os::unix::net::UnixStream::connect(&socket).is_ok())
        }))
    .then_some(socket)
}

/// Lists live daemon sockets, highest pid (most recently started) first.
pub fn live_sockets() -> Vec<PathBuf> {
    let mut found: Vec<(u32, PathBuf)> = Vec::new();
    if let Ok(entries) = existing_private_runtime_dir().and_then(fs::read_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if let Some(pid) = socket_pid(&path) {
                if pid_alive(pid) && std::os::unix::net::UnixStream::connect(&path).is_ok() {
                    found.push((pid, path));
                }
            }
        }
    }
    found.sort_by_key(|entry| std::cmp::Reverse(entry.0));
    found.into_iter().map(|(_, path)| path).collect()
}

/// A request from a client module to the daemon.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    /// Query the active engine, or select one by id for the desktop UI.
    Engine {
        set: Option<String>,
    },
    /// Manage per-user dictionary entries independently of any frontend.
    AddUserWord {
        engine: String,
        code: String,
        text: String,
    },
    RemoveUserWord {
        engine: String,
        code: String,
        text: String,
    },
    ListUserWords {
        offset: usize,
        limit: usize,
    },
    /// Forget learned candidate order but preserve user words.
    ClearLearning {},
    /// Client announces itself, its toolkit, and its application id.
    /// The daemon records the peer credentials of the connection.
    Hello {
        /// Toolkit identity, e.g. `gtk3`, `gtk4`, `qt5`.
        client: String,
        /// Application id reported by the toolkit.
        app_id: Option<String>,
    },
    /// The client's text field gained focus.
    Focus {},
    /// The client's text field lost focus.
    Unfocus {},
    /// The compositor detached the text target. Discard composition;
    /// no commit can safely be delivered after this point.
    CancelFocus {},
    /// Control whether this text field may update personalized history.
    SetLearningEnabled {
        enabled: bool,
    },
    /// The caret moved; the rectangle is in window coordinates.
    SetCursorRect {
        x: i32,
        y: i32,
        width: i32,
        height: i32,
    },
    /// Logical height of the monitor displaying this client's text field.
    /// A nonpositive value clears the limit when no monitor is available.
    SetOutputHeight {
        logical_height: i32,
    },
    /// Collect pending presentation changes without sending a key.
    Refresh {},
    /// A key event normalized by the client module.
    Key {
        /// X11-style keysym of the key.
        keysym: u32,
        /// Modifier mask using the `wl_keyboard` bitmask.
        modifiers: u32,
        /// Text the key produces when the input method declines it.
        utf8: Option<String>,
    },
    /// Release of a modifier key. A tap can switch input mode without
    /// treating a modifier held for another key as a shortcut.
    KeyRelease {
        keysym: u32,
        modifiers: u32,
    },
    /// Select a candidate shown by this connection's current popup.
    /// The snapshot fields prevent a click on a stale popup from choosing
    /// a different candidate after composition or ranking changes.
    SelectCandidate {
        slot: usize,
        page_index: usize,
        input: String,
        text: String,
    },
    /// Scroll the displayed candidate page without altering composition.
    PageCandidates {
        forward: bool,
        page_index: usize,
        input: String,
    },
    /// Surrounding text changed; `cursor` is a UTF-8 byte offset.
    Surround {
        text: String,
        cursor: usize,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserWordEntry {
    pub engine: String,
    pub code: String,
    pub text: String,
    pub selections: u32,
}

fn default_panel_font_size() -> u8 {
    18
}

/// An effect from the daemon to a client module.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "effect", rename_all = "snake_case")]
pub enum Response {
    /// Active engine and available engine ids for a control client.
    EngineStatus {
        active: String,
        engines: Vec<String>,
    },
    /// Show a brief, non-interactive source label at the active caret.
    SourceChanged {
        engine: String,
        theme: String,
        font_size: u8,
    },
    UserWordChanged {
        changed: bool,
        error: Option<String>,
    },
    UserWords {
        entries: Vec<UserWordEntry>,
        total: usize,
        offset: usize,
    },
    LearningCleared {
        changed: bool,
    },
    /// Handshake frame sent when a module connects.
    Ready {
        /// Engines the daemon exposes, in preference order.
        engines: Vec<String>,
        /// Schema version the daemon speaks.
        version: u32,
        /// Where the candidate window is drawn, resolved by the
        /// daemon from its own `WAYLAND_DISPLAY` environment. A module
        /// never inspects the registry itself.
        placement: String,
    },
    /// Insert `text` at the caret.
    Commit {
        text: String,
    },
    /// Show or reposition the candidate window for this snapshot.
    Update {
        /// Engine that owns this composition.
        engine: String,
        /// Raw composition shown in the panel input area.
        input: String,
        /// Composed text to underline.
        preedit: String,
        /// Candidates visible on the current page, in display order.
        candidates: Vec<String>,
        /// UTF-8 byte offset of the caret into `preedit`.
        cursor_byte: usize,
        /// Page index within the candidate list.
        page_index: usize,
        /// Highlighted candidate slot on this page.
        #[serde(default)]
        selected_slot: usize,
        /// Total number of candidate pages.
        page_count: usize,
        #[serde(default)]
        vertical_candidates: bool,
        #[serde(default)]
        theme: String,
        #[serde(default = "default_panel_font_size")]
        font_size: u8,
    },
    /// Hide the candidate window.
    Hide,
    /// The input method declined the key. The toolkit module must
    /// return the original key event to its application unchanged.
    ForwardKey,
    /// Terminates the effects generated by one request, including a
    /// request that generated no effects.
    Done,
}

/// Maps a core [`fcitx_core::Effect`] onto the wire response it implies.
pub fn response_for(effect: &fcitx_core::Effect) -> Response {
    use fcitx_core::Effect as E;
    match effect {
        E::Commit { text, .. } => Response::Commit { text: text.clone() },
        E::Update { snapshot, .. } => Response::Update {
            engine: snapshot.engine.clone(),
            input: snapshot.input.clone(),
            preedit: snapshot.preedit.clone(),
            candidates: snapshot
                .page_candidates()
                .iter()
                .map(|candidate| candidate.text.clone())
                .collect(),
            cursor_byte: snapshot.cursor_byte,
            page_index: snapshot.page_index,
            selected_slot: snapshot.selected_slot,
            page_count: snapshot.page_count(),
            vertical_candidates: snapshot.vertical_candidates,
            theme: match snapshot.appearance.theme {
                fcitx_core::CandidateTheme::Light => "light",
                fcitx_core::CandidateTheme::Dark => "dark",
            }
            .into(),
            font_size: snapshot.appearance.font_size,
        },
        E::HideUi { .. } => Response::Hide,
        E::ForwardKey { .. } => Response::ForwardKey,
    }
}

/// A bound IPC listener owned by the resident daemon.
///
/// The daemon owns exactly one listener. Client modules discover it
/// through [`pointer_file`] after initialization; stale sockets are pruned
/// at bind time.
#[derive(Debug)]
pub struct Listener {
    listener: std::os::unix::net::UnixListener,
    socket_path: PathBuf,
    _lock: fs::File,
}

impl Listener {
    /// Binds the per-pid socket under the runtime directory. The daemon
    /// publishes it only after all startup work is complete.
    pub fn bind() -> io::Result<Self> {
        let dir = ensure_runtime_dir()?;
        let lock = lock_listener(&dir)?;
        let socket_path = dir.join(format!("socket_{}", std::process::id()));
        cleanup_stale(&dir)?;
        let listener = std::os::unix::net::UnixListener::bind(&socket_path)?;
        Ok(Self {
            socket_path,
            listener,
            _lock: lock,
        })
    }

    /// Atomically advertises the bound socket to clients.
    pub fn publish(&self) -> io::Result<()> {
        let dir = self.socket_path.parent().expect("bound socket has parent");
        // Publish a complete path in one rename. A client reading while
        // the daemon restarts must never observe a truncated pointer.
        let pending = dir.join(format!(".socket-pointer_{}", std::process::id()));
        let _ = fs::remove_file(&pending); // a crashed process may have left it
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&pending)?;
        writeln!(file, "{}", self.socket_path.display())?;
        drop(file);
        fs::rename(&pending, pointer_file())?;
        Ok(())
    }

    /// The bound socket path.
    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    /// The raw listener, for registering with an event loop.
    pub fn inner(&self) -> &std::os::unix::net::UnixListener {
        &self.listener
    }

    /// Removes the socket and pointer files. A crash leaves them for the
    /// next bind to prune.
    pub fn unregister(&self) -> io::Result<()> {
        let _ = fs::remove_file(&self.socket_path);
        if fs::read_to_string(pointer_file())
            .ok()
            .is_some_and(|value| value.trim() == self.socket_path.to_string_lossy())
        {
            fs::remove_file(pointer_file())?;
        }
        Ok(())
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = self.unregister();
    }
}

/// A client module's connection to the daemon.
///
/// The module sends request frames and reads response frames. A
/// dropped daemon surfaces as an I/O error, never a hang.
#[derive(Debug)]
pub struct Client {
    stream: std::os::unix::net::UnixStream,
    reader: BufReader<std::os::unix::net::UnixStream>,
    ready: Response,
    socket_path: Option<PathBuf>,
    failed: bool,
}

impl Client {
    /// Connects to the live daemon advertised by the pointer file.
    /// Returns `None` when no live daemon is discoverable.
    pub fn connect() -> Option<Client> {
        let socket = active_socket()?;
        let stream = std::os::unix::net::UnixStream::connect(&socket).ok()?;
        let mut client = Self::from_stream(stream)?;
        client.socket_path = Some(socket);
        Some(client)
    }

    fn from_stream(stream: std::os::unix::net::UnixStream) -> Option<Client> {
        stream.set_read_timeout(Some(CLIENT_IO_TIMEOUT)).ok()?;
        stream.set_write_timeout(Some(CLIENT_IO_TIMEOUT)).ok()?;
        let reader = BufReader::new(stream.try_clone().ok()?);
        let mut client = Client {
            stream,
            reader,
            ready: Response::Done,
            socket_path: None,
            failed: false,
        };
        let ready = client.read_response(Instant::now() + CLIENT_IO_TIMEOUT)?;
        match &ready {
            Response::Ready { version, .. } if *version == SCHEMA_VERSION => {
                client.ready = ready;
                Some(client)
            }
            _ => None,
        }
    }

    /// The validated daemon handshake, including engines and placement.
    pub fn ready(&self) -> &Response {
        &self.ready
    }

    /// Whether the daemon still advertises the socket this client uses.
    pub fn connection_is_current(&self) -> bool {
        !self.failed
            && peer_connected(&self.stream)
            && self
                .socket_path
                .as_ref()
                .is_some_and(|path| active_socket().as_ref() == Some(path))
    }

    /// Sends one request and collects all effects through its `Done`
    /// delimiter. Returns `None` on disconnect, timeout, or bad framing.
    pub fn request(&mut self, request: &Request) -> Option<Vec<Response>> {
        if self.failed {
            return None;
        }
        let result = self.request_inner(request);
        if result.is_none() {
            self.failed = true;
        }
        result
    }

    fn request_inner(&mut self, request: &Request) -> Option<Vec<Response>> {
        let deadline = Instant::now() + CLIENT_IO_TIMEOUT;
        self.stream
            .set_write_timeout(deadline.checked_duration_since(Instant::now()))
            .ok()?;
        let encoded = bounded_request_frame(request)?;
        writeln!(self.stream, "{encoded}").ok()?;
        self.stream.flush().ok()?;
        let mut effects = Vec::new();
        for _ in 0..MAX_RESPONSES_PER_REQUEST {
            match self.read_response(deadline)? {
                Response::Done => return Some(effects),
                Response::Ready { .. } => return None,
                effect => effects.push(effect),
            }
        }
        None
    }

    fn read_response(&mut self, deadline: Instant) -> Option<Response> {
        let mut frame = Vec::new();
        loop {
            let remaining = deadline.checked_duration_since(Instant::now())?;
            if remaining.is_zero() {
                return None;
            }
            self.reader
                .get_ref()
                .set_read_timeout(Some(remaining))
                .ok()?;
            let available = self.reader.fill_buf().ok()?;
            if available.is_empty() {
                return None;
            }
            let take = available
                .iter()
                .position(|byte| *byte == b'\n')
                .map_or(available.len(), |position| position + 1);
            if frame.len() + take > MAX_FRAME_BYTES + 1 {
                return None;
            }
            let complete = available[take - 1] == b'\n';
            frame.extend_from_slice(&available[..take]);
            self.reader.consume(take);
            if complete {
                let text = std::str::from_utf8(&frame[..frame.len() - 1]).ok()?;
                return parse_response(text);
            }
        }
    }
}

/// Encodes a client→daemon request frame (no trailing newline).
pub fn encode_request(request: &Request) -> String {
    serde_json::to_string(request).expect("serialize request")
}

/// Keep surrounding text near its byte cursor within one IPC frame. Toolkits
/// may report an entire document, but the daemon needs only nearby context.
fn bounded_request_frame(request: &Request) -> Option<String> {
    let encoded = match request {
        Request::Surround { text, cursor } if text.len() > MAX_SURROUNDING_BYTES => {
            encode_request(&trim_surround(text, *cursor))
        }
        _ => encode_request(request),
    };
    (encoded.len() <= MAX_FRAME_BYTES).then_some(encoded)
}

fn trim_surround(text: &str, cursor: usize) -> Request {
    let mut cursor = cursor.min(text.len());
    while !text.is_char_boundary(cursor) {
        cursor -= 1;
    }
    let mut start = cursor.saturating_sub(MAX_SURROUNDING_BYTES / 2);
    let mut end = start.saturating_add(MAX_SURROUNDING_BYTES).min(text.len());
    if end == text.len() {
        start = end.saturating_sub(MAX_SURROUNDING_BYTES);
    }
    while !text.is_char_boundary(start) {
        start -= 1;
    }
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    Request::Surround {
        text: text[start..end].to_owned(),
        cursor: cursor - start,
    }
}

/// Parses a request frame received by the daemon.
pub fn parse_request(line: &str) -> Option<Request> {
    if line.len() > MAX_FRAME_BYTES {
        return None;
    }
    serde_json::from_str(line).ok()
}

/// Encodes a daemon→client response frame (no trailing newline).
pub fn encode_response(response: &Response) -> String {
    serde_json::to_string(response).expect("serialize response")
}

/// Parses a response frame received by a client module.
pub fn parse_response(line: &str) -> Option<Response> {
    if line.len() > MAX_FRAME_BYTES {
        return None;
    }
    serde_json::from_str(line).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_version_is_stable() {
        assert_eq!(SCHEMA_VERSION, 11);
    }

    #[test]
    fn handshake_frame_carries_the_client_placement() {
        let response = Response::Ready {
            engines: vec!["pinyin".into(), "direct".into()],
            version: SCHEMA_VERSION,
            placement: "client".into(),
        };
        let encoded = encode_response(&response);
        assert_eq!(parse_response(&encoded), Some(response));
        assert!(encoded.contains("client"));
    }

    #[test]
    fn pointer_file_lives_under_the_runtime_dir() {
        assert!(pointer_file().starts_with(runtime_dir()));
    }

    #[test]
    fn runtime_directory_must_be_private_and_not_a_symlink() {
        let root = tempfile::tempdir().unwrap();
        let runtime = root.path().join("runtime");
        fs::create_dir(&runtime).unwrap();
        fs::set_permissions(&runtime, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(validate_private_dir(&runtime).is_ok());
        fs::set_permissions(&runtime, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(validate_private_dir(&runtime).is_err());
        fs::set_permissions(&runtime, fs::Permissions::from_mode(0o700)).unwrap();
        let link = root.path().join("link");
        std::os::unix::fs::symlink(&runtime, &link).unwrap();
        assert!(validate_private_dir(&link).is_err());
    }

    #[test]
    fn only_one_listener_can_hold_the_runtime_lock() {
        let root = tempfile::tempdir().unwrap();
        let first = lock_listener(root.path()).unwrap();
        assert_eq!(
            lock_listener(root.path()).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        drop(first);
        assert!(lock_listener(root.path()).is_ok());
    }

    #[test]
    fn request_roundtrips_through_json() {
        let request = Request::Key {
            keysym: 97,
            modifiers: 0,
            utf8: Some("a".into()),
        };
        let encoded = encode_request(&request);
        assert_eq!(parse_request(&encoded), Some(request));
    }

    #[test]
    fn response_roundtrips_through_json() {
        let response = Response::Update {
            engine: "pinyin".into(),
            input: "shijie".into(),
            preedit: "世界".into(),
            candidates: vec!["世界".into(), "是".into()],
            cursor_byte: 6,
            page_index: 0,
            selected_slot: 1,
            page_count: 1,
            vertical_candidates: false,
            theme: "light".into(),
            font_size: 18,
        };
        let encoded = encode_response(&response);
        assert_eq!(parse_response(&encoded), Some(response));
    }

    #[test]
    fn oversized_frames_are_rejected() {
        let huge = "x".repeat(MAX_FRAME_BYTES + 1);
        assert_eq!(parse_response(&huge), None);
    }

    #[test]
    fn long_surrounding_text_keeps_the_cursor_and_next_key_connected() {
        use std::os::unix::net::UnixStream;
        use std::thread;

        let text = format!("{}中心{}", "甲\\\n".repeat(30_000), "乙".repeat(30_000));
        let cursor = text.find("中心").unwrap() + "中心".len();
        let (client_stream, mut server_stream) = UnixStream::pair().unwrap();
        let server = thread::spawn(move || {
            writeln!(
                server_stream,
                "{}",
                encode_response(&Response::Ready {
                    engines: vec!["pinyin".into()],
                    version: SCHEMA_VERSION,
                    placement: "client".into(),
                })
            )
            .unwrap();
            let mut reader = BufReader::new(server_stream.try_clone().unwrap());
            let mut frame = String::new();
            reader.read_line(&mut frame).unwrap();
            assert!(frame.len() <= MAX_FRAME_BYTES + 1);
            let Request::Surround { text, cursor } = parse_request(frame.trim_end()).unwrap()
            else {
                panic!("expected surrounding text");
            };
            assert!(text.len() < 100_000);
            assert!(text.is_char_boundary(cursor));
            assert!(text[..cursor].ends_with("中心"));
            assert!(text[cursor..].starts_with('乙'));
            writeln!(server_stream, "{}", encode_response(&Response::Done)).unwrap();

            frame.clear();
            reader.read_line(&mut frame).unwrap();
            assert!(matches!(
                parse_request(frame.trim_end()),
                Some(Request::Key { .. })
            ));
            writeln!(server_stream, "{}", encode_response(&Response::ForwardKey)).unwrap();
            writeln!(server_stream, "{}", encode_response(&Response::Done)).unwrap();
        });
        let mut client = Client::from_stream(client_stream).unwrap();
        assert_eq!(
            client.request(&Request::Surround { text, cursor }),
            Some(Vec::new())
        );
        assert_eq!(
            client.request(&Request::Key {
                keysym: 97,
                modifiers: 0,
                utf8: Some("a".into()),
            }),
            Some(vec![Response::ForwardKey])
        );
        server.join().unwrap();
    }

    #[test]
    fn escaped_surrounding_text_stays_below_the_wire_limit() {
        let text = "\0".repeat(100_000);
        let frame = bounded_request_frame(&Request::Surround {
            text,
            cursor: 50_000,
        })
        .unwrap();
        assert!(frame.len() <= MAX_FRAME_BYTES);
        let Request::Surround { text, cursor } = parse_request(&frame).unwrap() else {
            panic!("expected surrounding text");
        };
        assert_eq!(text.len(), MAX_SURROUNDING_BYTES);
        assert_eq!(cursor, MAX_SURROUNDING_BYTES / 2);
    }

    #[test]
    fn clipped_surrounding_text_keeps_utf8_boundaries_at_document_edges() {
        let text = "界".repeat(10_000);
        for original_cursor in [0, 1, text.len() / 2, text.len()] {
            let Request::Surround { text, cursor } = trim_surround(&text, original_cursor) else {
                panic!("expected surrounding text");
            };
            assert!(text.is_char_boundary(cursor));
            assert!(text.len() <= MAX_SURROUNDING_BYTES + 3);
            assert!(text.chars().all(|character| character == '界'));
            if original_cursor == 0 {
                assert_eq!(cursor, 0);
            }
            if original_cursor == 30_000 {
                assert_eq!(cursor, text.len());
            }
        }
    }

    #[test]
    fn response_mapping_is_total() {
        let effect = fcitx_core::Effect::HideUi {
            context: fcitx_core::InputContextId(0),
        };
        assert_eq!(response_for(&effect), Response::Hide);
        let effect = fcitx_core::Effect::ForwardKey {
            context: fcitx_core::InputContextId(0),
            key: fcitx_core::KeyEvent::press(fcitx_core::Key::Unknown),
        };
        assert_eq!(response_for(&effect), Response::ForwardKey);
    }

    #[test]
    fn paged_core_snapshot_reaches_the_panel_wire_format() {
        use fcitx_core::{Instance, Key, KeyEvent};
        let mut instance = Instance::default();
        let context = instance.create_context();
        instance.focus_in(context);
        for character in "shi".chars() {
            instance.key(context, KeyEvent::press(Key::Character(character)));
        }
        let effects = instance.key(context, KeyEvent::press(Key::Down));
        let update = effects
            .iter()
            .map(response_for)
            .find(|response| matches!(response, Response::Update { .. }))
            .expect("paging must update the panel");
        assert!(matches!(
            update,
            Response::Update {
                engine,
                input,
                page_index: 1,
                page_count,
                ..
            } if engine == "pinyin" && input == "shi" && page_count > 1
        ));
    }

    #[test]
    fn client_consumes_handshake_and_separates_effect_batches() {
        use std::os::unix::net::UnixStream;

        let (client_stream, mut server_stream) = UnixStream::pair().unwrap();
        let server = std::thread::spawn(move || {
            let ready = Response::Ready {
                engines: vec!["pinyin".into(), "direct".into()],
                version: SCHEMA_VERSION,
                placement: "client".into(),
            };
            writeln!(server_stream, "{}", encode_response(&ready)).unwrap();
            let mut reader = BufReader::new(server_stream.try_clone().unwrap());
            let mut request = String::new();
            reader.read_line(&mut request).unwrap();
            assert_eq!(parse_request(request.trim_end()), Some(Request::Focus {}));
            for response in [
                Response::Commit { text: "是".into() },
                Response::Update {
                    engine: "pinyin".into(),
                    input: "shi".into(),
                    preedit: "shi".into(),
                    candidates: vec!["是".into()],
                    cursor_byte: 3,
                    page_index: 0,
                    selected_slot: 0,
                    page_count: 1,
                    vertical_candidates: false,
                    theme: "light".into(),
                    font_size: 18,
                },
                Response::Done,
            ] {
                writeln!(server_stream, "{}", encode_response(&response)).unwrap();
            }
            request.clear();
            reader.read_line(&mut request).unwrap();
            assert_eq!(parse_request(request.trim_end()), Some(Request::Unfocus {}));
            writeln!(server_stream, "{}", encode_response(&Response::Done)).unwrap();
        });

        let mut client = Client::from_stream(client_stream).unwrap();
        assert!(matches!(
            client.ready(),
            Response::Ready {
                version: SCHEMA_VERSION,
                ..
            }
        ));
        let effects = client.request(&Request::Focus {}).unwrap();
        assert_eq!(effects.len(), 2);
        assert_eq!(effects[0], Response::Commit { text: "是".into() });
        assert_eq!(client.request(&Request::Unfocus {}), Some(vec![]));
        server.join().unwrap();
    }

    #[test]
    fn slow_responses_cannot_extend_one_key_request_indefinitely() {
        use std::os::unix::net::UnixStream;

        let (client_stream, mut server_stream) = UnixStream::pair().unwrap();
        let server = std::thread::spawn(move || {
            let ready = Response::Ready {
                engines: vec!["pinyin".into()],
                version: SCHEMA_VERSION,
                placement: "client".into(),
            };
            writeln!(server_stream, "{}", encode_response(&ready)).unwrap();
            let mut reader = BufReader::new(server_stream.try_clone().unwrap());
            let mut request = String::new();
            reader.read_line(&mut request).unwrap();
            assert_eq!(parse_request(request.trim_end()), Some(Request::Focus {}));
            for _ in 0..20 {
                std::thread::sleep(Duration::from_millis(80));
                if writeln!(server_stream, "{}", encode_response(&Response::Hide)).is_err() {
                    break;
                }
            }
        });

        let mut client = Client::from_stream(client_stream).unwrap();
        let start = Instant::now();
        assert_eq!(client.request(&Request::Focus {}), None);
        assert!(start.elapsed() < Duration::from_millis(1_100));
        let retry = Instant::now();
        assert_eq!(client.request(&Request::Unfocus {}), None);
        assert!(retry.elapsed() < Duration::from_millis(200));
        drop(client);
        server.join().unwrap();
    }

    #[test]
    fn peer_liveness_detects_idle_disconnect_before_next_request() {
        use std::os::unix::net::UnixStream;

        let (client, server) = UnixStream::pair().unwrap();
        assert!(peer_connected(&client));
        drop(server);
        assert!(!peer_connected(&client));
    }
}
