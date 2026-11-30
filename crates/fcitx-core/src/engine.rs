//! Engines are pure ranking functions: the candidate list depends only
//! on the input string, never on history or client identity. Engines
//! perform no I/O, which keeps the core deterministic and unit-testable.
//!
//! ## Vendored data
//! `dictionary.txt` is derived from the vendored `ibus-table` data files
//! under `dict/`. `dict/PROVENANCE.md` records the source package,
//! copyright holders, license, checksums, and deterministic import
//! command. The derivation strips tone digits from the code column,
//! keeps the highest weight per text, and sorts lexicographically so
//! lookups binary-search the table. Default punctuation replacement
//! is implemented below.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

/// A candidate entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// Text to insert when the candidate is selected.
    pub text: String,
    /// Display label (e.g. `1`..`9`). Assigned by the core, not the engine.
    pub label: Option<String>,
}

impl Candidate {
    pub fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            label: None,
        }
    }
}

/// A conversion engine. The dictionary is resident in the process, so
/// `candidates` performs no I/O; returned candidates are bounded.
pub trait Engine: Send {
    /// Stable identifier exposed to clients and configuration.
    fn id(&self) -> &str;

    /// Candidates for `input`, highest-ranked first. Empty input yields
    /// no candidates.
    fn candidates(&self, input: &str) -> Vec<Candidate>;

    /// Candidates shown per page.
    fn page_size(&self) -> usize;

    /// Maximum accepted composition length in characters.
    fn max_input_chars(&self) -> usize {
        16
    }
}

/// The shipped Pinyin engine. It binary-searches the embedded dictionary
/// for the lexicographic range covered by the typed prefix. Exact-code
/// entries rank first, then the remaining matches by weight.
#[derive(Debug)]
pub struct PinyinEngine {
    page: usize,
    max_chars: usize,
}

impl Default for PinyinEngine {
    /// Shipped configuration: 9 candidates per page, 16 characters max.
    fn default() -> Self {
        Self {
            page: 9,
            max_chars: 16,
        }
    }
}

impl PinyinEngine {
    /// Construct an engine after the caller validates configuration bounds.
    pub fn new(page: usize, max_chars: usize) -> Self {
        assert!(page > 0 && max_chars > 0);
        dictionary();
        pinyin_shortcuts();
        Self { page, max_chars }
    }

    /// Embedded dictionary entry count.
    pub fn entry_count() -> usize {
        dictionary().len()
    }
}

impl Engine for PinyinEngine {
    fn id(&self) -> &str {
        "pinyin"
    }

    fn candidates(&self, input: &str) -> Vec<Candidate> {
        if input.is_empty() || input.chars().count() > self.max_chars {
            return Vec::new();
        }
        let table = dictionary();
        let candidates = pinyin_matches(table, input);
        with_shortcuts(table, pinyin_shortcuts(), input, candidates)
    }

    fn page_size(&self) -> usize {
        self.page
    }

    fn max_input_chars(&self) -> usize {
        self.max_chars
    }
}

/// Pinyin input backed by the Apache-2.0 AOSP PinyinIME dictionary.
/// This is an independent Rust converter, not Google's proprietary
/// desktop input method or its Android runtime.
#[derive(Debug, Clone, Copy)]
pub struct AospPinyinEngine;

impl AospPinyinEngine {
    /// Load the separately licensed dictionary before serving key events.
    pub fn initialize(raw: &str) -> Result<(), String> {
        if AOSP_DICTIONARY.get().is_some() {
            return Ok(());
        }
        let entries = load(raw);
        if entries.len() < 1000 {
            return Err("AOSP Pinyin dictionary is empty or incomplete".into());
        }
        let _ = AOSP_SHORTCUTS.set(build_shortcuts(&entries));
        let _ = AOSP_DICTIONARY.set(entries);
        Ok(())
    }

    pub fn is_initialized() -> bool {
        AOSP_DICTIONARY.get().is_some()
    }

    pub fn new() -> Self {
        assert!(
            Self::is_initialized(),
            "AOSP dictionary must be loaded first"
        );
        Self
    }
}

impl Default for AospPinyinEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl Engine for AospPinyinEngine {
    fn id(&self) -> &str {
        "aosp-pinyin"
    }

    fn candidates(&self, input: &str) -> Vec<Candidate> {
        if input.is_empty() || input.chars().count() > self.max_input_chars() {
            Vec::new()
        } else {
            let table = aosp_dictionary();
            let candidates = pinyin_matches(table, input);
            with_shortcuts(table, aosp_shortcuts(), input, candidates)
        }
    }

    fn page_size(&self) -> usize {
        crate::DEFAULT_PAGE_SIZE
    }
}

/// Wubi 86 table input from the Fcitx5 table-extra Wubi table.
#[derive(Debug, Clone, Copy)]
pub struct WubiEngine;

impl WubiEngine {
    /// Load Wubi table data as a separate runtime file.
    pub fn initialize(raw: &str) -> Result<(), String> {
        if WUBI_DICTIONARY.get().is_some() {
            return Ok(());
        }
        let entries = load(raw);
        if entries.len() < 1000 {
            return Err("Wubi dictionary is empty or incomplete".into());
        }
        let _ = WUBI_DICTIONARY.set(entries);
        Ok(())
    }

    pub fn is_initialized() -> bool {
        WUBI_DICTIONARY.get().is_some()
    }

    pub fn new() -> Self {
        assert!(
            Self::is_initialized(),
            "Wubi dictionary must be loaded first"
        );
        Self
    }
}

impl Default for WubiEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl Engine for WubiEngine {
    fn id(&self) -> &str {
        "wubi"
    }

    fn candidates(&self, input: &str) -> Vec<Candidate> {
        if input.is_empty() || input.chars().count() > self.max_input_chars() {
            Vec::new()
        } else {
            rank_matches(wubi_dictionary(), input)
        }
    }

    fn page_size(&self) -> usize {
        crate::DEFAULT_PAGE_SIZE
    }

    fn max_input_chars(&self) -> usize {
        4
    }
}

/// The direct engine: no transformation, keys pass through to the client.
/// It exists so multi-engine switching is observable and so a user can
/// disable Pinyin without reconfiguring the daemon.
#[derive(Debug, Clone, Copy)]
pub struct DirectEngine;

impl Engine for DirectEngine {
    fn id(&self) -> &str {
        "direct"
    }
    fn candidates(&self, input: &str) -> Vec<Candidate> {
        if input.is_empty() {
            Vec::new()
        } else {
            vec![Candidate::plain(input)]
        }
    }
    fn page_size(&self) -> usize {
        1
    }
}

/// A dictionary row: one (pinyin, text, weight) triple.
struct Entry {
    pinyin: String,
    text: String,
    weight: u64,
}

/// The embedded, sorted dictionary. Sorted lexicographically by pinyin
/// (with weight descending inside each equal-pinyin group), which is
/// what makes the runtime lookup a binary search.
static DICTIONARY: OnceLock<Vec<Entry>> = OnceLock::new();
static AOSP_DICTIONARY: OnceLock<Vec<Entry>> = OnceLock::new();
static WUBI_DICTIONARY: OnceLock<Vec<Entry>> = OnceLock::new();
static PINYIN_SHORTCUTS: OnceLock<ShortcutIndex> = OnceLock::new();
static AOSP_SHORTCUTS: OnceLock<ShortcutIndex> = OnceLock::new();

struct ShortcutIndex {
    entries: Vec<Shortcut>,
    four_character_phrases: Vec<LongPhrase>,
}

struct LongPhrase {
    entry_index: u32,
    syllable_lengths: [u8; 4],
}

struct Shortcut {
    code: [u8; 16],
    code_len: u8,
    entry_index: u32,
}

impl Shortcut {
    fn new(code: &str, entry_index: usize) -> Option<Self> {
        let mut bytes = [0; 16];
        if code.len() > bytes.len() || !code.is_ascii() {
            return None;
        }
        bytes[..code.len()].copy_from_slice(code.as_bytes());
        Some(Self {
            code: bytes,
            code_len: code.len() as u8,
            entry_index: entry_index as u32,
        })
    }

    fn code(&self) -> &str {
        std::str::from_utf8(&self.code[..self.code_len as usize])
            .expect("shortcut codes contain ASCII letters")
    }
}

/// Exclusive upper bound for a prefix range: every code starting with
/// `prefix` compares less than `suffix(prefix)`.
fn suffix(prefix: &str) -> String {
    prefix.to_lowercase() + "\u{10FFFF}"
}

fn dictionary() -> &'static [Entry] {
    DICTIONARY.get_or_init(|| load(include_str!("dictionary.txt")))
}

fn aosp_dictionary() -> &'static [Entry] {
    AOSP_DICTIONARY
        .get()
        .expect("AOSP dictionary was initialized")
}

fn wubi_dictionary() -> &'static [Entry] {
    WUBI_DICTIONARY
        .get()
        .expect("Wubi dictionary was initialized")
}

fn pinyin_shortcuts() -> &'static ShortcutIndex {
    PINYIN_SHORTCUTS.get_or_init(|| build_shortcuts(dictionary()))
}

fn aosp_shortcuts() -> &'static ShortcutIndex {
    AOSP_SHORTCUTS
        .get()
        .expect("AOSP shortcut index was initialized")
}

/// Phrase codes in the bundled table are concatenations of character
/// readings. Use that invariant to index initial-letter spellings once,
/// before serving key events. For two- and three-character phrases,
/// also index the mixed full/initial spellings.
fn build_shortcuts(table: &[Entry]) -> ShortcutIndex {
    let mut readings: HashMap<char, &str> = HashMap::new();
    for entry in table {
        let mut text = entry.text.chars();
        if let (Some(character), None) = (text.next(), text.next()) {
            readings.entry(character).or_insert(&entry.pinyin);
        }
    }
    let mut shortcuts = Vec::new();
    let mut four_character_phrases = Vec::new();
    for (entry_index, entry) in table.iter().enumerate() {
        let characters: Vec<_> = entry.text.chars().collect();
        if !(2..=4).contains(&characters.len()) {
            continue;
        }
        let Some(syllables) = characters
            .iter()
            .map(|character| readings.get(character).copied())
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        if syllables.concat() != entry.pinyin {
            continue;
        }
        if syllables.len() == 4 {
            four_character_phrases.push(LongPhrase {
                entry_index: entry_index as u32,
                syllable_lengths: std::array::from_fn(|index| syllables[index].len() as u8),
            });
        }
        let initials: String = syllables
            .iter()
            .filter_map(|syllable| syllable.chars().next())
            .collect();
        if initials != entry.pinyin {
            if let Some(shortcut) = Shortcut::new(&initials, entry_index) {
                shortcuts.push(shortcut);
            }
        }
        if syllables.len() <= 3 {
            for full_mask in 1..(1 << syllables.len()) - 1 {
                let code = syllables
                    .iter()
                    .enumerate()
                    .map(|(position, syllable)| {
                        if full_mask & (1 << position) == 0 {
                            &syllable[..1]
                        } else {
                            *syllable
                        }
                    })
                    .collect::<String>();
                if let Some(shortcut) = Shortcut::new(&code, entry_index) {
                    shortcuts.push(shortcut);
                }
            }
        }
    }
    shortcuts.sort_unstable_by(|a, b| {
        a.code()
            .cmp(b.code())
            .then_with(|| {
                table[b.entry_index as usize]
                    .weight
                    .cmp(&table[a.entry_index as usize].weight)
            })
            .then_with(|| {
                table[a.entry_index as usize]
                    .text
                    .cmp(&table[b.entry_index as usize].text)
            })
    });
    shortcuts.dedup_by(|a, b| a.code() == b.code() && a.entry_index == b.entry_index);
    ShortcutIndex {
        entries: shortcuts,
        four_character_phrases,
    }
}

fn four_character_spelling_matches(code: &str, lengths: [u8; 4], input: &str) -> bool {
    fn matches_next(
        code: &str,
        lengths: [u8; 4],
        input: &str,
        syllable: usize,
        offset: usize,
    ) -> bool {
        if input.is_empty() {
            return true;
        }
        if syllable == lengths.len() {
            return false;
        }
        let end = offset + lengths[syllable] as usize;
        let full = &code[offset..end];
        for spelling in [full, &full[..1]] {
            if spelling.starts_with(input)
                || (input.starts_with(spelling)
                    && matches_next(code, lengths, &input[spelling.len()..], syllable + 1, end))
            {
                return true;
            }
        }
        false
    }
    matches_next(code, lengths, input, 0, 0)
}

fn with_shortcuts(
    table: &[Entry],
    index: &ShortcutIndex,
    input: &str,
    candidates: Vec<Candidate>,
) -> Vec<Candidate> {
    if input.len() < 2 || !input.is_ascii() || input.contains('\'') {
        return candidates;
    }
    let lower = input.to_ascii_lowercase();
    let dictionary_start = table.partition_point(|entry| entry.pinyin < lower);
    if table
        .get(dictionary_start)
        .is_some_and(|entry| entry.pinyin == lower)
    {
        return candidates;
    }
    let bound = suffix(&lower);
    let shortcuts = &index.entries;
    let start = shortcuts.partition_point(|entry| entry.code() < lower.as_str());
    let end = shortcuts.partition_point(|entry| entry.code() <= bound.as_str());
    let mut matching: Vec<_> = shortcuts[start..end].iter().collect();
    let rank = |a: &&Shortcut, b: &&Shortcut| {
        (b.code() == lower)
            .cmp(&(a.code() == lower))
            .then_with(|| {
                table[b.entry_index as usize]
                    .weight
                    .cmp(&table[a.entry_index as usize].weight)
            })
            .then_with(|| {
                table[a.entry_index as usize]
                    .text
                    .cmp(&table[b.entry_index as usize].text)
            })
    };
    // One phrase can have at most seven indexed spellings. Keep enough
    // ranked entries to fill the visible budget after duplicate removal.
    let rank_budget = crate::MAX_CANDIDATES * 7;
    if matching.len() > rank_budget {
        matching.select_nth_unstable_by(rank_budget, rank);
        matching.truncate(rank_budget);
    }
    matching.sort_unstable_by(rank);
    let mut long_matches = Vec::new();
    if lower.len() >= 5 {
        for phrase in &index.four_character_phrases {
            let entry = &table[phrase.entry_index as usize];
            if entry.pinyin.as_bytes().first() == lower.as_bytes().first()
                && four_character_spelling_matches(&entry.pinyin, phrase.syllable_lengths, &lower)
            {
                long_matches.push(entry);
            }
        }
        long_matches
            .sort_unstable_by(|a, b| b.weight.cmp(&a.weight).then_with(|| a.text.cmp(&b.text)));
    }
    if matching.is_empty() && long_matches.is_empty() {
        return candidates;
    }
    let preserve = candidates.len().min(crate::DEFAULT_PAGE_SIZE);
    let mut result = Vec::with_capacity(crate::MAX_CANDIDATES);
    let mut seen = HashSet::new();
    for candidate in candidates.iter().take(preserve) {
        seen.insert(candidate.text.clone());
        result.push(candidate.clone());
    }
    for entry in long_matches {
        if seen.insert(entry.text.clone()) {
            result.push(Candidate::plain(&entry.text));
            if result.len() == crate::MAX_CANDIDATES {
                return result;
            }
        }
    }
    for shortcut in matching {
        let text = &table[shortcut.entry_index as usize].text;
        if seen.insert(text.clone()) {
            result.push(Candidate::plain(text));
            if result.len() == crate::MAX_CANDIDATES {
                return result;
            }
        }
    }
    for candidate in candidates.into_iter().skip(preserve) {
        if seen.insert(candidate.text.clone()) {
            result.push(candidate);
            if result.len() == crate::MAX_CANDIDATES {
                break;
            }
        }
    }
    result
}

fn rank_matches(table: &[Entry], input: &str) -> Vec<Candidate> {
    let lower = input.to_lowercase();
    let bound = suffix(&lower);
    let start = table.partition_point(|e| e.pinyin < lower);
    let end = table.partition_point(|e| e.pinyin.as_str() <= bound.as_str());
    let mut matches: Vec<&Entry> = table[start..end].iter().collect();
    let rank = |a: &&Entry, b: &&Entry| {
        (b.pinyin == lower)
            .cmp(&(a.pinyin == lower))
            .then_with(|| b.weight.cmp(&a.weight))
            .then_with(|| a.pinyin.len().cmp(&b.pinyin.len()))
            .then_with(|| a.text.cmp(&b.text))
            .then_with(|| a.pinyin.cmp(&b.pinyin))
    };
    if matches.len() > crate::MAX_CANDIDATES {
        matches.select_nth_unstable_by(crate::MAX_CANDIDATES, rank);
        matches.truncate(crate::MAX_CANDIDATES);
    }
    matches.sort_unstable_by(rank);
    matches
        .iter()
        .map(|e| Candidate::plain(e.text.clone()))
        .collect()
}

/// An apostrophe fixes a syllable boundary, so `xi'an` must not be
/// looked up as the single syllable `xian`. Keep the search bounded at
/// every boundary; this is also used while the final syllable is partial.
fn pinyin_matches(table: &[Entry], input: &str) -> Vec<Candidate> {
    if !input.contains('\'') {
        return rank_matches(table, input);
    }
    if input.starts_with('\'') || input.contains("''") {
        return Vec::new();
    }
    if let Some(prefix) = input.strip_suffix('\'') {
        return pinyin_matches(table, prefix);
    }
    let parts: Vec<_> = input.split('\'').collect();
    if parts.first().is_none_or(|part| part.is_empty())
        || parts[..parts.len() - 1].iter().any(|part| part.is_empty())
    {
        return Vec::new();
    }
    let collapsed: String = parts.concat();
    let bound = suffix(&collapsed);
    let start = table.partition_point(|entry| entry.pinyin < collapsed);
    let end = table.partition_point(|entry| entry.pinyin.as_str() <= bound.as_str());
    let mut dictionary_phrases: Vec<_> = table[start..end]
        .iter()
        .filter(|entry| entry.text.chars().count() == parts.len())
        .collect();
    dictionary_phrases.sort_unstable_by(|a, b| {
        (b.pinyin == collapsed)
            .cmp(&(a.pinyin == collapsed))
            .then_with(|| b.weight.cmp(&a.weight))
            .then_with(|| a.text.cmp(&b.text))
    });
    let mut result: Vec<Candidate> = dictionary_phrases
        .into_iter()
        .take(crate::MAX_CANDIDATES)
        .map(|entry| Candidate::plain(&entry.text))
        .collect();
    let mut seen: HashSet<String> = result
        .iter()
        .map(|candidate| candidate.text.clone())
        .collect();
    if result.len() == crate::MAX_CANDIDATES {
        return result;
    }
    let mut phrases = vec![(String::new(), 0usize)];
    for (index, part) in parts.iter().enumerate() {
        if part.is_empty() {
            break;
        }
        let last = index + 1 == parts.len();
        let segment = if last {
            rank_matches(table, part)
        } else {
            let code = part.to_ascii_lowercase();
            let start = table.partition_point(|entry| entry.pinyin < code);
            table[start..]
                .iter()
                .take_while(|entry| entry.pinyin == code)
                .take(16)
                .map(|entry| Candidate::plain(&entry.text))
                .collect()
        };
        if segment.is_empty() {
            return Vec::new();
        }
        let mut expanded: Vec<_> = phrases
            .iter()
            .flat_map(|(prefix, score)| {
                segment
                    .iter()
                    .take(16)
                    .enumerate()
                    .map(move |(rank, candidate)| {
                        (format!("{prefix}{}", candidate.text), score + rank)
                    })
            })
            .collect();
        expanded.sort_by_key(|(_, score)| *score);
        expanded.truncate(crate::MAX_CANDIDATES);
        phrases = expanded;
    }
    for (text, _) in phrases {
        if seen.insert(text.clone()) {
            result.push(Candidate::plain(text));
            if result.len() == crate::MAX_CANDIDATES {
                break;
            }
        }
    }
    result
}

fn load(raw: &str) -> Vec<Entry> {
    let mut entries: Vec<Entry> = Vec::new();
    for line in raw.lines() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() < 3 {
            continue;
        }
        let Ok(weight) = cols[2].parse::<u64>() else {
            continue;
        };
        entries.push(Entry {
            pinyin: cols[1].to_lowercase(),
            text: cols[0].to_string(),
            weight,
        });
    }
    entries.sort_by(|a, b| {
        a.pinyin
            .cmp(&b.pinyin)
            .then_with(|| b.weight.cmp(&a.weight))
            .then_with(|| a.text.cmp(&b.text))
    });
    entries
}

/// Keys with a defined Simplified Chinese punctuation form.
pub fn is_punctuation_key(character: char) -> bool {
    matches!(
        character,
        ',' | '.'
            | '?'
            | '!'
            | ':'
            | ';'
            | '<'
            | '>'
            | '\\'
            | '$'
            | '^'
            | '*'
            | '_'
            | '('
            | ')'
            | '\''
            | '"'
    )
}

/// Stateless part of the Simplified Chinese punctuation map. Quote pairs
/// are handled by the context state in `Instance::punct`.
pub fn punctuation(ascii: &str) -> String {
    match ascii {
        "," => "，".to_string(),
        "." => "。".to_string(),
        "?" => "？".to_string(),
        "!" => "！".to_string(),
        ":" => "：".to_string(),
        ";" => "；".to_string(),
        "<" => "《".to_string(),
        ">" => "》".to_string(),
        "\\" => "、".to_string(),
        "$" => "￥".to_string(),
        "^" => "……".to_string(),
        "*" => "×".to_string(),
        "_" => "——".to_string(),
        "(" => "（".to_string(),
        ")" => "）".to_string(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dictionary_is_sorted() {
        let table = dictionary();
        let codes: Vec<&str> = table.iter().map(|e| e.pinyin.as_str()).collect();
        assert_eq!(codes, {
            let mut sorted = codes.clone();
            sorted.sort();
            sorted
        });
    }

    #[test]
    fn shi_resolves_to_the_expected_top_candidate() {
        let engine = PinyinEngine::default();
        let snapshot = engine.candidates("shi");
        assert_eq!(snapshot.first().map(|c| c.text.as_str()), Some("是"));
    }

    #[test]
    fn shijie_resolves_to_the_expected_top_candidate() {
        let engine = PinyinEngine::default();
        let snapshot = engine.candidates("shijie");
        assert_eq!(snapshot.first().map(|c| c.text.as_str()), Some("世界"));
    }

    #[test]
    fn aosp_pinyin_ranks_common_words() {
        AospPinyinEngine::initialize(include_str!("dictionary-aosp.txt")).unwrap();
        let engine = AospPinyinEngine;
        assert_eq!(engine.candidates("shi")[0].text, "是");
        assert_eq!(engine.candidates("nihao")[0].text, "你好");
        assert_eq!(engine.candidates("xi'an")[0].text, "西安");
        assert!(engine
            .candidates("zg")
            .iter()
            .any(|candidate| candidate.text == "中国"));
        assert!(engine
            .candidates("beijingdx")
            .iter()
            .any(|candidate| candidate.text == "北京大学"));
    }

    #[test]
    fn wubi_uses_table_codes() {
        WubiEngine::initialize(include_str!("dictionary-wubi.txt")).unwrap();
        let engine = WubiEngine;
        assert_eq!(engine.candidates("a")[0].text, "工");
        assert_eq!(engine.candidates("wq")[0].text, "你");
        assert!(engine.candidates("abcde").is_empty());
    }

    #[test]
    fn prefix_ranks_all_matching_codes_before_truncation() {
        let engine = PinyinEngine::default();
        let candidates = engine.candidates("sh");
        assert_eq!(candidates.len(), crate::MAX_CANDIDATES);
        assert_eq!(candidates.first().map(|c| c.text.as_str()), Some("上"));
    }

    #[test]
    fn bounded_dictionary_lookup_matches_complete_sort() {
        let table = dictionary();
        for prefix in ["s", "sh", "shi", "x", "xi", "zh"] {
            let mut all: Vec<_> = table
                .iter()
                .filter(|entry| entry.pinyin.starts_with(prefix))
                .collect();
            all.sort_unstable_by(|a, b| {
                (b.pinyin == prefix)
                    .cmp(&(a.pinyin == prefix))
                    .then_with(|| b.weight.cmp(&a.weight))
                    .then_with(|| a.pinyin.len().cmp(&b.pinyin.len()))
                    .then_with(|| a.text.cmp(&b.text))
                    .then_with(|| a.pinyin.cmp(&b.pinyin))
            });
            let expected: Vec<_> = all
                .into_iter()
                .take(crate::MAX_CANDIDATES)
                .map(|entry| Candidate::plain(&entry.text))
                .collect();
            assert_eq!(rank_matches(table, prefix), expected, "prefix {prefix}");
        }
    }

    #[test]
    fn empty_input_yields_no_candidates() {
        let engine = PinyinEngine::default();
        assert!(engine.candidates("").is_empty());
    }

    #[test]
    fn punctuation_replaces_defaults() {
        assert_eq!(punctuation(","), "，");
        assert_eq!(punctuation("."), "。");
        for (ascii, chinese) in [
            ("?", "？"),
            ("!", "！"),
            (":", "："),
            (";", "；"),
            ("<", "《"),
            (">", "》"),
            ("\\", "、"),
            ("$", "￥"),
            ("^", "……"),
            ("*", "×"),
            ("_", "——"),
            ("(", "（"),
            (")", "）"),
        ] {
            assert_eq!(punctuation(ascii), chinese);
            assert!(is_punctuation_key(ascii.chars().next().unwrap()));
        }
        assert_eq!(punctuation("a"), "a");
    }

    #[test]
    fn apostrophe_separates_pinyin_syllables() {
        let engine = PinyinEngine::default();
        let separated = engine.candidates("xi'an");
        assert_eq!(separated[0].text, "西安");
        assert!(!separated.iter().any(|candidate| candidate.text == "先"));
        assert_eq!(engine.candidates("xian")[0].text, "先");
        assert_eq!(engine.candidates("xi'"), engine.candidates("xi"));
        assert!(engine.candidates("xi''an").is_empty());
        assert!(engine.candidates("xi''").is_empty());
    }

    #[test]
    fn initials_and_mixed_pinyin_find_existing_phrases() {
        let engine = PinyinEngine::default();
        for spelling in ["zg", "zguo", "zhongg"] {
            assert!(
                engine
                    .candidates(spelling)
                    .iter()
                    .any(|candidate| candidate.text == "中国"),
                "missing 中国 for {spelling}"
            );
        }
        assert_eq!(engine.candidates("zg")[0].text, "中国");
        for spelling in ["zgr", "zguoren", "zhonggr"] {
            assert!(
                engine
                    .candidates(spelling)
                    .iter()
                    .any(|candidate| candidate.text == "中国人"),
                "missing 中国人 for {spelling}"
            );
        }
        for spelling in ["beijingdx", "beijingdxue", "bjdaxue"] {
            assert!(
                engine
                    .candidates(spelling)
                    .iter()
                    .any(|candidate| candidate.text == "北京大学"),
                "missing 北京大学 for {spelling}"
            );
        }
        assert_eq!(engine.candidates("beijingdx")[0].text, "北京大学");
        assert_eq!(engine.candidates("shi")[0].text, "是");
    }
}
