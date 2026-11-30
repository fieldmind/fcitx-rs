//! Versioned, bounded, user-owned selection history.

use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use fcitx_core::{
    learning::{validate_word, MAX_LEARNED_ENTRIES},
    LearnedEntry,
};
use serde::{Deserialize, Serialize};

const MAX_FILE_BYTES: usize = 4 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    version: u32,
    entries: Vec<Row>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    engine: String,
    code: String,
    text: String,
    selections: u32,
    #[serde(default, skip_serializing_if = "is_false")]
    user_word: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

pub fn path() -> PathBuf {
    if std::env::var_os("FCITX_RS_CONFIG").is_some() {
        return super::path().with_file_name("learned.toml");
    }
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .unwrap_or_default();
    base.join("fcitx-rs/learned.toml")
}

fn valid(entries: &[LearnedEntry]) -> Result<(), String> {
    if entries.len() > MAX_LEARNED_ENTRIES {
        return Err("learning history exceeds entry limit".into());
    }
    let mut seen = BTreeSet::new();
    for entry in entries {
        validate_word(&entry.engine, &entry.code, &entry.text)
            .map_err(|error| format!("learning history {error}"))?;
        if entry.selections == 0 && !entry.user_word {
            return Err("learning history has an invalid selection".into());
        }
        if !seen.insert((&entry.engine, &entry.code, &entry.text)) {
            return Err("learning history contains a duplicate entry".into());
        }
    }
    Ok(())
}

pub fn load() -> Result<Vec<LearnedEntry>, String> {
    load_at(&path())
}

pub fn load_at(file: &Path) -> Result<Vec<LearnedEntry>, String> {
    if fs::symlink_metadata(file).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return Err(format!(
            "refusing learning-history symlink {}",
            file.display()
        ));
    }
    let data = match fs::read(file) {
        Ok(data) => data,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("{}: {error}", file.display())),
    };
    if data.len() > MAX_FILE_BYTES {
        return Err("learning history exceeds file-size limit".into());
    }
    let text = std::str::from_utf8(&data).map_err(|error| error.to_string())?;
    let parsed: File = toml::from_str(text).map_err(|error| error.to_string())?;
    if !matches!(parsed.version, 1 | 2) {
        return Err(format!(
            "unsupported learning history version {}",
            parsed.version
        ));
    }
    let entries: Vec<_> = parsed
        .entries
        .into_iter()
        .map(|row| LearnedEntry {
            engine: row.engine,
            code: row.code,
            text: row.text,
            selections: row.selections,
            user_word: row.user_word,
        })
        .collect();
    valid(&entries)?;
    Ok(entries)
}

pub fn save_at(file: &Path, entries: &[LearnedEntry]) -> Result<(), String> {
    valid(entries)?;
    let parent = file.parent().ok_or("learning history path has no parent")?;
    fs::create_dir_all(parent).map_err(|error| format!("{}: {error}", parent.display()))?;
    if fs::symlink_metadata(file).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return Err(format!(
            "refusing learning-history symlink {}",
            file.display()
        ));
    }
    let rows = entries
        .iter()
        .map(|entry| Row {
            engine: entry.engine.clone(),
            code: entry.code.clone(),
            text: entry.text.clone(),
            selections: entry.selections,
            user_word: entry.user_word,
        })
        .collect();
    let data = toml::to_string_pretty(&File {
        version: 2,
        entries: rows,
    })
    .map_err(|error| error.to_string())?;
    if data.len() > MAX_FILE_BYTES {
        return Err("learning history exceeds file-size limit".into());
    }
    let name = file.file_name().ok_or("learning history has no filename")?;
    for counter in 0..100u32 {
        let temporary = parent.join(format!(
            ".{}.{}.{}.tmp",
            name.to_string_lossy(),
            std::process::id(),
            counter
        ));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temporary)
        {
            Ok(mut output) => {
                let result = output
                    .write_all(data.as_bytes())
                    .and_then(|()| output.sync_all())
                    .and_then(|()| fs::rename(&temporary, file))
                    .and_then(|()| fs::File::open(parent)?.sync_all());
                if result.is_err() {
                    let _ = fs::remove_file(&temporary);
                }
                return result.map_err(|error| format!("{}: {error}", file.display()));
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(format!("{}: {error}", temporary.display())),
        }
    }
    Err("could not allocate learning-history temporary file".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn roundtrips_and_rejects_invalid_replacement() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("learned.toml");
        let entry = LearnedEntry {
            engine: "pinyin".into(),
            code: "shi".into(),
            text: "时".into(),
            selections: 3,
            user_word: false,
        };
        save_at(&path, std::slice::from_ref(&entry)).unwrap();
        assert_eq!(load_at(&path).unwrap(), vec![entry.clone()]);
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let invalid = LearnedEntry {
            code: "SHI".into(),
            ..entry.clone()
        };
        assert!(save_at(&path, &[invalid]).is_err());
        assert_eq!(load_at(&path).unwrap(), vec![entry]);
    }

    #[test]
    fn apostrophe_pinyin_history_and_user_word_survive_restart() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("learned.toml");
        let entries = vec![
            LearnedEntry {
                engine: "pinyin".into(),
                code: "xi'an".into(),
                text: "西安".into(),
                selections: 3,
                user_word: false,
            },
            LearnedEntry {
                engine: "pinyin".into(),
                code: "xi'an".into(),
                text: "新案".into(),
                selections: 1,
                user_word: true,
            },
        ];
        save_at(&path, &entries).unwrap();
        assert_eq!(load_at(&path).unwrap(), entries);
        let invalid = LearnedEntry {
            code: "xi''an".into(),
            ..entries[0].clone()
        };
        assert!(save_at(&path, &[invalid]).is_err());
        assert_eq!(load_at(&path).unwrap(), entries);
    }

    #[test]
    fn unsupported_version_is_preserved() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("learned.toml");
        fs::write(&path, "version = 3\nentries = []\n").unwrap();
        assert!(load_at(&path).is_err());
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "version = 3\nentries = []\n"
        );
    }

    #[test]
    fn saving_does_not_change_a_custom_config_directory() {
        let temp = tempfile::tempdir().unwrap();
        fs::set_permissions(temp.path(), fs::Permissions::from_mode(0o750)).unwrap();
        save_at(&temp.path().join("learned.toml"), &[]).unwrap();
        assert_eq!(
            fs::metadata(temp.path()).unwrap().permissions().mode() & 0o777,
            0o750
        );
    }

    #[test]
    fn migrates_v1_history_and_roundtrips_user_words() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("learned.toml");
        fs::write(&path, "version = 1\n[[entries]]\nengine = 'pinyin'\ncode = 'shi'\ntext = '时'\nselections = 2\n").unwrap();
        let mut entries = load_at(&path).unwrap();
        assert!(!entries[0].user_word);
        entries.push(LearnedEntry {
            engine: "wubi".into(),
            code: "abcd".into(),
            text: "自定义".into(),
            selections: 1,
            user_word: true,
        });
        save_at(&path, &entries).unwrap();
        assert!(fs::read_to_string(&path)
            .unwrap()
            .starts_with("version = 2"));
        assert_eq!(load_at(&path).unwrap(), entries);
    }

    #[test]
    fn maximum_valid_user_dictionary_roundtrips() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("learned.toml");
        let entries = (0..MAX_LEARNED_ENTRIES)
            .map(|number| LearnedEntry {
                engine: "pinyin".into(),
                code: "a".repeat(64),
                text: format!("{number:04}{}", "😀".repeat(60)),
                selections: u32::MAX,
                user_word: true,
            })
            .collect::<Vec<_>>();
        save_at(&path, &entries).unwrap();
        assert_eq!(load_at(&path).unwrap(), entries);
    }
}
