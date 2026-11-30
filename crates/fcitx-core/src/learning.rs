//! In-memory selection history. Persistence belongs to the daemon.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Mutex;

use crate::Candidate;

pub const MAX_LEARNED_ENTRIES: usize = 10_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LearnedEntry {
    pub engine: String,
    pub code: String,
    pub text: String,
    pub selections: u32,
    pub user_word: bool,
}

#[derive(Default, Clone, Copy)]
struct EntryData {
    selections: u32,
    user_word: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Key {
    engine: String,
    code: String,
    text: String,
}

#[derive(Default)]
struct State {
    entries: BTreeMap<Key, EntryData>,
    revision: u64,
}

#[derive(Default)]
pub struct Learning {
    state: Mutex<State>,
}

impl Learning {
    pub fn revision(&self) -> u64 {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .revision
    }

    pub fn from_entries(entries: Vec<LearnedEntry>) -> Self {
        let mut state = State::default();
        for entry in entries.into_iter().take(MAX_LEARNED_ENTRIES) {
            if entry.selections == 0 && !entry.user_word {
                continue;
            }
            state.entries.insert(
                Key {
                    engine: entry.engine,
                    code: entry.code,
                    text: entry.text,
                },
                EntryData {
                    selections: entry.selections,
                    user_word: entry.user_word,
                },
            );
        }
        Self {
            state: Mutex::new(state),
        }
    }

    /// Bumps an explicitly selected candidate. Automatic focus
    /// commits do not train the ranking.
    pub fn record(&self, engine: &str, code: &str, text: &str) {
        let code = normalized_code(engine, code);
        if validate_word(engine, &code, text).is_err() {
            return;
        }
        let key = Key {
            engine: engine.to_owned(),
            code,
            text: text.to_owned(),
        };
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if !state.entries.contains_key(&key) && state.entries.len() == MAX_LEARNED_ENTRIES {
            if let Some(victim) = state
                .entries
                .iter()
                .filter(|(_, data)| !data.user_word)
                .min_by_key(|(key, data)| (data.selections, *key))
                .map(|(key, _)| key.clone())
            {
                state.entries.remove(&victim);
            } else {
                return;
            }
        }
        let data = state.entries.entry(key).or_default();
        data.selections = data.selections.saturating_add(1);
        state.revision = state.revision.saturating_add(1);
    }

    pub fn add_user_word(&self, engine: &str, code: &str, text: &str) -> Result<bool, String> {
        validate_word(engine, code, text)?;
        let key = Key {
            engine: engine.into(),
            code: code.into(),
            text: text.into(),
        };
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if state.entries.get(&key).is_some_and(|data| data.user_word) {
            return Ok(false);
        }
        if !state.entries.contains_key(&key) && state.entries.len() == MAX_LEARNED_ENTRIES {
            let Some(victim) = state
                .entries
                .iter()
                .filter(|(_, data)| !data.user_word)
                .min_by_key(|(key, data)| (data.selections, *key))
                .map(|(key, _)| key.clone())
            else {
                return Err("user word limit reached".into());
            };
            state.entries.remove(&victim);
        }
        let data = state.entries.entry(key).or_default();
        data.user_word = true;
        data.selections = data.selections.max(1);
        state.revision = state.revision.saturating_add(1);
        Ok(true)
    }

    pub fn remove_user_word(&self, engine: &str, code: &str, text: &str) -> bool {
        let key = Key {
            engine: engine.into(),
            code: code.into(),
            text: text.into(),
        };
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if !state.entries.get(&key).is_some_and(|data| data.user_word) {
            return false;
        }
        state.entries.remove(&key);
        state.revision = state.revision.saturating_add(1);
        true
    }

    pub fn user_words(&self) -> Vec<LearnedEntry> {
        let state = self
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        state
            .entries
            .iter()
            .filter(|(_, data)| data.user_word)
            .map(|(key, data)| LearnedEntry {
                engine: key.engine.clone(),
                code: key.code.clone(),
                text: key.text.clone(),
                selections: data.selections,
                user_word: true,
            })
            .collect()
    }

    /// Forget candidate selection counts while retaining custom words.
    pub fn clear_rankings(&self) -> bool {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let changed = state
            .entries
            .values()
            .any(|data| !data.user_word || data.selections != 1);
        if changed {
            state.entries.retain(|_, data| {
                if data.user_word {
                    data.selections = 1;
                    true
                } else {
                    false
                }
            });
            state.revision = state.revision.saturating_add(1);
        }
        changed
    }

    /// Promotes previously selected words for this exact source and code.
    /// A stable sort preserves dictionary order when counts tie.
    pub fn rank(&self, engine: &str, code: &str, candidates: &mut Vec<Candidate>) {
        self.rank_with_limit(engine, code, candidates, usize::MAX);
    }

    /// Ranks only the visible candidate budget without sorting every
    /// matching user word when the dictionary is near capacity.
    pub fn rank_with_limit(
        &self,
        engine: &str,
        code: &str,
        candidates: &mut Vec<Candidate>,
        limit: usize,
    ) {
        if code.is_empty() || engine == "direct" {
            return;
        }
        let state = self
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let code = normalized_code(engine, code);
        let mut scores: HashMap<String, (u32, bool)> = HashMap::new();
        let mut present: HashSet<String> = candidates
            .iter()
            .map(|candidate| candidate.text.clone())
            .collect();
        let lower = Key {
            engine: engine.into(),
            code: code.clone(),
            text: String::new(),
        };
        let upper = Key {
            engine: engine.into(),
            code: format!("{code}\u{10ffff}"),
            text: String::new(),
        };
        for (key, data) in state.entries.range(lower..upper) {
            if key.code == code && present.contains(&key.text) {
                scores.insert(key.text.clone(), (data.selections, data.user_word));
            }
            if data.user_word && key.code.starts_with(&code) {
                let score = scores.entry(key.text.clone()).or_default();
                *score = (*score).max((data.selections, true));
                if present.insert(key.text.clone()) {
                    candidates.push(Candidate::plain(key.text.clone()));
                }
            }
        }
        if candidates.len() <= limit {
            candidates.sort_by_key(|candidate| {
                std::cmp::Reverse(scores.get(&candidate.text).copied().unwrap_or_default())
            });
            return;
        }
        let mut ranked: Vec<_> = candidates
            .drain(..)
            .enumerate()
            .map(|(index, candidate)| {
                let score =
                    std::cmp::Reverse(scores.get(&candidate.text).copied().unwrap_or_default());
                (score, index, candidate)
            })
            .collect();
        ranked.select_nth_unstable_by(limit, |left, right| {
            (left.0, left.1).cmp(&(right.0, right.1))
        });
        ranked.truncate(limit);
        ranked.sort_unstable_by_key(|item| (item.0, item.1));
        candidates.extend(ranked.into_iter().map(|(_, _, candidate)| candidate));
    }

    /// Clones a deterministic snapshot only when selection history changed.
    pub fn snapshot_since(&self, revision: u64) -> Option<(u64, Vec<LearnedEntry>)> {
        let state = self
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if state.revision == revision {
            return None;
        }
        let entries = state
            .entries
            .iter()
            .map(|(key, data)| LearnedEntry {
                engine: key.engine.clone(),
                code: key.code.clone(),
                text: key.text.clone(),
                selections: data.selections,
                user_word: data.user_word,
            })
            .collect();
        Some((state.revision, entries))
    }
}

fn normalized_code(engine: &str, code: &str) -> String {
    let code = if matches!(engine, "pinyin" | "aosp-pinyin") {
        code.strip_suffix('\'').unwrap_or(code)
    } else {
        code
    };
    code.to_ascii_lowercase()
}

pub fn validate_word(engine: &str, code: &str, text: &str) -> Result<(), String> {
    if !matches!(engine, "pinyin" | "aosp-pinyin" | "wubi") {
        return Err("unknown user-word engine".into());
    }
    let max_code = if engine == "wubi" {
        4
    } else if engine == "aosp-pinyin" {
        16
    } else {
        64
    };
    let pinyin = matches!(engine, "pinyin" | "aosp-pinyin");
    if code.is_empty()
        || code.len() > max_code
        || !code
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || (pinyin && byte == b'\''))
        || code.starts_with('\'')
        || code.ends_with('\'')
        || code.contains("''")
    {
        return Err("user-word code must use lowercase ASCII letters and valid Pinyin separators within engine limits".into());
    }
    if text.is_empty() || text.chars().count() > 64 || text.chars().any(char::is_control) {
        return Err("user-word text must contain 1–64 non-control characters".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clearing_rankings_keeps_user_words_and_resets_their_counts() {
        let learning = Learning::default();
        learning.record("pinyin", "shi", "时");
        learning.add_user_word("pinyin", "shijie", "世界").unwrap();
        learning.record("pinyin", "shijie", "世界");
        let revision = learning.revision();

        assert!(learning.clear_rankings());
        assert!(learning.revision() > revision);
        let (_, entries) = learning.snapshot_since(revision).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].text, "世界");
        assert_eq!(entries[0].selections, 1);
        assert!(entries[0].user_word);
        assert!(!learning.clear_rankings());
    }

    #[test]
    fn pinyin_boundary_selection_is_learned_under_its_exact_code() {
        let learning = Learning::default();
        learning.record("pinyin", "xi'an", "西安");
        let mut separated = vec![Candidate::plain("系安"), Candidate::plain("西安")];
        learning.rank("pinyin", "xi'an", &mut separated);
        assert_eq!(separated[0].text, "西安");
        let mut unseparated = vec![Candidate::plain("先"), Candidate::plain("西安")];
        learning.rank("pinyin", "xian", &mut unseparated);
        assert_eq!(unseparated[0].text, "先");
        learning.record("pinyin", "xi'", "西");
        let mut trailing = vec![Candidate::plain("系"), Candidate::plain("西")];
        learning.rank("pinyin", "xi'", &mut trailing);
        assert_eq!(trailing[0].text, "西");
    }

    #[test]
    fn user_word_appears_on_prefix_and_survives_snapshot() {
        let learning = Learning::default();
        assert!(learning.add_user_word("pinyin", "shijie", "世界").unwrap());
        assert!(!learning.add_user_word("pinyin", "shijie", "世界").unwrap());
        let mut candidates = vec![Candidate::plain("是")];
        learning.rank("pinyin", "shi", &mut candidates);
        assert_eq!(candidates[0].text, "世界");
        let (_, entries) = learning.snapshot_since(0).unwrap();
        assert_eq!(entries.len(), 1);
        assert!(entries[0].user_word);
        let restored = Learning::from_entries(entries);
        let mut candidates = vec![];
        restored.rank("pinyin", "shijie", &mut candidates);
        assert_eq!(candidates[0].text, "世界");
        assert!(restored.remove_user_word("pinyin", "shijie", "世界"));
        let mut candidates = vec![];
        restored.rank("pinyin", "shijie", &mut candidates);
        assert!(candidates.is_empty());
    }

    #[test]
    fn user_word_rejects_invalid_code_and_does_not_show_for_empty_input() {
        let learning = Learning::default();
        assert!(learning.add_user_word("wubi", "ABCDE", "词").is_err());
        assert!(learning.add_user_word("direct", "ab", "词").is_err());
        learning.add_user_word("wubi", "abcd", "词").unwrap();
        let mut candidates = vec![];
        learning.rank("wubi", "", &mut candidates);
        assert!(candidates.is_empty());
    }

    #[test]
    fn selection_history_never_records_entries_the_store_would_reject() {
        let learning = Learning::default();
        learning.record("pinyin", "shi", &"词".repeat(65));
        learning.record("wubi", "abcde", "词");
        learning.record("direct", "shi", "词");
        assert!(learning.snapshot_since(0).is_none());
    }

    #[test]
    fn bounded_ranking_matches_full_ranking_at_dictionary_capacity() {
        let entries = (0..MAX_LEARNED_ENTRIES)
            .map(|number| LearnedEntry {
                engine: "pinyin".into(),
                code: "shi".into(),
                text: format!("测{number:04}"),
                selections: (number % 7 + 1) as u32,
                user_word: true,
            })
            .collect();
        let learning = Learning::from_entries(entries);
        let base = vec![Candidate::plain("是"), Candidate::plain("时")];
        let mut full = base.clone();
        learning.rank("pinyin", "shi", &mut full);
        let mut bounded = base;
        learning.rank_with_limit("pinyin", "shi", &mut bounded, crate::MAX_CANDIDATES);
        assert_eq!(bounded, full[..crate::MAX_CANDIDATES]);
    }
}
