//! fcitx-core — the deterministic state machine shared by every frontend.
//!
//! The core owns the engine registry, focus policy, per-context
//! composition, candidate paging, punctuation replacement, and hotkeys.
//! It performs no I/O: frontends deliver normalized events here and apply
//! the returned effects in order. Engines are pure ranking functions over
//! the embedded dictionary.
//!
//! ## Documented state policy
//! - Context ids are monotonically increasing, so a stale id never
//!   silently acts on a replacement context.
//! - At most one context is focused at a time. A focus transfer commits
//!   the outgoing focused context and leaves every other live context
//!   untouched.
//! - The engine decides acceptance. A key is consumed only while the
//!   active engine still returns candidates for the resulting prefix;
//!   when the engine returns none, the pending composition is committed.
//!   A letter that starts a fresh composition is used for that new
//!   composition; otherwise the original key is forwarded.
//! - Candidate paging clamps to the last page of the bounded candidate
//!   list (`MAX_CANDIDATES`). The last page may be partial.
//! - Punctuation keys commit the pending composition first, then the
//!   punctuation, so composed-but-uncommitted text survives.
//! - Surrounding text and the caret rectangle are stored verbatim; the
//!   core never infers the client's caret position.
//! - Hotkeys are evaluated before the engine and are never forwarded.

use std::collections::HashMap;
use std::sync::Arc;

pub mod engine;
pub mod learning;

pub use engine::{AospPinyinEngine, Candidate, DirectEngine, Engine, PinyinEngine, WubiEngine};
pub use learning::{LearnedEntry, Learning};

/// Modifier bits matching the `wl_keyboard` modifier bitmask so frontends
/// pass them through unchanged.
pub mod modifiers {
    pub const SHIFT: u32 = 0x1;
    pub const CAPS_LOCK: u32 = 0x2;
    pub const CTRL: u32 = 0x4;
    pub const ALT: u32 = 0x8;
    pub const SUPER: u32 = 0x40;
}

/// Maximum candidates a frontend receives for one context. Bounds memory
/// and message size on short prefixes, where the dictionary has
/// thousands of matches. Divisible by the shipped page size so the final
/// page is full.
pub const MAX_CANDIDATES: usize = 126;

/// Default candidates per page for the shipped engine.
pub const DEFAULT_PAGE_SIZE: usize = 9;

/// Context identifier. Ids are monotonically increasing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct InputContextId(pub u64);

/// A key event normalized at the frontend boundary. Frontends resolve
/// platform keysyms; the core never sees raw keyboard state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Character(char),
    Space,
    Enter,
    Backspace,
    Up,
    Down,
    Left,
    Right,
    Escape,
    Shift,
    /// A key the frontend could not normalize.
    Unknown,
}

/// One keyboard event and its modifier mask.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyEvent {
    pub key: Key,
    pub pressed: bool,
    pub modifiers: u32,
}

impl KeyEvent {
    pub fn press(key: Key) -> Self {
        Self {
            key,
            pressed: true,
            modifiers: 0,
        }
    }
    pub fn press_with_mods(key: Key, modifiers: u32) -> Self {
        Self {
            key,
            pressed: true,
            modifiers,
        }
    }
}

/// Surrounding text reported by the client: the text around the caret
/// and the caret's UTF-8 byte offset into it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SurroundInfo {
    pub text: String,
    pub cursor: usize,
}

/// The caret rectangle in client-window coordinates (logical pixels),
/// used to place the candidate popup.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CursorRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// Hotkey actions, evaluated before the engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyAction {
    /// Advance to the next engine in the registry, wrapping around.
    SwitchEngine,
}

/// A hotkey rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hotkey {
    pub key: Key,
    /// Exact modifier mask required.
    pub modifiers: u32,
    pub action: HotkeyAction,
}

/// Default hotkey table: Ctrl+Space cycles engines.
pub fn default_hotkeys() -> Vec<Hotkey> {
    vec![Hotkey {
        key: Key::Space,
        modifiers: modifiers::CTRL,
        action: HotkeyAction::SwitchEngine,
    }]
}

/// Ordered, one-shot instructions for a frontend. The daemon answers
/// every accepted request with exactly one batch of these effects, so a
/// client never waits on a response that will not come.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Insert `text` at the client's caret.
    Commit {
        context: InputContextId,
        text: String,
    },
    /// Show or refresh this context's candidate window.
    Update {
        context: InputContextId,
        snapshot: Snapshot,
    },
    /// Hide this context's candidate window.
    HideUi { context: InputContextId },
    /// Forward an unhandled key to the client unchanged.
    ForwardKey {
        context: InputContextId,
        key: KeyEvent,
    },
}

/// Built-in candidate palettes, independent of the desktop theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CandidateTheme {
    #[default]
    Light,
    Dark,
}

/// Appearance is owned by the daemon and shared by every frontend.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CandidateAppearance {
    pub theme: CandidateTheme,
    pub font_size: u8,
}

impl Default for CandidateAppearance {
    fn default() -> Self {
        Self {
            theme: CandidateTheme::Light,
            font_size: 18,
        }
    }
}

impl CandidateAppearance {
    /// Keep the vertical popup below roughly 330 logical pixels for the
    /// shared panel's row spacing. Larger text gets fewer rows per page.
    pub fn vertical_page_limit(self) -> usize {
        match self.font_size {
            16 | 18 => 9,
            20 => 8,
            _ => 7,
        }
    }
}

/// Conservative rows for a toolkit popup near the middle of a logical
/// monitor. Reserve space for window chrome and the panel's own footer;
/// the compositor may still flip the popup near an output edge.
pub fn client_vertical_rows_for_output(logical_height: i32, font_size: u8) -> usize {
    let available = (logical_height.max(1) / 2 - 50).max(1) as f64;
    let factor = f64::from(font_size.clamp(16, 22)) / 18.0;
    ((available / factor - 70.0) / 28.0).floor().max(1.0) as usize
}

/// Everything a frontend renders for one context.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Snapshot {
    /// Active engine id.
    pub engine: String,
    /// Raw composition entered by the user, for the panel input area.
    pub input: String,
    /// Preedit text (the currently highlighted candidate).
    pub preedit: String,
    /// Candidate list, already bounded by `MAX_CANDIDATES`.
    pub candidates: Vec<Candidate>,
    /// UTF-8 byte offset of the caret into `preedit`.
    pub cursor_byte: usize,
    pub page_index: usize,
    pub page_size: usize,
    /// Highlighted candidate slot within the current page.
    pub selected_slot: usize,
    /// Display candidates as a vertical list for this input source.
    pub vertical_candidates: bool,
    pub appearance: CandidateAppearance,
    pub surrounding: SurroundInfo,
    /// Caret rectangle for popup placement.
    pub cursor_rect: CursorRect,
}

impl Snapshot {
    /// Candidates visible on the current page, in display order. The
    /// last page may be partial; indices beyond it clamp to the last
    /// page.
    pub fn page_candidates(&self) -> &[Candidate] {
        if self.page_size == 0 || self.candidates.is_empty() {
            return &[];
        }
        let start = self.page_index.min(self.page_count() - 1) * self.page_size;
        let end = start
            .saturating_add(self.page_size)
            .min(self.candidates.len());
        &self.candidates[start..end]
    }

    /// Total page count (0 when there are no candidates).
    pub fn page_count(&self) -> usize {
        if self.page_size == 0 {
            return 0;
        }
        self.candidates.len().div_ceil(self.page_size)
    }
}

/// The daemon-side state machine.
pub struct Instance {
    engines: Vec<Box<dyn Engine>>,
    active: usize,
    last_non_direct: Option<String>,
    shift_tap: Option<InputContextId>,
    shift_tap_enabled: bool,
    contexts: HashMap<InputContextId, Context>,
    next_id: u64,
    hotkeys: Vec<Hotkey>,
    vertical_sources: std::collections::HashSet<String>,
    vertical_page_limit: Option<usize>,
    appearance: CandidateAppearance,
    chinese_punctuation: bool,
    punctuation_by_source: std::collections::BTreeMap<String, bool>,
    full_width_text: bool,
    learning: Arc<Learning>,
    seen_learning_revision: u64,
    /// The context that currently holds focus, if any.
    focused: Option<InputContextId>,
}

struct Context {
    /// Raw input typed since the last commit.
    input: String,
    /// Surrounding text as last reported by the client.
    surrounding: SurroundInfo,
    /// Candidates produced for `input`; at most `MAX_CANDIDATES`.
    candidates: Vec<Candidate>,
    page_size: usize,
    output_height: Option<i32>,
    page_index: usize,
    selected_slot: usize,
    cursor_rect: CursorRect,
    single_quote_open: bool,
    double_quote_open: bool,
    /// Whether commits from this field may update personalized history.
    learning_enabled: bool,
}

impl Default for Instance {
    fn default() -> Self {
        Self::new(default_engines(), default_hotkeys())
    }
}

impl Instance {
    /// Builds an instance from an ordered engine registry and hotkey table.
    pub fn new(engines: Vec<Box<dyn Engine>>, hotkeys: Vec<Hotkey>) -> Self {
        assert!(!engines.is_empty(), "at least one engine is required");
        Self {
            last_non_direct: engines
                .iter()
                .find(|engine| engine.id() != "direct")
                .map(|engine| engine.id().to_owned()),
            engines,
            active: 0,
            shift_tap: None,
            shift_tap_enabled: true,
            contexts: HashMap::new(),
            next_id: 1,
            hotkeys,
            vertical_sources: std::collections::HashSet::new(),
            vertical_page_limit: None,
            appearance: CandidateAppearance::default(),
            chinese_punctuation: true,
            punctuation_by_source: std::collections::BTreeMap::new(),
            full_width_text: false,
            learning: Arc::new(Learning::default()),
            seen_learning_revision: 0,
            focused: None,
        }
    }

    pub fn set_vertical_sources(&mut self, sources: std::collections::HashSet<String>) {
        self.vertical_sources = sources;
        self.reflow_page_sizes();
    }

    /// A frontend can lower the vertical page size for a short output.
    /// This does not change the engine's candidate order.
    pub fn set_vertical_page_limit(&mut self, limit: Option<usize>) -> bool {
        let limit = limit.map(|value| value.max(1));
        if self.vertical_page_limit != limit {
            self.vertical_page_limit = limit;
            self.reflow_page_sizes();
            return true;
        }
        false
    }

    /// Enables the short Shift tap that toggles the direct source.
    pub fn set_shift_tap_switch(&mut self, enabled: bool) {
        self.shift_tap_enabled = enabled;
        self.shift_tap = None;
    }

    pub fn set_candidate_appearance(&mut self, appearance: CandidateAppearance) {
        self.appearance = appearance;
        self.reflow_page_sizes();
    }

    fn effective_page_size(&self, id: InputContextId) -> usize {
        let size = self.engines[self.active].page_size().max(1);
        if self
            .vertical_sources
            .contains(self.engines[self.active].id())
        {
            let client_limit = self.contexts.get(&id).and_then(|context| {
                context.output_height.map(|height| {
                    client_vertical_rows_for_output(height, self.appearance.font_size)
                })
            });
            size.min(self.appearance.vertical_page_limit())
                .min(self.vertical_page_limit.unwrap_or(usize::MAX))
                .min(client_limit.unwrap_or(usize::MAX))
        } else {
            size
        }
    }

    fn reflow_page_sizes(&mut self) {
        for id in self.contexts.keys().copied().collect::<Vec<_>>() {
            let size = self.effective_page_size(id);
            let context = self.contexts.get_mut(&id).expect("listed context exists");
            if context.candidates.is_empty() {
                continue;
            }
            let selected = context
                .page_index
                .saturating_mul(context.page_size)
                .saturating_add(context.selected_slot)
                .min(context.candidates.len() - 1);
            context.page_size = size;
            context.page_index = selected / size;
            context.selected_slot = selected % size;
        }
    }

    /// A client module reports its current monitor's logical height.
    /// Reflow only changes pagination; the selected candidate is preserved.
    pub fn set_context_output_height(
        &mut self,
        id: InputContextId,
        height: Option<i32>,
    ) -> Vec<Effect> {
        let height = height
            .filter(|value| *value > 0)
            .map(|value| value.min(32768));
        let Some(context) = self.contexts.get_mut(&id) else {
            return Vec::new();
        };
        if context.output_height == height {
            return Vec::new();
        }
        context.output_height = height;
        let open = !context.candidates.is_empty();
        self.reflow_page_sizes();
        if open {
            vec![self.update(id)]
        } else {
            Vec::new()
        }
    }

    /// Applies a shortcut change without replacing engines or composition.
    pub fn set_hotkeys(&mut self, hotkeys: Vec<Hotkey>) {
        self.hotkeys = hotkeys;
        self.shift_tap = None;
    }

    /// Repaint open candidate windows after a presentation-only reload.
    /// Keep the input, page, and highlighted candidate intact.
    pub fn presentation_updates(&self) -> Vec<Effect> {
        self.contexts
            .iter()
            .filter(|(_, context)| !context.candidates.is_empty())
            .map(|(id, _)| self.update(*id))
            .collect()
    }

    pub fn set_chinese_punctuation(&mut self, enabled: bool) {
        self.chinese_punctuation = enabled;
    }

    pub fn set_punctuation_by_source(
        &mut self,
        settings: std::collections::BTreeMap<String, bool>,
    ) {
        self.punctuation_by_source = settings;
    }

    pub fn set_full_width_text(&mut self, enabled: bool) {
        self.full_width_text = enabled;
    }

    pub fn set_learning(&mut self, learning: Arc<Learning>) {
        self.seen_learning_revision = learning.revision();
        self.learning = learning;
    }

    /// Adds a user dictionary entry and updates open compositions.
    pub fn add_user_word(
        &mut self,
        engine: &str,
        code: &str,
        text: &str,
    ) -> Result<(bool, Vec<Effect>), String> {
        let changed = self.learning.add_user_word(engine, code, text)?;
        Ok((
            changed,
            if changed {
                self.refresh_learning()
            } else {
                Vec::new()
            },
        ))
    }

    /// Removes an explicitly added entry; selection history is untouched.
    pub fn remove_user_word(
        &mut self,
        engine: &str,
        code: &str,
        text: &str,
    ) -> (bool, Vec<Effect>) {
        let changed = self.learning.remove_user_word(engine, code, text);
        (
            changed,
            if changed {
                self.refresh_learning()
            } else {
                Vec::new()
            },
        )
    }

    pub fn user_words(&self) -> Vec<LearnedEntry> {
        self.learning.user_words()
    }

    /// Reset selection-based ranking without deleting custom words.
    pub fn clear_learning(&mut self) -> (bool, Vec<Effect>) {
        let changed = self.learning.clear_rankings();
        (
            changed,
            if changed {
                self.refresh_learning()
            } else {
                Vec::new()
            },
        )
    }

    /// Rebuild candidates for currently composing contexts after shared
    /// learning changes, including changes made by another frontend.
    pub fn refresh_learning(&mut self) -> Vec<Effect> {
        self.seen_learning_revision = self.learning.revision();
        let ids: Vec<_> = self
            .contexts
            .iter()
            .filter(|(_, context)| !context.input.is_empty())
            .map(|(id, _)| *id)
            .collect();
        ids.into_iter().flat_map(|id| self.refresh(id)).collect()
    }

    /// Refresh open candidates only when another frontend changed the
    /// shared history since this instance last observed it.
    pub fn refresh_learning_if_changed(&mut self) -> Vec<Effect> {
        if self.learning.revision() == self.seen_learning_revision {
            Vec::new()
        } else {
            self.refresh_learning()
        }
    }

    /// Registers a context. Ids are monotonic; older ids from the same
    /// client become stale.
    pub fn create_context(&mut self) -> InputContextId {
        let id = InputContextId(self.next_id);
        self.next_id = self.next_id.checked_add(1).expect("context ids exhausted");
        self.contexts.insert(
            id,
            Context {
                input: String::new(),
                surrounding: SurroundInfo::default(),
                candidates: Vec::new(),
                page_size: 0,
                output_height: None,
                page_index: 0,
                selected_slot: 0,
                cursor_rect: CursorRect::default(),
                single_quote_open: false,
                double_quote_open: false,
                learning_enabled: true,
            },
        );
        id
    }

    /// Live context count.
    pub fn context_count(&self) -> usize {
        self.contexts.len()
    }

    /// The focused context id, if any.
    pub fn focused(&self) -> Option<InputContextId> {
        self.focused
    }

    /// Active engine id.
    pub fn engine_id(&self) -> String {
        self.engines[self.active].id().to_string()
    }

    /// Engine ids in registry order.
    pub fn engine_ids(&self) -> Vec<String> {
        self.engines.iter().map(|e| e.id().to_string()).collect()
    }

    /// Whether this live context currently receives key events.
    pub fn is_focused(&self, id: InputContextId) -> bool {
        self.focused == Some(id)
    }

    /// Set the privacy policy for one text field without interrupting its composition.
    pub fn set_learning_enabled(&mut self, id: InputContextId, enabled: bool) {
        if let Some(context) = self.contexts.get_mut(&id) {
            context.learning_enabled = enabled;
        }
    }

    fn learning_enabled(&self, id: InputContextId) -> bool {
        self.contexts
            .get(&id)
            .is_some_and(|context| context.learning_enabled)
    }

    /// Replace a validated engine registry and hotkeys while keeping live
    /// context ids. Open compositions are committed exactly once before
    /// the new engine refreshes each context.
    pub fn reconfigure(
        &mut self,
        engines: Vec<Box<dyn Engine>>,
        hotkeys: Vec<Hotkey>,
    ) -> Vec<Effect> {
        assert!(!engines.is_empty(), "at least one engine is required");
        let active_id = self.engine_id();
        let ids: Vec<InputContextId> = self.contexts.keys().copied().collect();
        let mut effects = Vec::new();
        for id in &ids {
            effects.extend(self.commit_open(*id));
        }
        self.engines = engines;
        self.shift_tap = None;
        if self
            .last_non_direct
            .as_ref()
            .is_none_or(|last| !self.engines.iter().any(|engine| engine.id() == last))
        {
            self.last_non_direct = self
                .engines
                .iter()
                .find(|engine| engine.id() != "direct")
                .map(|engine| engine.id().to_owned());
        }
        self.active = self
            .engines
            .iter()
            .position(|engine| engine.id() == active_id)
            .unwrap_or(0);
        self.hotkeys = hotkeys;
        for id in ids {
            effects.extend(self.refresh(id));
        }
        effects
    }

    /// The client's text field gained focus. The outgoing focused
    /// context commits its open composition; every other live context is
    /// left untouched.
    pub fn focus_in(&mut self, id: InputContextId) -> Vec<Effect> {
        if !self.contexts.contains_key(&id) {
            return Vec::new();
        }
        if self.focused == Some(id) {
            return vec![self.update(id)];
        }
        let mut effects = Vec::new();
        if let Some(prev) = self.focused {
            self.shift_tap = None;
            if self.contexts.contains_key(&prev) {
                effects.extend(self.commit_open(prev));
                effects.push(Effect::HideUi { context: prev });
            }
        }
        self.focused = Some(id);
        effects.extend(self.refresh(id));
        effects
    }

    /// The client's text field lost focus: commit the open composition
    /// and hide the popup. The context stays alive for a later focus-in.
    pub fn focus_out(&mut self, id: InputContextId) -> Vec<Effect> {
        let mut effects = self.commit_open(id);
        effects.push(Effect::HideUi { context: id });
        if self.focused == Some(id) {
            self.focused = None;
            self.shift_tap = None;
        }
        effects
    }

    /// The target has already detached (for example, a Wayland input-method
    /// deactivation). Discard composition because a commit can no longer be
    /// delivered to that target.
    pub fn focus_out_cancel(&mut self, id: InputContextId) -> Vec<Effect> {
        self.reset_one(id);
        if self.focused == Some(id) {
            self.focused = None;
            self.shift_tap = None;
        }
        vec![Effect::HideUi { context: id }]
    }

    /// Client disconnects: commit, hide, and forget the context.
    pub fn disconnect(&mut self, id: InputContextId) -> Vec<Effect> {
        let effects = self.focus_out(id);
        self.contexts.remove(&id);
        effects
    }

    /// Client reports surrounding text (UTF-8 byte cursor). Returns no
    /// effects when the value is unchanged.
    pub fn surround_update(&mut self, id: InputContextId, info: SurroundInfo) -> Vec<Effect> {
        let Some(ctx) = self.contexts.get_mut(&id) else {
            return Vec::new();
        };
        if ctx.surrounding == info {
            return Vec::new();
        }
        ctx.surrounding = info;
        vec![self.update(id)]
    }

    /// Client reports the caret rectangle for popup placement.
    pub fn set_cursor_rect(&mut self, id: InputContextId, rect: CursorRect) -> Vec<Effect> {
        let Some(ctx) = self.contexts.get_mut(&id) else {
            return Vec::new();
        };
        if ctx.cursor_rect == rect {
            return Vec::new();
        }
        ctx.cursor_rect = rect;
        vec![self.update(id)]
    }

    /// Key event for the focused context. Hotkeys win over the engine.
    pub fn key(&mut self, id: InputContextId, event: KeyEvent) -> Vec<Effect> {
        if self.focused != Some(id) || !self.contexts.contains_key(&id) {
            return Vec::new();
        }
        if event.key == Key::Shift {
            if !self.shift_tap_enabled {
                return vec![self.forward_key(id, event)];
            }
            if event.pressed {
                self.shift_tap = (event.modifiers & !modifiers::SHIFT == 0).then_some(id);
                return vec![self.forward_key(id, event)];
            }
            let tapped = self.shift_tap.take() == Some(id);
            let mut effects = if tapped {
                self.toggle_direct()
            } else {
                Vec::new()
            };
            effects.push(self.forward_key(id, event));
            return effects;
        }
        if event.pressed {
            self.shift_tap = None;
        } else {
            return Vec::new();
        }
        for h in &self.hotkeys {
            if h.key == event.key && h.modifiers == event.modifiers {
                return self.switch_engine();
            }
        }
        if self.engines[self.active].id() == "direct" {
            return vec![self.forward_or_full_width(id, event)];
        }
        let open = self.is_open(id);
        let plain = event.modifiers & !(modifiers::SHIFT | modifiers::CAPS_LOCK) == 0;
        let plain_navigation = event.modifiers & !modifiers::CAPS_LOCK == 0;
        match event.key {
            Key::Space | Key::Enter if open && plain => {
                self.select_slot(id, self.contexts[&id].selected_slot)
            }
            Key::Backspace if open && plain => self.pop_char(id),
            Key::Character('\'')
                if open
                    && plain
                    && matches!(self.engines[self.active].id(), "pinyin" | "aosp-pinyin")
                    && !self.contexts[&id].input.ends_with('\'') =>
            {
                self.push_char(id, event)
            }
            Key::Character('-' | '[') if open && plain => self.page(id, false),
            Key::Character('=' | ']') if open && plain => self.page(id, true),
            Key::Character(c) if plain && engine::is_punctuation_key(c) => {
                self.punct(id, &c.to_string())
            }
            Key::Up if open && plain_navigation => {
                if self.vertical_sources.contains(&self.engine_id()) {
                    self.move_selection(id, false)
                } else {
                    self.page(id, false)
                }
            }
            Key::Down if open && plain_navigation => {
                if self.vertical_sources.contains(&self.engine_id()) {
                    self.move_selection(id, true)
                } else {
                    self.page(id, true)
                }
            }
            Key::Left if open && plain_navigation => {
                if self.vertical_sources.contains(&self.engine_id()) {
                    self.page(id, false)
                } else {
                    self.move_selection(id, false)
                }
            }
            Key::Right if open && plain_navigation => {
                if self.vertical_sources.contains(&self.engine_id()) {
                    self.page(id, true)
                } else {
                    self.move_selection(id, true)
                }
            }
            Key::Escape if open && plain_navigation => self.reset_one_vec(id),
            Key::Character(c) if open && plain && ('1'..='9').contains(&c) => {
                self.select_slot(id, c as usize - '1' as usize)
            }
            Key::Character(c)
                if c.is_alphabetic() && plain && event.modifiers & modifiers::SHIFT != 0 =>
            {
                let mut effects = self.commit_open(id);
                effects.push(self.forward_or_full_width(id, event));
                if open {
                    effects.push(Effect::HideUi { context: id });
                }
                effects
            }
            Key::Character(c)
                if c.is_alphabetic() && event.modifiers & !modifiers::CAPS_LOCK == 0 =>
            {
                self.push_char(id, event)
            }
            Key::Character(c) if open && self.full_width_text && plain && c.is_ascii_graphic() => {
                let mut effects = self.commit_open(id);
                effects.push(self.forward_or_full_width(id, event));
                effects.push(Effect::HideUi { context: id });
                effects
            }
            _ => vec![self.forward_or_full_width(id, event)],
        }
    }

    fn is_open(&self, id: InputContextId) -> bool {
        self.contexts
            .get(&id)
            .map(|c| !c.candidates.is_empty())
            .unwrap_or(false)
    }

    /// Appends a letter to the context's composition and refreshes
    /// the candidate window. At the engine's maximum composition
    /// length the open composition is committed and hidden first, so the
    /// oldest text reaches the client before the newest.
    fn push_char(&mut self, id: InputContextId, event: KeyEvent) -> Vec<Effect> {
        let Key::Character(c) = event.key else {
            unreachable!("only character keys reach push_char");
        };
        let engine = &*self.engines[self.active];
        let engine_id = engine.id().to_owned();
        let limit = engine.max_input_chars();
        let current = &self.contexts[&id].input;
        let at_limit = !current.is_empty() && current.chars().count() >= limit;
        let mut next = if at_limit {
            c.to_string()
        } else {
            format!("{current}{c}")
        };
        let mut candidates = engine.candidates(&next);
        self.learning
            .rank_with_limit(&engine_id, &next, &mut candidates, MAX_CANDIDATES);
        let page_size = self.effective_page_size(id);
        let mut effects = Vec::new();
        if at_limit {
            effects.extend(self.commit_open(id));
            effects.push(Effect::HideUi { context: id });
        }
        if candidates.is_empty() {
            if !at_limit && self.is_open(id) {
                effects.extend(self.commit_open(id));
                effects.push(Effect::HideUi { context: id });
                // The letter that ends one dictionary phrase may begin
                // the next. Keep it inside the IM when it has candidates
                // on its own; otherwise preserve the original key.
                next = c.to_string();
                candidates = self.engines[self.active].candidates(&next);
                self.learning
                    .rank_with_limit(&engine_id, &next, &mut candidates, MAX_CANDIDATES);
            }
            if candidates.is_empty() {
                self.reset_one(id);
                effects.push(self.forward_or_full_width(id, event));
                return effects;
            }
        }
        let ctx = &mut self.contexts.get_mut(&id).expect("focused context exists");
        ctx.input = next;
        ctx.candidates = candidates;
        ctx.page_size = page_size;
        ctx.page_index = 0;
        ctx.selected_slot = 0;
        effects.push(self.update(id));
        effects
    }

    /// Remove one Unicode scalar from the composition and refresh the
    /// candidate list. The original key is forwarded when no composition
    /// is open, so the application can edit its own text normally.
    fn pop_char(&mut self, id: InputContextId) -> Vec<Effect> {
        let ctx = self.contexts.get_mut(&id).expect("focused context exists");
        ctx.input.pop();
        if ctx.input.is_empty() {
            self.reset_one(id);
            return vec![self.update(id)];
        }
        let engine_id = self.engine_id();
        let ctx = self.contexts.get_mut(&id).expect("focused context exists");
        ctx.candidates = self.engines[self.active].candidates(&ctx.input);
        self.learning
            .rank_with_limit(&engine_id, &ctx.input, &mut ctx.candidates, MAX_CANDIDATES);
        ctx.page_index = 0;
        ctx.selected_slot = 0;
        vec![self.update(id)]
    }

    /// Commits the open composition of `id` (nothing when closed).
    fn commit_open(&mut self, id: InputContextId) -> Vec<Effect> {
        if self.is_open(id) {
            let text = self.snapshot(id).preedit;
            self.reset_one(id);
            vec![Effect::Commit { context: id, text }]
        } else {
            Vec::new()
        }
    }

    fn punct(&mut self, id: InputContextId, ascii: &str) -> Vec<Effect> {
        if self.is_open(id) && self.learning_enabled(id) {
            let snapshot = self.snapshot(id);
            self.learning
                .record(&snapshot.engine, &snapshot.input, &snapshot.preedit);
        }
        let mut effects = self.commit_open(id);
        let chinese_punctuation = self
            .punctuation_by_source
            .get(self.engines[self.active].id())
            .copied()
            .unwrap_or(self.chinese_punctuation);
        let punctuation = if chinese_punctuation {
            match ascii {
                "'" => {
                    let context = self.contexts.get_mut(&id).expect("focused context exists");
                    let symbol = if context.single_quote_open {
                        "’"
                    } else {
                        "‘"
                    };
                    context.single_quote_open = !context.single_quote_open;
                    symbol.to_owned()
                }
                "\"" => {
                    let context = self.contexts.get_mut(&id).expect("focused context exists");
                    let symbol = if context.double_quote_open {
                        "”"
                    } else {
                        "“"
                    };
                    context.double_quote_open = !context.double_quote_open;
                    symbol.to_owned()
                }
                _ => engine::punctuation(ascii),
            }
        } else if self.full_width_text {
            ascii
                .chars()
                .map(|character| full_width_ascii(character).unwrap_or(character))
                .collect()
        } else {
            ascii.to_owned()
        };
        effects.push(Effect::Commit {
            context: id,
            text: punctuation,
        });
        effects.push(Effect::HideUi { context: id });
        effects
    }

    /// Pages the candidate list, clamping to the first and last pages.
    pub fn page(&mut self, id: InputContextId, forward: bool) -> Vec<Effect> {
        let Some(ctx) = self.contexts.get_mut(&id) else {
            return Vec::new();
        };
        if ctx.page_size == 0 || ctx.candidates.is_empty() {
            return Vec::new();
        }
        let last = (ctx.candidates.len() - 1) / ctx.page_size;
        let next = if forward {
            ctx.page_index.saturating_add(1).min(last)
        } else {
            ctx.page_index.saturating_sub(1)
        };
        if next == ctx.page_index {
            return Vec::new();
        }
        ctx.page_index = next;
        ctx.selected_slot = 0;
        vec![self.update(id)]
    }

    /// Moves the highlight by one candidate, crossing page boundaries.
    fn move_selection(&mut self, id: InputContextId, forward: bool) -> Vec<Effect> {
        let Some(ctx) = self.contexts.get_mut(&id) else {
            return Vec::new();
        };
        if ctx.page_size == 0 || ctx.candidates.is_empty() {
            return Vec::new();
        }
        let current = ctx.page_index * ctx.page_size + ctx.selected_slot;
        let next = if forward {
            current.saturating_add(1).min(ctx.candidates.len() - 1)
        } else {
            current.saturating_sub(1)
        };
        if next == current {
            return Vec::new();
        }
        ctx.page_index = next / ctx.page_size;
        ctx.selected_slot = next % ctx.page_size;
        vec![self.update(id)]
    }

    /// Global reset: every context loses its composition and popup.
    pub fn reset(&mut self) {
        let ids: Vec<InputContextId> = self.contexts.keys().copied().collect();
        for id in ids {
            self.reset_one(id);
        }
    }

    fn reset_one_vec(&mut self, id: InputContextId) -> Vec<Effect> {
        self.reset_one(id);
        vec![self.update(id)]
    }

    fn reset_one(&mut self, id: InputContextId) {
        if let Some(ctx) = self.contexts.get_mut(&id) {
            ctx.input.clear();
            ctx.candidates.clear();
            ctx.page_index = 0;
            ctx.selected_slot = 0;
            ctx.page_size = 0;
        }
    }

    /// Selects the candidate in `slot` of the current page and commits
    /// it, then hides the popup.
    pub fn select_slot(&mut self, id: InputContextId, slot: usize) -> Vec<Effect> {
        let snapshot = self.snapshot(id);
        match snapshot.page_candidates().get(slot) {
            Some(candidate) => {
                let text = candidate.text.clone();
                if self.learning_enabled(id) {
                    self.learning
                        .record(&snapshot.engine, &snapshot.input, &text);
                }
                self.reset_one(id);
                vec![
                    Effect::Commit { context: id, text },
                    Effect::HideUi { context: id },
                ]
            }
            None => Vec::new(),
        }
    }

    /// Select an engine by id. Unknown ids leave all state unchanged.
    pub fn set_engine(&mut self, engine_id: &str) -> Option<Vec<Effect>> {
        let next = self
            .engines
            .iter()
            .position(|engine| engine.id() == engine_id)?;
        if next == self.active {
            return Some(Vec::new());
        }
        let ids: Vec<InputContextId> = self.contexts.keys().copied().collect();
        let mut effects = Vec::new();
        for id in &ids {
            effects.extend(self.commit_open(*id));
        }
        self.active = next;
        self.shift_tap = None;
        if engine_id != "direct" {
            self.last_non_direct = Some(engine_id.to_owned());
        }
        for id in ids {
            effects.extend(self.refresh(id));
        }
        Some(effects)
    }

    fn switch_engine(&mut self) -> Vec<Effect> {
        let next = (self.active + 1) % self.engines.len();
        let id = self.engines[next].id().to_owned();
        self.set_engine(&id).expect("next engine exists")
    }

    fn toggle_direct(&mut self) -> Vec<Effect> {
        let target = if self.engine_id() == "direct" {
            self.last_non_direct.as_deref()
        } else {
            Some("direct")
        };
        target
            .and_then(|id| self.engines.iter().find(|engine| engine.id() == id))
            .map(|engine| engine.id().to_owned())
            .and_then(|id| self.set_engine(&id))
            .unwrap_or_default()
    }

    fn refresh(&mut self, id: InputContextId) -> Vec<Effect> {
        let page_size = self.effective_page_size(id);
        let Some(ctx) = self.contexts.get_mut(&id) else {
            return Vec::new();
        };
        let engine = &*self.engines[self.active];
        let mut candidates = engine.candidates(&ctx.input);
        self.learning
            .rank_with_limit(engine.id(), &ctx.input, &mut candidates, MAX_CANDIDATES);
        ctx.candidates = candidates;
        ctx.page_size = page_size;
        ctx.page_index = 0;
        ctx.selected_slot = 0;
        vec![self.update(id)]
    }

    fn update(&self, id: InputContextId) -> Effect {
        Effect::Update {
            context: id,
            snapshot: self.snapshot(id),
        }
    }

    fn forward_key(&self, id: InputContextId, event: KeyEvent) -> Effect {
        Effect::ForwardKey {
            context: id,
            key: event,
        }
    }

    fn forward_or_full_width(&self, id: InputContextId, event: KeyEvent) -> Effect {
        let plain = event.modifiers & !(modifiers::SHIFT | modifiers::CAPS_LOCK) == 0;
        let converted = match event.key {
            Key::Space if self.full_width_text && plain => Some('\u{3000}'),
            Key::Character(character) if self.full_width_text && plain => {
                full_width_ascii(character)
            }
            _ => None,
        };
        match converted {
            Some(character) => Effect::Commit {
                context: id,
                text: character.to_string(),
            },
            None => self.forward_key(id, event),
        }
    }

    /// Snapshot for a live context.
    pub fn snapshot(&self, id: InputContextId) -> Snapshot {
        let Some(ctx) = self.contexts.get(&id) else {
            return Snapshot::default();
        };
        let page_size = ctx.page_size.max(1);
        let page_index = if ctx.candidates.is_empty() {
            0
        } else {
            ctx.page_index
                .min(ctx.candidates.len().div_ceil(page_size) - 1)
        };
        let start = (page_index * page_size).min(ctx.candidates.len());
        let selected_slot = ctx
            .selected_slot
            .min(ctx.candidates.len().saturating_sub(start + 1));
        let preedit = ctx
            .candidates
            .get(start + selected_slot)
            .map(|c| c.text.clone())
            .unwrap_or_default();
        Snapshot {
            engine: self.engine_id(),
            input: ctx.input.clone(),
            cursor_byte: preedit.len(),
            preedit,
            candidates: ctx.candidates.clone(),
            page_index,
            page_size,
            selected_slot,
            vertical_candidates: self.vertical_sources.contains(&self.engine_id()),
            appearance: self.appearance,
            surrounding: ctx.surrounding.clone(),
            cursor_rect: ctx.cursor_rect,
        }
    }
}

fn full_width_ascii(character: char) -> Option<char> {
    match character {
        ' ' => Some('\u{3000}'),
        '!'..='~' => char::from_u32(character as u32 + 0xfee0),
        _ => None,
    }
}

/// The shipped default engine registry: Pinyin then direct.
pub fn default_engines() -> Vec<Box<dyn Engine>> {
    vec![Box::new(PinyinEngine::default()), Box::new(DirectEngine)]
}

#[cfg(test)]
mod tests {
    use super::*;

    struct OneLetterEngine;

    struct BroadPrefixEngine;

    impl Engine for BroadPrefixEngine {
        fn id(&self) -> &str {
            "broad-prefix"
        }
        fn candidates(&self, input: &str) -> Vec<Candidate> {
            match input {
                "a" => (0..MAX_CANDIDATES + 50)
                    .map(|index| Candidate::plain(index.to_string()))
                    .collect(),
                "ab" => vec![Candidate::plain("ab")],
                _ => Vec::new(),
            }
        }
        fn page_size(&self) -> usize {
            9
        }
    }

    impl Engine for OneLetterEngine {
        fn id(&self) -> &str {
            "one-letter"
        }
        fn candidates(&self, input: &str) -> Vec<Candidate> {
            if input == "a" {
                vec![Candidate::plain("啊")]
            } else {
                Vec::new()
            }
        }
        fn page_size(&self) -> usize {
            1
        }
    }

    fn open_context(inst: &mut Instance, word: &str) -> InputContextId {
        let id = inst.create_context();
        inst.focus_in(id);
        for c in word.chars() {
            inst.key(id, KeyEvent::press(Key::Character(c)));
        }
        id
    }

    #[test]
    fn context_ids_are_monotonic() {
        let mut inst = Instance::default();
        let a = inst.create_context();
        let b = inst.create_context();
        assert_eq!(b.0, a.0 + 1);
        assert_eq!(inst.context_count(), 2);
    }

    #[test]
    fn fresh_context_is_inactive() {
        let mut inst = Instance::default();
        let id = inst.create_context();
        assert_eq!(inst.focused(), None);
        assert!(!inst.is_open(id));
    }

    #[test]
    fn focus_in_activates_and_reports() {
        let mut inst = Instance::default();
        let id = inst.create_context();
        let effects = inst.focus_in(id);
        assert_eq!(effects.len(), 1);
        assert!(matches!(effects[0], Effect::Update { .. }));
        assert_eq!(inst.focused(), Some(id));
    }

    #[test]
    fn panel_input_keeps_raw_spelling_separate_from_preedit() {
        let mut inst = Instance::default();
        let id = open_context(&mut inst, "shi");
        let snapshot = inst.snapshot(id);
        assert_eq!(snapshot.input, "shi");
        assert_eq!(snapshot.preedit, "是");
    }

    #[test]
    fn focus_transfer_commits_only_the_outgoing_context() {
        let mut inst = Instance::default();
        let a = inst.create_context();
        let b = inst.create_context();
        inst.focus_in(a);
        for c in "shi".chars() {
            inst.key(a, KeyEvent::press(Key::Character(c)));
        }
        // a holds an open composition; b is live and empty.
        assert!(inst.is_open(a));
        assert!(!inst.is_open(b));
        let effects = inst.focus_in(b);
        // The outgoing context commits; the new one gets an Update.
        assert_eq!(
            effects.first(),
            Some(&Effect::Commit {
                context: a,
                text: "是".into()
            })
        );
        assert!(matches!(effects.last().unwrap(), Effect::Update { .. }));
        assert_eq!(inst.focused(), Some(b));
        assert!(!inst.is_open(a));
        assert!(!inst
            .focus_in(a)
            .iter()
            .any(|effect| matches!(effect, Effect::Commit { .. })));
    }

    #[test]
    fn late_old_focus_out_does_not_cancel_new_fields_shift_tap() {
        for cancel in [false, true] {
            let mut inst = Instance::default();
            let old = inst.create_context();
            let current = inst.create_context();
            inst.focus_in(old);
            inst.focus_in(current);
            inst.key(
                current,
                KeyEvent::press_with_mods(Key::Shift, modifiers::SHIFT),
            );
            if cancel {
                inst.focus_out_cancel(old);
            } else {
                inst.focus_out(old);
            }
            assert_eq!(inst.focused(), Some(current));
            inst.key(
                current,
                KeyEvent {
                    key: Key::Shift,
                    pressed: false,
                    modifiers: 0,
                },
            );
            assert_eq!(inst.engine_id(), "direct");
        }
    }

    #[test]
    fn detached_target_cancels_open_composition() {
        let mut inst = Instance::default();
        let id = open_context(&mut inst, "shi");
        assert_eq!(
            inst.focus_out_cancel(id),
            vec![Effect::HideUi { context: id }]
        );
        assert_eq!(inst.focused(), None);
        assert!(!inst.is_open(id));
        assert!(!inst
            .focus_in(id)
            .iter()
            .any(|effect| matches!(effect, Effect::Commit { .. })));
    }

    #[test]
    fn stale_context_is_ignored_not_stored() {
        let mut inst = Instance::default();
        let a = inst.create_context();
        inst.focus_in(a);
        inst.disconnect(a);
        assert!(inst.key(a, KeyEvent::press(Key::Character('s'))).is_empty());
        assert!(inst.focus_in(a).is_empty());
        assert_eq!(inst.focused(), None);
        assert_eq!(inst.context_count(), 0);
    }

    #[test]
    fn punctuation_commits_in_documented_order() {
        let mut inst = Instance::default();
        let id = open_context(&mut inst, "shi");
        let effects = inst.key(id, KeyEvent::press(Key::Character(',')));
        assert_eq!(
            effects,
            vec![
                Effect::Commit {
                    context: id,
                    text: "是".into()
                },
                Effect::Commit {
                    context: id,
                    text: "，".into()
                },
                Effect::HideUi { context: id },
            ]
        );
        assert!(!inst.is_open(id));
        assert!(!inst
            .focus_out(id)
            .iter()
            .any(|effect| matches!(effect, Effect::Commit { .. })));
    }

    #[test]
    fn punctuation_selection_trains_current_page_but_focus_loss_does_not() {
        let learning = Arc::new(Learning::default());
        let mut inst = Instance::default();
        inst.set_learning(learning.clone());
        let id = open_context(&mut inst, "shi");
        inst.page(id, true);
        assert_eq!(inst.snapshot(id).preedit, "师");
        let effects = inst.key(id, KeyEvent::press(Key::Character(',')));
        assert!(effects
            .iter()
            .any(|effect| matches!(effect, Effect::Commit { text, .. } if text == "师")));
        for character in "shi".chars() {
            inst.key(id, KeyEvent::press(Key::Character(character)));
        }
        assert_eq!(inst.snapshot(id).page_candidates()[0].text, "师");

        let untouched = Arc::new(Learning::default());
        let mut other = Instance::default();
        other.set_learning(untouched.clone());
        let other_id = open_context(&mut other, "shi");
        other.focus_out(other_id);
        assert!(untouched.snapshot_since(0).is_none());
    }

    #[test]
    fn private_context_converts_without_recording_selection_or_punctuation() {
        let learning = Arc::new(Learning::default());
        let mut inst = Instance::default();
        inst.set_learning(learning.clone());
        let private = open_context(&mut inst, "shi");
        inst.set_learning_enabled(private, false);
        assert!(inst
            .select_slot(private, 0)
            .iter()
            .any(|effect| matches!(effect, Effect::Commit { text, .. } if text == "是")));
        for character in "shi".chars() {
            inst.key(private, KeyEvent::press(Key::Character(character)));
        }
        assert!(inst
            .key(private, KeyEvent::press(Key::Character(',')))
            .iter()
            .any(|effect| matches!(effect, Effect::Commit { text, .. } if text == "是")));
        assert!(learning.snapshot_since(0).is_none());

        let normal = open_context(&mut inst, "shi");
        inst.select_slot(normal, 0);
        assert!(learning.snapshot_since(0).is_some());
    }

    #[test]
    fn common_chinese_punctuation_commits_after_composition() {
        let mut inst = Instance::default();
        let id = open_context(&mut inst, "shi");
        let effects = inst.key(
            id,
            KeyEvent::press_with_mods(Key::Character('?'), modifiers::SHIFT),
        );
        let committed: Vec<_> = effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::Commit { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(committed, ["是", "？"]);
        assert!(!inst.is_open(id));

        let shortcut = KeyEvent::press_with_mods(Key::Character('!'), modifiers::CTRL);
        assert_eq!(
            inst.key(id, shortcut),
            vec![Effect::ForwardKey {
                context: id,
                key: shortcut,
            }]
        );
    }

    #[test]
    fn chinese_quotes_alternate_per_context_and_ascii_mode_does_not_advance_them() {
        let mut inst = Instance::default();
        let first = inst.create_context();
        let second = inst.create_context();
        inst.focus_in(first);
        let quote = KeyEvent::press_with_mods(Key::Character('"'), modifiers::SHIFT);
        let committed = |effects: Vec<Effect>| {
            effects
                .into_iter()
                .find_map(|effect| match effect {
                    Effect::Commit { text, .. } => Some(text),
                    _ => None,
                })
                .unwrap()
        };
        assert_eq!(committed(inst.key(first, quote)), "“");
        inst.set_chinese_punctuation(false);
        assert_eq!(committed(inst.key(first, quote)), "\"");
        inst.set_chinese_punctuation(true);
        assert_eq!(committed(inst.key(first, quote)), "”");
        inst.focus_in(second);
        assert_eq!(committed(inst.key(second, quote)), "“");
        assert_eq!(
            committed(inst.key(second, KeyEvent::press(Key::Character('\'')))),
            "‘"
        );
        assert_eq!(
            committed(inst.key(second, KeyEvent::press(Key::Character('\'')))),
            "’"
        );
    }

    #[test]
    fn punctuation_changes_with_conversion_source() {
        let mut inst = Instance::new(
            vec![Box::new(PinyinEngine::default()), Box::new(OneLetterEngine)],
            Vec::new(),
        );
        inst.set_chinese_punctuation(false);
        inst.set_punctuation_by_source(std::collections::BTreeMap::from([
            ("pinyin".to_owned(), true),
            ("one-letter".to_owned(), false),
        ]));
        let id = inst.create_context();
        inst.focus_in(id);
        let comma = KeyEvent::press(Key::Character(','));
        assert!(inst
            .key(id, comma)
            .iter()
            .any(|effect| matches!(effect, Effect::Commit { text, .. } if text == "，")));
        inst.set_engine("one-letter").unwrap();
        assert!(inst
            .key(id, comma)
            .iter()
            .any(|effect| matches!(effect, Effect::Commit { text, .. } if text == ",")));
    }

    #[test]
    fn apostrophe_in_pinyin_composition_is_a_syllable_separator() {
        let mut inst = Instance::default();
        let id = open_context(&mut inst, "xi");
        let effects = inst.key(id, KeyEvent::press(Key::Character('\'')));
        assert!(!effects
            .iter()
            .any(|effect| matches!(effect, Effect::Commit { .. })));
        assert_eq!(inst.snapshot(id).input, "xi'");
        for letter in ['a', 'n'] {
            inst.key(id, KeyEvent::press(Key::Character(letter)));
        }
        assert_eq!(inst.snapshot(id).input, "xi'an");
        assert_eq!(inst.snapshot(id).preedit, "西安");
        let position = inst
            .snapshot(id)
            .page_candidates()
            .iter()
            .position(|candidate| candidate.text == "西安")
            .unwrap();
        assert_eq!(
            inst.select_slot(id, position)
                .iter()
                .find_map(|effect| match effect {
                    Effect::Commit { text, .. } => Some(text.as_str()),
                    _ => None,
                }),
            Some("西安")
        );
    }

    #[test]
    fn abbreviated_pinyin_commits_from_the_shared_core() {
        let mut inst = Instance::default();
        let id = open_context(&mut inst, "zg");
        assert_eq!(inst.snapshot(id).preedit, "中国");
        assert_eq!(
            inst.key(id, KeyEvent::press(Key::Space))
                .into_iter()
                .find_map(|effect| match effect {
                    Effect::Commit { text, .. } => Some(text),
                    _ => None,
                }),
            Some("中国".into())
        );
    }

    #[test]
    fn four_character_mixed_pinyin_keeps_composition_open() {
        let mut inst = Instance::default();
        let id = open_context(&mut inst, "beijingdx");
        assert_eq!(inst.snapshot(id).input, "beijingdx");
        assert_eq!(inst.snapshot(id).preedit, "北京大学");
    }

    #[test]
    fn pinyin_punctuation_replaces_ascii_without_open_composition() {
        let mut inst = Instance::default();
        let id = inst.create_context();
        inst.focus_in(id);
        for (key, expected) in [(',', "，"), ('.', "。")] {
            assert_eq!(
                inst.key(id, KeyEvent::press(Key::Character(key))),
                vec![
                    Effect::Commit {
                        context: id,
                        text: expected.into(),
                    },
                    Effect::HideUi { context: id },
                ]
            );
        }
        let shortcut = KeyEvent::press_with_mods(Key::Character(','), modifiers::CTRL);
        assert_eq!(
            inst.key(id, shortcut),
            vec![Effect::ForwardKey {
                context: id,
                key: shortcut,
            }]
        );
        inst.set_engine("direct").unwrap();
        assert_eq!(
            inst.key(id, KeyEvent::press(Key::Character(','))),
            vec![Effect::ForwardKey {
                context: id,
                key: KeyEvent::press(Key::Character(',')),
            }]
        );
    }

    #[test]
    fn ascii_punctuation_commits_after_the_current_candidate() {
        let mut inst = Instance::default();
        inst.set_chinese_punctuation(false);
        let id = open_context(&mut inst, "shi");
        let effects = inst.key(id, KeyEvent::press(Key::Character(',')));
        assert_eq!(
            effects,
            vec![
                Effect::Commit {
                    context: id,
                    text: "是".into(),
                },
                Effect::Commit {
                    context: id,
                    text: ",".into(),
                },
                Effect::HideUi { context: id },
            ]
        );
        assert_eq!(
            inst.key(id, KeyEvent::press(Key::Character('.'))),
            vec![
                Effect::Commit {
                    context: id,
                    text: ".".into(),
                },
                Effect::HideUi { context: id },
            ]
        );
    }

    #[test]
    fn full_width_direct_converts_printable_keys_but_keeps_shortcuts() {
        let mut inst = Instance::new(vec![Box::new(DirectEngine)], Vec::new());
        inst.set_full_width_text(true);
        let id = inst.create_context();
        inst.focus_in(id);
        assert_eq!(
            inst.key(id, KeyEvent::press(Key::Character('a'))),
            vec![Effect::Commit {
                context: id,
                text: "ａ".into(),
            }]
        );
        assert_eq!(
            inst.key(id, KeyEvent::press(Key::Space)),
            vec![Effect::Commit {
                context: id,
                text: "　".into(),
            }]
        );
        let shortcut = KeyEvent::press_with_mods(Key::Character('a'), modifiers::CTRL);
        assert_eq!(
            inst.key(id, shortcut),
            vec![Effect::ForwardKey {
                context: id,
                key: shortcut,
            }]
        );
    }

    #[test]
    fn full_width_shifted_letter_does_not_trigger_shift_tap_switch() {
        let mut inst = Instance::default();
        inst.set_engine("direct").unwrap();
        inst.set_full_width_text(true);
        let id = inst.create_context();
        inst.focus_in(id);
        inst.key(id, KeyEvent::press_with_mods(Key::Shift, modifiers::SHIFT));
        assert_eq!(
            inst.key(
                id,
                KeyEvent::press_with_mods(Key::Character('A'), modifiers::SHIFT)
            ),
            vec![Effect::Commit {
                context: id,
                text: "Ａ".into(),
            }]
        );
        inst.key(
            id,
            KeyEvent {
                key: Key::Shift,
                pressed: false,
                modifiers: 0,
            },
        );
        assert_eq!(inst.engine_id(), "direct");
    }

    #[test]
    fn full_width_uncomposed_key_follows_the_open_candidate() {
        let mut inst = Instance::default();
        inst.set_full_width_text(true);
        let id = open_context(&mut inst, "shi");
        assert_eq!(
            inst.key(id, KeyEvent::press(Key::Character('!'))),
            vec![
                Effect::Commit {
                    context: id,
                    text: "是".into(),
                },
                Effect::Commit {
                    context: id,
                    text: "！".into(),
                },
                Effect::HideUi { context: id },
            ]
        );
        inst.set_chinese_punctuation(false);
        assert_eq!(
            inst.key(id, KeyEvent::press(Key::Character('.'))),
            vec![
                Effect::Commit {
                    context: id,
                    text: "．".into(),
                },
                Effect::HideUi { context: id },
            ]
        );
    }

    #[test]
    fn reset_discards_and_hides() {
        let mut inst = Instance::default();
        let id = open_context(&mut inst, "shi");
        let effects = inst.key(id, KeyEvent::press(Key::Escape));
        assert_eq!(effects, vec![self_update(&inst, id)]);
        let snap = inst.snapshot(id);
        assert_eq!(snap.preedit, "");
        assert!(snap.candidates.is_empty());
    }

    #[test]
    fn macos_candidate_page_keys_work_only_while_composing() {
        let mut inst = Instance::default();
        let id = open_context(&mut inst, "shi");
        assert!(inst.snapshot(id).page_count() > 1);
        for (key, expected_page) in [('=', 1), (']', 2), ('[', 1), ('-', 0)] {
            let effects = inst.key(id, KeyEvent::press(Key::Character(key)));
            assert_eq!(inst.snapshot(id).page_index, expected_page);
            assert_eq!(effects, vec![self_update(&inst, id)]);
        }
        let modified = KeyEvent::press_with_mods(Key::Character('='), modifiers::ALT);
        assert_eq!(
            inst.key(id, modified),
            vec![Effect::ForwardKey {
                context: id,
                key: modified,
            }]
        );
        inst.key(id, KeyEvent::press(Key::Escape));
        let ordinary = KeyEvent::press(Key::Character('='));
        assert_eq!(
            inst.key(id, ordinary),
            vec![Effect::ForwardKey {
                context: id,
                key: ordinary,
            }]
        );
    }

    #[test]
    fn shift_tap_toggles_direct_and_restores_last_conversion_engine() {
        let mut inst = Instance::default();
        let id = inst.create_context();
        inst.focus_in(id);
        let press = KeyEvent::press_with_mods(Key::Shift, modifiers::SHIFT);
        let release = KeyEvent {
            key: Key::Shift,
            pressed: false,
            modifiers: 0,
        };
        assert_eq!(
            inst.key(id, press),
            vec![Effect::ForwardKey {
                context: id,
                key: press
            }]
        );
        inst.key(id, release);
        assert_eq!(inst.engine_id(), "direct");
        inst.key(id, press);
        inst.key(id, release);
        assert_eq!(inst.engine_id(), "pinyin");

        inst.key(id, press);
        inst.key(
            id,
            KeyEvent::press_with_mods(Key::Character('S'), modifiers::SHIFT),
        );
        inst.key(id, release);
        assert_eq!(inst.engine_id(), "pinyin");
    }

    #[test]
    fn shift_letter_passes_through_and_finishes_open_pinyin() {
        let mut inst = Instance::default();
        let id = inst.create_context();
        inst.focus_in(id);
        let shifted = KeyEvent::press_with_mods(Key::Character('X'), modifiers::SHIFT);
        assert_eq!(
            inst.key(id, shifted),
            vec![Effect::ForwardKey {
                context: id,
                key: shifted,
            }]
        );
        for ch in "shi".chars() {
            inst.key(id, KeyEvent::press(Key::Character(ch)));
        }
        assert_eq!(
            inst.key(id, shifted),
            vec![
                Effect::Commit {
                    context: id,
                    text: "是".into(),
                },
                Effect::ForwardKey {
                    context: id,
                    key: shifted,
                },
                Effect::HideUi { context: id },
            ]
        );
        assert!(inst.snapshot(id).input.is_empty());
        assert_eq!(inst.engine_id(), "pinyin");
    }

    #[test]
    fn disabled_shift_tap_forwards_both_edges_without_switching() {
        let mut inst = Instance::default();
        let id = inst.create_context();
        inst.focus_in(id);
        let press = KeyEvent::press_with_mods(Key::Shift, modifiers::SHIFT);
        let release = KeyEvent {
            key: Key::Shift,
            pressed: false,
            modifiers: 0,
        };
        inst.key(id, press);
        inst.set_shift_tap_switch(false);
        assert_eq!(
            inst.key(id, release),
            vec![Effect::ForwardKey {
                context: id,
                key: release
            }]
        );
        inst.key(id, press);
        inst.key(id, release);
        assert_eq!(inst.engine_id(), "pinyin");
        inst.set_shift_tap_switch(true);
        inst.key(id, press);
        inst.key(id, release);
        assert_eq!(inst.engine_id(), "direct");
    }

    fn self_update(inst: &super::Instance, id: InputContextId) -> Effect {
        Effect::Update {
            context: id,
            snapshot: inst.snapshot(id),
        }
    }

    #[test]
    fn surrounding_text_is_stored_verbatim() {
        let mut inst = Instance::default();
        let id = inst.create_context();
        let info = SurroundInfo {
            text: "世界Hello".into(),
            cursor: 6,
        };
        let first = inst.surround_update(id, info.clone());
        assert!(!first.is_empty());
        assert_eq!(inst.surround_update(id, info.clone()), Vec::new());
        assert_eq!(inst.snapshot(id).surrounding, info);
    }

    #[test]
    fn utf8_cursor_offsets_are_byte_offsets() {
        let mut inst = Instance::default();
        let id = open_context(&mut inst, "shijie");
        let snap = inst.snapshot(id);
        assert_eq!(snap.preedit, "世界");
        assert_eq!(snap.cursor_byte, 6);
    }

    #[test]
    fn hotkeys_switch_engines_and_wrap() {
        let mut inst = Instance::default();
        let id = inst.create_context();
        inst.focus_in(id);
        assert_eq!(inst.engine_id(), "pinyin");
        inst.key(id, KeyEvent::press_with_mods(Key::Space, modifiers::CTRL));
        assert_eq!(inst.engine_id(), "direct");
        inst.key(id, KeyEvent::press_with_mods(Key::Space, modifiers::CTRL));
        assert_eq!(inst.engine_id(), "pinyin");
    }

    #[test]
    fn direct_engine_forwards_letters_without_composition() {
        let mut inst = Instance::default();
        let id = inst.create_context();
        inst.focus_in(id);
        inst.key(id, KeyEvent::press_with_mods(Key::Space, modifiers::CTRL));
        let letter = KeyEvent::press(Key::Character('s'));
        assert_eq!(
            inst.key(id, letter),
            vec![Effect::ForwardKey {
                context: id,
                key: letter
            }]
        );
        assert!(!inst.is_open(id));
    }

    #[test]
    fn unmatched_letter_commits_open_text_then_forwards_original_key() {
        let mut inst = Instance::new(vec![Box::new(OneLetterEngine)], Vec::new());
        let id = inst.create_context();
        inst.focus_in(id);
        inst.key(id, KeyEvent::press(Key::Character('a')));
        let next = KeyEvent::press(Key::Character('b'));
        assert_eq!(
            inst.key(id, next),
            vec![
                Effect::Commit {
                    context: id,
                    text: "啊".into()
                },
                Effect::HideUi { context: id },
                Effect::ForwardKey {
                    context: id,
                    key: next
                },
            ]
        );
        assert!(!inst.is_open(id));
        assert_eq!(
            inst.key(id, next),
            vec![Effect::ForwardKey {
                context: id,
                key: next
            }]
        );
    }

    #[test]
    fn consecutive_pinyin_phrases_keep_the_boundary_letter() {
        let mut inst = Instance::default();
        let id = inst.create_context();
        inst.focus_in(id);
        let mut commits = Vec::new();
        let mut forwarded = Vec::new();
        for c in "nihaoshijie".chars() {
            for effect in inst.key(id, KeyEvent::press(Key::Character(c))) {
                match effect {
                    Effect::Commit { text, .. } => commits.push(text),
                    Effect::ForwardKey { key, .. } => forwarded.push(key),
                    _ => {}
                }
            }
        }
        assert_eq!(commits, ["你好"]);
        assert!(forwarded.is_empty());
        assert_eq!(inst.snapshot(id).preedit, "世界");
        assert_eq!(
            inst.key(id, KeyEvent::press(Key::Space)),
            vec![
                Effect::Commit {
                    context: id,
                    text: "世界".into(),
                },
                Effect::HideUi { context: id },
            ]
        );
    }

    #[test]
    fn modified_letter_is_forwarded_unchanged() {
        let mut inst = Instance::default();
        let id = inst.create_context();
        inst.focus_in(id);
        let shortcut = KeyEvent::press_with_mods(Key::Character('c'), modifiers::CTRL);
        assert_eq!(
            inst.key(id, shortcut),
            vec![Effect::ForwardKey {
                context: id,
                key: shortcut
            }]
        );
        assert!(!inst.is_open(id));
    }

    #[test]
    fn modified_navigation_keeps_composition_and_reaches_the_application() {
        let mut inst = Instance::default();
        let id = open_context(&mut inst, "shi");
        let before = inst.snapshot(id);
        for shortcut in [
            KeyEvent::press_with_mods(Key::Down, modifiers::CTRL),
            KeyEvent::press_with_mods(Key::Up, modifiers::SHIFT),
            KeyEvent::press_with_mods(Key::Escape, modifiers::ALT),
        ] {
            assert_eq!(
                inst.key(id, shortcut),
                vec![Effect::ForwardKey {
                    context: id,
                    key: shortcut,
                }]
            );
            assert_eq!(inst.snapshot(id).input, before.input);
            assert_eq!(inst.snapshot(id).page_index, before.page_index);
        }
    }

    #[test]
    fn reconfigure_commits_once_and_keeps_context_identity() {
        let mut inst = Instance::default();
        let id = open_context(&mut inst, "shi");
        let effects = inst.reconfigure(vec![Box::new(DirectEngine)], Vec::new());
        assert_eq!(
            effects
                .iter()
                .filter(|effect| matches!(effect, Effect::Commit { .. }))
                .count(),
            1
        );
        assert_eq!(inst.focused(), Some(id));
        assert_eq!(inst.engine_id(), "direct");
        assert!(!inst.is_open(id));
        assert!(!inst
            .focus_out(id)
            .iter()
            .any(|effect| matches!(effect, Effect::Commit { .. })));
    }

    #[test]
    fn presentation_reload_keeps_open_selection_for_the_next_key() {
        let mut inst = Instance::default();
        let id = open_context(&mut inst, "shi");
        inst.key(id, KeyEvent::press(Key::Right));
        inst.set_vertical_sources(["pinyin".to_owned()].into());
        inst.set_candidate_appearance(CandidateAppearance {
            theme: CandidateTheme::Dark,
            font_size: 20,
        });
        inst.set_hotkeys(vec![Hotkey {
            key: Key::Space,
            modifiers: modifiers::ALT,
            action: HotkeyAction::SwitchEngine,
        }]);
        assert_eq!(inst.presentation_updates(), vec![self_update(&inst, id)]);
        let snapshot = inst.snapshot(id);
        assert_eq!(snapshot.input, "shi");
        assert_eq!(snapshot.selected_slot, 1);
        assert!(snapshot.vertical_candidates);
        assert_eq!(snapshot.appearance.theme, CandidateTheme::Dark);
        assert_eq!(
            inst.key(id, KeyEvent::press(Key::Space)),
            vec![
                Effect::Commit {
                    context: id,
                    text: "市".to_owned(),
                },
                Effect::HideUi { context: id },
            ]
        );
    }

    #[test]
    fn vertical_text_size_reflows_pages_without_changing_the_selected_word() {
        let mut inst = Instance::default();
        let id = open_context(&mut inst, "shi");
        for _ in 0..8 {
            inst.key(id, KeyEvent::press(Key::Right));
        }
        let selected = inst.snapshot(id).preedit;
        inst.set_vertical_sources(["pinyin".to_owned()].into());
        inst.set_candidate_appearance(CandidateAppearance {
            theme: CandidateTheme::Dark,
            font_size: 20,
        });
        let larger = inst.snapshot(id);
        assert_eq!(larger.page_size, 8);
        assert_eq!((larger.page_index, larger.selected_slot), (1, 0));
        assert_eq!(larger.preedit, selected);
        inst.set_candidate_appearance(CandidateAppearance {
            font_size: 22,
            ..larger.appearance
        });
        let largest = inst.snapshot(id);
        assert_eq!(largest.page_size, 7);
        assert_eq!((largest.page_index, largest.selected_slot), (1, 1));
        assert_eq!(largest.preedit, selected);
        assert!(inst.set_vertical_page_limit(Some(2)));
        let short_output = inst.snapshot(id);
        assert_eq!(short_output.page_size, 2);
        assert_eq!(
            (short_output.page_index, short_output.selected_slot),
            (4, 0)
        );
        assert_eq!(short_output.preedit, selected);
        assert!(!inst.set_vertical_page_limit(Some(2)));
        inst.set_vertical_sources(Default::default());
        let horizontal = inst.snapshot(id);
        assert_eq!(horizontal.page_size, 9);
        assert_eq!((horizontal.page_index, horizontal.selected_slot), (0, 8));
        assert_eq!(horizontal.preedit, selected);
    }

    #[test]
    fn client_output_height_reflows_selected_candidate_without_changing_other_contexts() {
        let mut inst = Instance::default();
        inst.set_vertical_sources(["pinyin".to_owned()].into());
        inst.set_candidate_appearance(CandidateAppearance {
            theme: CandidateTheme::Dark,
            font_size: 20,
        });
        let first = open_context(&mut inst, "shi");
        for _ in 0..7 {
            inst.key(first, KeyEvent::press(Key::Down));
        }
        let selected = inst.snapshot(first).preedit;
        assert_eq!(inst.snapshot(first).page_size, 8);
        assert_eq!(client_vertical_rows_for_output(675, 20), 6);
        assert_eq!(client_vertical_rows_for_output(900, 20), 10);
        let effects = inst.set_context_output_height(first, Some(675));
        assert_eq!(effects, vec![self_update(&inst, first)]);
        let short = inst.snapshot(first);
        assert_eq!(
            (short.page_size, short.page_index, short.selected_slot),
            (6, 1, 1)
        );
        assert_eq!(short.preedit, selected);
        assert!(inst.set_context_output_height(first, Some(675)).is_empty());
        let second = inst.create_context();
        inst.focus_in(second);
        for ch in "shi".chars() {
            inst.key(second, KeyEvent::press(Key::Character(ch)));
        }
        assert_eq!(inst.snapshot(second).page_size, 8);
    }

    #[test]
    fn paging_clamps_at_the_edges() {
        let mut inst = Instance::default();
        let id = open_context(&mut inst, "shi");
        let snap = inst.snapshot(id);
        assert_eq!(snap.candidates.len(), MAX_CANDIDATES);
        assert_eq!(snap.page_size, DEFAULT_PAGE_SIZE);
        let pages = snap.page_count();
        assert_eq!(pages, MAX_CANDIDATES / DEFAULT_PAGE_SIZE);
        assert_eq!(snap.page_candidates().len(), DEFAULT_PAGE_SIZE);
        for expected in 1..pages {
            assert!(
                !inst.page(id, true).is_empty(),
                "page {expected} should move"
            );
            assert_eq!(inst.snapshot(id).page_index, expected);
        }
        // Clamped at the last page.
        assert!(inst.page(id, true).is_empty());
        assert_eq!(inst.snapshot(id).page_index, pages - 1);
        assert_eq!(inst.snapshot(id).page_candidates().len(), DEFAULT_PAGE_SIZE);
        for _ in 0..(pages - 1) {
            assert!(!inst.page(id, false).is_empty());
        }
        assert_eq!(inst.snapshot(id).page_index, 0);
        assert!(inst.page(id, false).is_empty());
    }

    #[test]
    fn backspace_keeps_candidate_count_bounded() {
        let mut inst = Instance::new(vec![Box::new(BroadPrefixEngine)], Vec::new());
        let id = open_context(&mut inst, "ab");
        assert_eq!(inst.snapshot(id).candidates.len(), 1);
        inst.key(id, KeyEvent::press(Key::Backspace));
        let snapshot = inst.snapshot(id);
        assert_eq!(snapshot.input, "a");
        assert_eq!(snapshot.candidates.len(), MAX_CANDIDATES);
        assert_eq!(snapshot.page_count(), MAX_CANDIDATES.div_ceil(9));
    }

    #[test]
    fn snapshot_page_candidates_clamps_out_of_range_page() {
        let mut inst = Instance::new(vec![Box::new(BroadPrefixEngine)], Vec::new());
        let id = open_context(&mut inst, "a");
        let mut snapshot = inst.snapshot(id);
        snapshot.page_size = 5;
        snapshot.page_index = usize::MAX;
        assert_eq!(snapshot.page_candidates().len(), MAX_CANDIDATES % 5);
        assert_eq!(snapshot.page_candidates()[0].text, "125");
        snapshot.page_size = 0;
        assert!(snapshot.page_candidates().is_empty());
    }

    #[test]
    fn arrow_keys_move_candidate_pages_in_display_direction() {
        let mut inst = Instance::default();
        let id = open_context(&mut inst, "shi");
        assert_eq!(inst.snapshot(id).page_index, 0);
        inst.key(id, KeyEvent::press(Key::Down));
        assert_eq!(inst.snapshot(id).page_index, 1);
        assert_eq!(inst.snapshot(id).page_candidates()[0].text, "师");
        inst.key(id, KeyEvent::press(Key::Up));
        assert_eq!(inst.snapshot(id).page_index, 0);
    }

    #[test]
    fn horizontal_arrows_highlight_and_space_commits_selected_candidate() {
        let mut inst = Instance::default();
        let id = open_context(&mut inst, "shi");
        assert_eq!(inst.snapshot(id).selected_slot, 0);
        inst.key(id, KeyEvent::press(Key::Right));
        let snapshot = inst.snapshot(id);
        assert_eq!(snapshot.selected_slot, 1);
        assert_eq!(snapshot.preedit, snapshot.page_candidates()[1].text);
        let selected = snapshot.preedit;
        assert_eq!(
            inst.key(id, KeyEvent::press(Key::Space)),
            vec![
                Effect::Commit {
                    context: id,
                    text: selected,
                },
                Effect::HideUi { context: id },
            ]
        );
    }

    #[test]
    fn repeated_focus_report_preserves_candidate_highlight() {
        let mut inst = Instance::default();
        let id = open_context(&mut inst, "shi");
        inst.key(id, KeyEvent::press(Key::Right));
        let selected = inst.snapshot(id).preedit;
        assert_eq!(inst.snapshot(id).selected_slot, 1);
        assert_eq!(
            inst.focus_in(id),
            vec![Effect::Update {
                context: id,
                snapshot: inst.snapshot(id),
            }]
        );
        assert_eq!(inst.snapshot(id).preedit, selected);
        assert_eq!(inst.snapshot(id).selected_slot, 1);
    }

    #[test]
    fn vertical_arrows_cross_pages_and_digit_selects_current_page() {
        let mut inst = Instance::default();
        inst.set_vertical_sources(["pinyin".to_owned()].into());
        let id = open_context(&mut inst, "shi");
        for _ in 0..DEFAULT_PAGE_SIZE {
            inst.key(id, KeyEvent::press(Key::Down));
        }
        let snapshot = inst.snapshot(id);
        assert_eq!(snapshot.page_index, 1);
        assert_eq!(snapshot.selected_slot, 0);
        assert_eq!(snapshot.preedit, snapshot.page_candidates()[0].text);
        inst.key(id, KeyEvent::press(Key::Up));
        assert_eq!(inst.snapshot(id).page_index, 0);
        assert_eq!(inst.snapshot(id).selected_slot, DEFAULT_PAGE_SIZE - 1);
        inst.key(id, KeyEvent::press(Key::Right));
        assert_eq!(inst.snapshot(id).page_index, 1);
        assert_eq!(inst.snapshot(id).selected_slot, 0);
        let selected = inst.snapshot(id).page_candidates()[1].text.clone();
        assert_eq!(
            inst.key(id, KeyEvent::press(Key::Character('2'))),
            vec![
                Effect::Commit {
                    context: id,
                    text: selected,
                },
                Effect::HideUi { context: id },
            ]
        );
    }

    #[test]
    fn digit_selection_commits_the_slot() {
        let mut inst = Instance::default();
        let id = open_context(&mut inst, "shi");
        let effects = inst.key(id, KeyEvent::press(Key::Character('3')));
        assert_eq!(
            effects,
            vec![
                Effect::Commit {
                    context: id,
                    text: "时".into()
                },
                Effect::HideUi { context: id },
            ]
        );
        assert!(!inst.is_open(id));
        assert!(!inst
            .focus_out(id)
            .iter()
            .any(|effect| matches!(effect, Effect::Commit { .. })));
    }

    #[test]
    fn explicit_selection_promotes_candidate_for_the_same_code() {
        let learning = Arc::new(Learning::default());
        let mut inst = Instance::default();
        inst.set_learning(learning.clone());
        let id = open_context(&mut inst, "shi");
        assert_eq!(inst.snapshot(id).page_candidates()[0].text, "是");
        assert_eq!(inst.snapshot(id).page_candidates()[2].text, "时");
        inst.key(id, KeyEvent::press(Key::Character('3')));
        for character in "shi".chars() {
            inst.key(id, KeyEvent::press(Key::Character(character)));
        }
        assert_eq!(inst.snapshot(id).page_candidates()[0].text, "时");

        let mut restarted = Instance::default();
        restarted.set_learning(learning);
        let new_id = open_context(&mut restarted, "shi");
        assert_eq!(restarted.snapshot(new_id).page_candidates()[0].text, "时");
    }

    #[test]
    fn shared_word_change_refreshes_open_composition() {
        let learning = Arc::new(Learning::default());
        let mut seat = Instance::default();
        seat.set_learning(learning.clone());
        let id = open_context(&mut seat, "shi");
        assert_eq!(seat.snapshot(id).page_candidates()[0].text, "是");

        learning
            .add_user_word("pinyin", "shijie", "自造词")
            .unwrap();
        let effects = seat.refresh_learning();
        assert!(effects
            .iter()
            .any(|effect| matches!(effect, Effect::Update { context, .. } if *context == id)));
        assert_eq!(seat.snapshot(id).page_candidates()[0].text, "自造词");

        learning.remove_user_word("pinyin", "shijie", "自造词");
        seat.refresh_learning();
        assert_eq!(seat.snapshot(id).page_candidates()[0].text, "是");
    }

    #[test]
    fn external_selection_refreshes_before_the_next_commit() {
        let learning = Arc::new(Learning::default());
        let mut client = Instance::default();
        client.set_learning(learning.clone());
        let id = open_context(&mut client, "shi");
        assert_eq!(client.snapshot(id).preedit, "是");
        learning.record("pinyin", "shi", "时");
        assert!(!client.refresh_learning_if_changed().is_empty());
        assert!(client.refresh_learning_if_changed().is_empty());
        let effects = client.key(id, KeyEvent::press(Key::Space));
        assert!(effects
            .iter()
            .any(|effect| matches!(effect, Effect::Commit { text, .. } if text == "时")));
    }

    #[test]
    fn digit_selection_cannot_choose_a_hidden_candidate() {
        let mut inst = Instance::new(
            vec![Box::new(PinyinEngine::new(5, 16)), Box::new(DirectEngine)],
            default_hotkeys(),
        );
        let id = open_context(&mut inst, "shi");
        assert_eq!(inst.snapshot(id).page_candidates().len(), 5);
        assert!(inst
            .key(id, KeyEvent::press(Key::Character('9')))
            .is_empty());
        assert!(inst.is_open(id));
        assert_eq!(inst.snapshot(id).page_index, 0);

        inst.page(id, true);
        let selected = inst.snapshot(id).page_candidates()[0].text.clone();
        assert_eq!(
            inst.key(id, KeyEvent::press(Key::Character('1'))),
            vec![
                Effect::Commit {
                    context: id,
                    text: selected,
                },
                Effect::HideUi { context: id },
            ]
        );

        for c in ['s', 'h', 'i'] {
            inst.key(id, KeyEvent::press(Key::Character(c)));
        }
        while !inst.page(id, true).is_empty() {}
        let last = inst.snapshot(id);
        assert!(last.page_candidates().len() < last.page_size);
        let hidden = last.page_candidates().len() + 1;
        let key = char::from_digit(hidden as u32, 10).unwrap();
        assert!(inst
            .key(id, KeyEvent::press(Key::Character(key)))
            .is_empty());
        assert!(inst.is_open(id));
    }

    #[test]
    fn backspace_corrects_composition_and_space_selects() {
        let mut inst = Instance::default();
        let id = open_context(&mut inst, "shi");
        assert!(matches!(
            inst.key(
                id,
                KeyEvent::press_with_mods(Key::Backspace, modifiers::CTRL)
            )
            .as_slice(),
            [Effect::ForwardKey { .. }]
        ));
        assert_eq!(inst.contexts[&id].input, "shi");
        let effects = inst.key(id, KeyEvent::press(Key::Backspace));
        assert!(matches!(effects.as_slice(), [Effect::Update { .. }]));
        assert_eq!(inst.snapshot(id).preedit, "上");
        // After removing the final letter, the remaining prefix is "sh".
        assert_eq!(inst.contexts[&id].input, "sh");
        let first = inst.snapshot(id).page_candidates()[0].text.clone();
        let effects = inst.key(id, KeyEvent::press(Key::Space));
        assert_eq!(
            effects.first(),
            Some(&Effect::Commit {
                context: id,
                text: first
            })
        );
        assert!(!inst.is_open(id));
        assert!(matches!(
            inst.key(id, KeyEvent::press(Key::Backspace)).as_slice(),
            [Effect::ForwardKey { .. }]
        ));
    }

    #[test]
    fn zero_key_does_not_underflow_during_composition() {
        let mut inst = Instance::default();
        let id = open_context(&mut inst, "shi");
        assert!(matches!(
            inst.key(id, KeyEvent::press(Key::Character('0')))
                .as_slice(),
            [Effect::ForwardKey { .. }]
        ));
        assert!(inst.is_open(id));
    }

    #[test]
    fn set_cursor_rect_updates_the_snapshot() {
        let mut inst = Instance::default();
        let id = open_context(&mut inst, "shi");
        let rect = CursorRect {
            x: 12,
            y: 100,
            width: 10,
            height: 20,
        };
        let effects = inst.set_cursor_rect(id, rect);
        assert!(!effects.is_empty());
        assert_eq!(inst.snapshot(id).cursor_rect, rect);
        assert!(inst.set_cursor_rect(id, rect).is_empty());
    }
}
