//! Versioned user configuration. Parsing and validation finish before the
//! daemon changes its live engine registry.

use std::{
    collections::{BTreeMap, HashSet},
    fs::{self, OpenOptions},
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

use fcitx_core::{
    modifiers, AospPinyinEngine, CandidateAppearance, CandidateTheme, DirectEngine, Engine, Hotkey,
    HotkeyAction, Key, PinyinEngine, WubiEngine,
};
use serde::{Deserialize, Serialize};

pub mod learning;

pub type EngineRegistry = (Vec<Box<dyn Engine>>, Vec<Hotkey>);

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub version: u32,
    #[serde(default = "default_engines")]
    pub engines: Vec<String>,
    #[serde(default)]
    pub candidate_window: BTreeMap<String, CandidateOrientation>,
    #[serde(default)]
    pub appearance: Appearance,
    #[serde(default)]
    pub punctuation: Punctuation,
    #[serde(default)]
    pub text_width: TextWidth,
    #[serde(default)]
    pub pinyin: Pinyin,
    #[serde(default)]
    pub hotkeys: Hotkeys,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CandidateOrientation {
    #[default]
    Horizontal,
    Vertical,
}

impl std::fmt::Display for CandidateOrientation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Horizontal => "Horizontal",
            Self::Vertical => "Vertical",
        })
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    Light,
    Dark,
}

impl std::fmt::Display for Theme {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Light => "Light",
            Self::Dark => "Dark",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Appearance {
    pub theme: Theme,
    pub font_size: u8,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PunctuationStyle {
    #[default]
    Chinese,
    Ascii,
}

impl std::fmt::Display for PunctuationStyle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Chinese => "Chinese",
            Self::Ascii => "ASCII",
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Punctuation {
    pub style: PunctuationStyle,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub by_source: BTreeMap<String, PunctuationStyle>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TextWidth {
    #[default]
    Half,
    Full,
}

impl std::fmt::Display for TextWidth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Half => "Half-width",
            Self::Full => "Full-width",
        })
    }
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            theme: Theme::Light,
            font_size: 18,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Pinyin {
    pub page_size: usize,
    pub max_input_chars: usize,
}

impl Default for Pinyin {
    fn default() -> Self {
        Self {
            page_size: 5,
            max_input_chars: 16,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Hotkeys {
    pub switch_engine: String,
    pub toggle_direct: DirectToggle,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DirectToggle {
    #[default]
    Shift,
    Disabled,
}

impl std::fmt::Display for DirectToggle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Shift => "Tap Shift",
            Self::Disabled => "Disabled",
        })
    }
}

impl Default for Hotkeys {
    fn default() -> Self {
        Self {
            switch_engine: "Ctrl+Space".into(),
            toggle_direct: DirectToggle::Shift,
        }
    }
}

fn default_engines() -> Vec<String> {
    vec!["pinyin".into(), "direct".into()]
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: 1,
            engines: default_engines(),
            candidate_window: BTreeMap::new(),
            appearance: Appearance::default(),
            punctuation: Punctuation::default(),
            text_width: TextWidth::default(),
            pinyin: Pinyin::default(),
            hotkeys: Hotkeys::default(),
        }
    }
}

impl Config {
    /// Whether the conversion engines themselves need replacing on reload.
    /// Presentation, punctuation, and shortcuts can change without ending
    /// an in-progress composition.
    pub fn engine_registry_changed(&self, next: &Self) -> bool {
        self.engines != next.engines
            || self.pinyin.page_size != next.pinyin.page_size
            || self.pinyin.max_input_chars != next.pinyin.max_input_chars
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let config: Self = toml::from_str(text).map_err(|error| error.to_string())?;
        config.validate()?;
        Ok(config)
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.version != 1 {
            return Err(format!(
                "unsupported config version {} (expected 1)",
                self.version
            ));
        }
        if self.engines.is_empty() || self.engines.len() > 4 {
            return Err("engines must contain one to four unique entries".into());
        }
        for (index, id) in self.engines.iter().enumerate() {
            if !matches!(id.as_str(), "pinyin" | "aosp-pinyin" | "wubi" | "direct") {
                return Err(format!("unknown engine {id:?}"));
            }
            if self.engines[..index].contains(id) {
                return Err(format!("duplicate engine {id:?}"));
            }
        }
        for id in self.candidate_window.keys() {
            if !matches!(id.as_str(), "pinyin" | "aosp-pinyin" | "wubi") {
                return Err(format!(
                    "candidate_window has unknown conversion source {id:?}"
                ));
            }
        }
        for id in self.punctuation.by_source.keys() {
            if !matches!(id.as_str(), "pinyin" | "aosp-pinyin" | "wubi") {
                return Err(format!(
                    "punctuation.by_source has unknown conversion source {id:?}"
                ));
            }
        }
        if !matches!(self.appearance.font_size, 16 | 18 | 20 | 22) {
            return Err("appearance.font_size must be 16, 18, 20, or 22".into());
        }
        if !(1..=9).contains(&self.pinyin.page_size) {
            return Err("pinyin.page_size must be between 1 and 9".into());
        }
        if !(1..=64).contains(&self.pinyin.max_input_chars) {
            return Err("pinyin.max_input_chars must be between 1 and 64".into());
        }
        self.switch_hotkey()?;
        Ok(())
    }

    fn switch_hotkey(&self) -> Result<Vec<Hotkey>, String> {
        if self.hotkeys.switch_engine == "disabled" {
            return Ok(Vec::new());
        }
        let mut modifiers = 0;
        let mut parts = self.hotkeys.switch_engine.split('+').peekable();
        while let Some(part) = parts.next() {
            if parts.peek().is_none() {
                if part != "Space" || modifiers == 0 {
                    return Err("hotkeys.switch_engine must be modifiers+Space or disabled".into());
                }
                return Ok(vec![Hotkey {
                    key: Key::Space,
                    modifiers,
                    action: HotkeyAction::SwitchEngine,
                }]);
            }
            let bit = match part {
                "Ctrl" => modifiers::CTRL,
                "Shift" => modifiers::SHIFT,
                "Alt" => modifiers::ALT,
                "Super" => modifiers::SUPER,
                _ => return Err(format!("unknown hotkey modifier {part:?}")),
            };
            if modifiers & bit != 0 {
                return Err(format!("duplicate hotkey modifier {part:?}"));
            }
            modifiers |= bit;
        }
        Err("hotkeys.switch_engine is empty".into())
    }

    pub fn registry(&self) -> Result<EngineRegistry, String> {
        if self.engines.iter().any(|id| id == "aosp-pinyin") && !AospPinyinEngine::is_initialized()
        {
            let raw = load_extra_dictionary("dictionary-aosp.txt")?;
            AospPinyinEngine::initialize(&raw)?;
        }
        if self.engines.iter().any(|id| id == "wubi") && !WubiEngine::is_initialized() {
            let raw = load_extra_dictionary("dictionary-wubi.txt")?;
            WubiEngine::initialize(&raw)?;
        }
        let engines: Vec<Box<dyn Engine>> = self
            .engines
            .iter()
            .map(|id| match id.as_str() {
                "pinyin" => Box::new(PinyinEngine::new(
                    self.pinyin.page_size,
                    self.pinyin.max_input_chars,
                )) as Box<dyn Engine>,
                "aosp-pinyin" => Box::new(AospPinyinEngine::new()) as Box<dyn Engine>,
                "wubi" => Box::new(WubiEngine::new()) as Box<dyn Engine>,
                "direct" => Box::new(DirectEngine) as Box<dyn Engine>,
                _ => unreachable!("validated engine id"),
            })
            .collect();
        Ok((engines, self.switch_hotkey().expect("validated hotkey")))
    }

    pub fn vertical_sources(&self) -> HashSet<String> {
        self.candidate_window
            .iter()
            .filter(|(_, orientation)| **orientation == CandidateOrientation::Vertical)
            .map(|(id, _)| id.clone())
            .collect()
    }

    pub fn candidate_appearance(&self) -> CandidateAppearance {
        CandidateAppearance {
            theme: match self.appearance.theme {
                Theme::Light => CandidateTheme::Light,
                Theme::Dark => CandidateTheme::Dark,
            },
            font_size: self.appearance.font_size,
        }
    }

    pub fn chinese_punctuation(&self) -> bool {
        self.punctuation.style == PunctuationStyle::Chinese
    }

    pub fn chinese_punctuation_by_source(&self) -> BTreeMap<String, bool> {
        self.punctuation
            .by_source
            .iter()
            .map(|(id, style)| (id.clone(), *style == PunctuationStyle::Chinese))
            .collect()
    }

    pub fn punctuation_style_for(&self, source: &str) -> PunctuationStyle {
        self.punctuation
            .by_source
            .get(source)
            .copied()
            .unwrap_or(self.punctuation.style)
    }

    pub fn full_width_text(&self) -> bool {
        self.text_width == TextWidth::Full
    }
}

fn load_extra_dictionary(name: &str) -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|error| format!("cannot find {name}: {error}"))?;
    let installed = exe
        .parent()
        .and_then(Path::parent)
        .map(|parent| parent.join("dict").join(name));
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../fcitx-core/src")
        .join(name);
    let file = installed
        .filter(|path| path.is_file())
        .or_else(|| {
            exe.components()
                .any(|part| part.as_os_str() == "target")
                .then_some(source)
        })
        .ok_or_else(|| format!("{name} is missing from the installation"))?;
    fs::read_to_string(&file).map_err(|error| format!("{}: {error}", file.display()))
}

pub fn path() -> PathBuf {
    if let Some(explicit) = std::env::var_os("FCITX_RS_CONFIG") {
        return PathBuf::from(explicit);
    }
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .unwrap_or_default();
    base.join("fcitx-rs/config.toml")
}

pub fn load() -> Result<Config, String> {
    let file = path();
    match std::fs::read_to_string(&file) {
        Ok(text) => Config::parse(&text).map_err(|error| format!("{}: {error}", file.display())),
        Err(error)
            if error.kind() == std::io::ErrorKind::NotFound
                && std::env::var_os("FCITX_RS_CONFIG").is_none() =>
        {
            Ok(Config::default())
        }
        Err(error) => Err(format!("{}: {error}", file.display())),
    }
}

/// Validate and replace a user configuration atomically. The settings app
/// writes the same schema the daemon parses, so an invalid GUI state never
/// replaces a running user's valid file.
pub fn save(config: &Config) -> Result<(), String> {
    config.validate()?;
    let file = path();
    save_at(&file, config)
}

pub fn save_at(file: &Path, config: &Config) -> Result<(), String> {
    config.validate()?;
    let parent = file.parent().ok_or("configuration path has no parent")?;
    fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    if fs::symlink_metadata(file).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(format!("refusing configuration symlink {}", file.display()));
    }
    let data = toml::to_string_pretty(config).map_err(|e| e.to_string())?;
    let name = file
        .file_name()
        .ok_or("configuration path has no filename")?;
    let mut temp_path = None;
    for counter in 0..100u32 {
        let candidate = parent.join(format!(
            ".{}.{}.{}.tmp",
            name.to_string_lossy(),
            std::process::id(),
            counter
        ));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&candidate)
        {
            Ok(mut output) => {
                let result = output
                    .write_all(data.as_bytes())
                    .and_then(|()| output.sync_all())
                    .and_then(|()| fs::rename(&candidate, file));
                if result.is_err() {
                    let _ = fs::remove_file(&candidate);
                }
                result.map_err(|e| format!("{}: {e}", file.display()))?;
                temp_path = Some(candidate);
                break;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(format!("{}: {error}", candidate.display())),
        }
    }
    if temp_path.is_none() {
        return Err("could not allocate a temporary configuration file".into());
    }
    fs::File::open(parent)
        .and_then(|dir| dir.sync_all())
        .map_err(|e| format!("{}: {e}", parent.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_builds_registry() {
        let config = Config::parse(
            "version = 1\nengines = ['direct', 'pinyin']\n[pinyin]\npage_size = 5\nmax_input_chars = 20\n[hotkeys]\nswitch_engine = 'Alt+Space'\n",
        )
        .unwrap();
        let (engines, hotkeys) = config.registry().unwrap();
        assert_eq!(engines[0].id(), "direct");
        assert_eq!(engines[1].page_size(), 5);
        assert_eq!(engines[1].max_input_chars(), 20);
        assert_eq!(hotkeys[0].modifiers, modifiers::ALT);
    }

    #[test]
    fn direct_toggle_defaults_to_shift_and_can_be_disabled() {
        assert_eq!(Config::default().hotkeys.toggle_direct, DirectToggle::Shift);
        let config = Config::parse("version = 1\n[hotkeys]\ntoggle_direct = 'disabled'\n").unwrap();
        assert_eq!(config.hotkeys.toggle_direct, DirectToggle::Disabled);
        assert_eq!(
            Config::parse(&toml::to_string(&config).unwrap())
                .unwrap()
                .hotkeys
                .toggle_direct,
            DirectToggle::Disabled
        );
        assert!(Config::parse("version = 1\n[hotkeys]\ntoggle_direct = 'capslock'\n").is_err());
    }

    #[test]
    fn validates_built_in_candidate_appearance() {
        let config =
            Config::parse("version = 1\n[appearance]\ntheme = 'dark'\nfont_size = 22\n").unwrap();
        assert_eq!(config.candidate_appearance().theme, CandidateTheme::Dark);
        assert_eq!(config.candidate_appearance().font_size, 22);
        assert!(Config::parse("version = 1\n[appearance]\nfont_size = 12\n").is_err());
        assert!(Config::parse("version = 1\n[appearance]\ntheme = 'system'\n").is_err());
    }

    #[test]
    fn enables_additional_input_sources() {
        let config =
            Config::parse("version = 1\nengines = ['pinyin', 'aosp-pinyin', 'wubi', 'direct']\n")
                .unwrap();
        let (engines, _) = config.registry().unwrap();
        assert_eq!(
            engines.iter().map(|engine| engine.id()).collect::<Vec<_>>(),
            ["pinyin", "aosp-pinyin", "wubi", "direct"]
        );
    }

    #[test]
    fn candidate_orientation_is_per_conversion_source() {
        let config = Config::parse(
            "version = 1\nengines = ['pinyin', 'wubi', 'direct']\n[candidate_window]\npinyin = 'vertical'\nwubi = 'horizontal'\n",
        )
        .unwrap();
        assert_eq!(config.vertical_sources(), HashSet::from(["pinyin".into()]));
        assert!(Config::parse("version = 1\n[candidate_window]\ndirect = 'vertical'\n").is_err());
    }

    #[test]
    fn punctuation_style_defaults_to_chinese_and_roundtrips_ascii() {
        assert!(Config::default().chinese_punctuation());
        let config = Config::parse("version = 1\n[punctuation]\nstyle = 'ascii'\n").unwrap();
        assert!(!config.chinese_punctuation());
        let encoded = toml::to_string(&config).unwrap();
        assert!(!Config::parse(&encoded).unwrap().chinese_punctuation());
        assert!(Config::parse("version = 1\n[punctuation]\nstyle = 'unknown'\n").is_err());
    }

    #[test]
    fn punctuation_override_is_per_conversion_source() {
        let config = Config::parse(
            "version = 1\n[punctuation]\nstyle = 'ascii'\n[punctuation.by_source]\npinyin = 'chinese'\nwubi = 'ascii'\n",
        )
        .unwrap();
        assert_eq!(
            config.punctuation_style_for("pinyin"),
            PunctuationStyle::Chinese
        );
        assert_eq!(
            config.punctuation_style_for("wubi"),
            PunctuationStyle::Ascii
        );
        assert_eq!(
            config.punctuation_style_for("aosp-pinyin"),
            PunctuationStyle::Ascii
        );
        assert_eq!(
            Config::parse(&toml::to_string_pretty(&config).unwrap())
                .unwrap()
                .chinese_punctuation_by_source(),
            config.chinese_punctuation_by_source()
        );
        assert!(
            Config::parse("version = 1\n[punctuation.by_source]\ndirect = 'chinese'\n").is_err()
        );
    }

    #[test]
    fn text_width_defaults_to_half_and_roundtrips_full() {
        assert!(!Config::default().full_width_text());
        let config = Config::parse("version = 1\ntext_width = 'full'\n").unwrap();
        assert!(config.full_width_text());
        assert!(Config::parse("version = 1\ntext_width = 'unknown'\n").is_err());
        assert!(Config::parse(&toml::to_string(&config).unwrap())
            .unwrap()
            .full_width_text());
    }

    #[test]
    fn rejects_invalid_replacements() {
        for text in [
            "version = 2",
            "version = 1\nengines = []",
            "version = 1\nengines = ['pinyin', 'pinyin']",
            "version = 1\nengines = ['unknown']",
            "version = 1\n[pinyin]\npage_size = 10",
            "version = 1\n[hotkeys]\nswitch_engine = 'Ctrl+Ctrl+Space'",
            "version = 1\nunused = true",
        ] {
            assert!(Config::parse(text).is_err(), "accepted: {text}");
        }
    }

    #[test]
    fn save_round_trips_and_rejects_invalid_before_replacing() {
        let root = std::env::temp_dir().join(format!("fcitx-config-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let path = root.join("nested/config.toml");
        let mut config = Config::default();
        config.pinyin.page_size = 5;
        save_at(&path, &config).unwrap();
        assert_eq!(
            Config::parse(&fs::read_to_string(&path).unwrap())
                .unwrap()
                .pinyin
                .page_size,
            5
        );
        let before = fs::read(&path).unwrap();
        config.pinyin.page_size = 10;
        assert!(save_at(&path, &config).is_err());
        assert_eq!(fs::read(&path).unwrap(), before);
        fs::remove_dir_all(root).unwrap();
    }
}
