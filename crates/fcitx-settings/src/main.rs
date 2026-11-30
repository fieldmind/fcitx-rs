//! User configuration editor. The daemon and this UI share fcitx-config.

use std::process::Command;

use fcitx_config::{
    CandidateOrientation, Config, DirectToggle, PunctuationStyle, TextWidth, Theme,
};
use iced::{
    color, event,
    keyboard::{self, Key},
    widget::{button, column, container, pick_list, row, scrollable, text, text_input},
    Element, Event, Length, Subscription,
};

const SOURCE_CHOICES: [&str; 4] = ["Pinyin", "AOSP Pinyin", "Wubi 86", "Keyboard (ABC)"];
const WORD_SOURCES: [&str; 3] = ["Pinyin", "AOSP Pinyin", "Wubi 86"];
const PAGE_SIZES: [usize; 9] = [1, 2, 3, 4, 5, 6, 7, 8, 9];
const ORIENTATIONS: [CandidateOrientation; 2] = [
    CandidateOrientation::Horizontal,
    CandidateOrientation::Vertical,
];
const THEMES: [Theme; 2] = [Theme::Light, Theme::Dark];
const FONT_SIZES: [u8; 4] = [16, 18, 20, 22];
const PUNCTUATION_STYLES: [PunctuationStyle; 2] =
    [PunctuationStyle::Chinese, PunctuationStyle::Ascii];
const TEXT_WIDTHS: [TextWidth; 2] = [TextWidth::Half, TextWidth::Full];
const DIRECT_TOGGLES: [DirectToggle; 2] = [DirectToggle::Shift, DirectToggle::Disabled];

fn accent_button(theme: &iced::Theme, status: button::Status) -> button::Style {
    let mut style = button::primary(theme, status);
    style.text_color = iced::Color::WHITE;
    style
}

fn neutral_button(_theme: &iced::Theme, status: button::Status) -> button::Style {
    let background = match status {
        button::Status::Active => color!(0xE9E9ED),
        button::Status::Hovered => color!(0xDCDCE1),
        button::Status::Pressed => color!(0xD2D2D7),
        button::Status::Disabled => color!(0xF3F3F5),
    };
    button::Style {
        background: Some(background.into()),
        text_color: if status == button::Status::Disabled {
            color!(0x8E8E93)
        } else {
            color!(0x1D1D1F)
        },
        border: iced::Border {
            color: color!(0xD2D2D7),
            width: 1.0,
            radius: 6.0.into(),
        },
        ..button::Style::default()
    }
}

fn settings_theme() -> iced::Theme {
    iced::Theme::custom(
        "fcitx-rs Settings",
        iced::theme::Palette {
            background: color!(0xFFFFFF),
            text: color!(0x1D1D1F),
            primary: color!(0x0A84FF),
            success: color!(0x15803D),
            warning: color!(0xA16207),
            danger: color!(0xC24136),
        },
    )
}

fn source_label(id: &str) -> &'static str {
    match id {
        "pinyin" => SOURCE_CHOICES[0],
        "aosp-pinyin" => SOURCE_CHOICES[1],
        "wubi" => SOURCE_CHOICES[2],
        "direct" => SOURCE_CHOICES[3],
        _ => "Unknown source",
    }
}

fn source_id(label: &str) -> Option<&'static str> {
    match label {
        "Pinyin" => Some("pinyin"),
        "AOSP Pinyin" => Some("aosp-pinyin"),
        "Wubi 86" => Some("wubi"),
        "Keyboard (ABC)" => Some("direct"),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    Sources,
    Appearance,
    Shortcuts,
    UserWords,
}

#[derive(Debug, Clone)]
enum Message {
    ShowSection(Section),
    PickSource(&'static str),
    PickWordSource(&'static str),
    AddSource,
    SelectSource(String),
    RemoveSource(String),
    MoveSource(String, bool),
    PageSize(usize),
    CandidateOrientation(CandidateOrientation),
    Theme(Theme),
    FontSize(u8),
    PunctuationStyle(PunctuationStyle),
    TextWidth(TextWidth),
    MaxInput(String),
    Hotkey(String),
    DirectToggle(DirectToggle),
    UserWordCode(String),
    UserWordText(String),
    AddUserWord,
    RemoveUserWord(String, String, String),
    RefreshUserWords,
    UserWordPage(bool),
    ArmClearLearning,
    CancelClearLearning,
    ClearLearning,
    Save,
    Reset,
}

struct Settings {
    config: Config,
    saved_config: Config,
    max_input: String,
    selected_source: String,
    source_to_add: &'static str,
    word_source: &'static str,
    section: Section,
    loaded: bool,
    status: String,
    user_word_code: String,
    user_word_text: String,
    user_words: Vec<fcitx_ipc::UserWordEntry>,
    user_word_offset: usize,
    user_word_total: usize,
    user_word_status: String,
    learning_clear_armed: bool,
    learning_status: String,
}

impl Default for Settings {
    fn default() -> Self {
        let mut settings = match fcitx_config::load() {
            Ok(config) => Self {
                max_input: config.pinyin.max_input_chars.to_string(),
                selected_source: config.engines[0].clone(),
                source_to_add: SOURCE_CHOICES[1],
                word_source: WORD_SOURCES[0],
                section: Section::Sources,
                saved_config: config.clone(),
                config,
                loaded: true,
                status: String::new(),
                user_word_code: String::new(),
                user_word_text: String::new(),
                user_words: Vec::new(),
                user_word_offset: 0,
                user_word_total: 0,
                user_word_status: String::new(),
                learning_clear_armed: false,
                learning_status: String::new(),
            },
            Err(error) => Self {
                config: Config::default(),
                saved_config: Config::default(),
                max_input: "16".into(),
                selected_source: "pinyin".into(),
                source_to_add: SOURCE_CHOICES[1],
                word_source: WORD_SOURCES[0],
                section: Section::Sources,
                loaded: false,
                status: format!(
                    "Could not load configuration: {error}. Choose Restore defaults to replace it."
                ),
                user_word_code: String::new(),
                user_word_text: String::new(),
                user_words: Vec::new(),
                user_word_offset: 0,
                user_word_total: 0,
                user_word_status: String::new(),
                learning_clear_armed: false,
                learning_status: String::new(),
            },
        };
        settings.reload_user_words();
        settings
    }
}

impl Settings {
    fn candidate_preview(&self) -> Element<'_, Message> {
        let preview_source = if self.selected_source == "direct" {
            self.config
                .engines
                .iter()
                .find(|id| id.as_str() != "direct")
                .map(String::as_str)
                .unwrap_or("pinyin")
        } else {
            self.selected_source.as_str()
        };
        let (sample_input, sample_first, sample_second) = if preview_source == "wubi" {
            ("wq", "1. 你", "2. 佮")
        } else {
            ("shi", "1. 是", "2. 市")
        };
        let dark = self.config.appearance.theme == Theme::Dark;
        let background = if dark {
            color!(0x262931)
        } else {
            color!(0xF9F9FB)
        };
        let foreground = if dark {
            color!(0xF2F5FA)
        } else {
            color!(0x1F2129)
        };
        let selected = if dark {
            color!(0x618CE1)
        } else {
            color!(0x285EC5)
        };
        let selected_text = if dark {
            color!(0x101827)
        } else {
            color!(0xFFFFFF)
        };
        let size = self.config.appearance.font_size as f32;
        let first = container(text(sample_first).size(size).color(selected_text))
            .padding([3, 8])
            .style(move |_| container::background(selected));
        let second = text(sample_second).size(size).color(foreground);
        let vertical = self
            .config
            .candidate_window
            .get(preview_source)
            .copied()
            .unwrap_or_default()
            == CandidateOrientation::Vertical;
        let choices: Element<'_, Message> = if vertical {
            column![first, second].spacing(5).into()
        } else {
            row![first, second].spacing(12).into()
        };
        container(
            column![
                text(sample_input).size(size).color(foreground),
                choices,
                text(format!("{} · 1/1 · 1–2", source_label(preview_source)))
                    .size(12)
                    .color(foreground),
            ]
            .spacing(8),
        )
        .padding(12)
        .width(Length::Fill)
        .style(move |_| container::background(background))
        .into()
    }

    fn navigation(&self) -> iced::widget::Row<'_, Message> {
        let mut tabs = row![].spacing(8);
        for (section, label) in [
            (Section::Sources, "Input Sources"),
            (Section::Appearance, "Appearance"),
            (Section::Shortcuts, "Shortcuts"),
            (Section::UserWords, "User Words"),
        ] {
            tabs = tabs.push(button(label).on_press(Message::ShowSection(section)).style(
                if self.section == section {
                    accent_button
                } else {
                    neutral_button
                },
            ));
        }
        tabs
    }

    fn has_unsaved_changes(&self) -> bool {
        self.config != self.saved_config
            || self.max_input != self.saved_config.pinyin.max_input_chars.to_string()
    }

    fn subscription(&self) -> Subscription<Message> {
        event::listen_with(|event, _status, _window| match event {
            Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. })
                if modifiers.control() && key.as_ref() == Key::Character("s") =>
            {
                Some(Message::Save)
            }
            _ => None,
        })
    }

    fn update(&mut self, message: Message) {
        match message {
            Message::ShowSection(section) => {
                self.section = section;
                self.learning_clear_armed = false;
            }
            Message::PickSource(choice) => self.source_to_add = choice,
            Message::PickWordSource(choice) => self.word_source = choice,
            Message::AddSource => {
                if let Some(id) = source_id(self.source_to_add) {
                    if !self.config.engines.iter().any(|engine| engine == id) {
                        self.config.engines.push(id.into());
                        self.selected_source = id.into();
                    }
                }
                self.status.clear();
            }
            Message::SelectSource(id) => self.selected_source = id,
            Message::RemoveSource(id) => {
                if self.config.engines.len() > 1 {
                    self.config.engines.retain(|engine| engine != &id);
                    if self.selected_source == id {
                        self.selected_source = self.config.engines[0].clone();
                    }
                }
                self.status.clear();
            }
            Message::MoveSource(id, up) => {
                if let Some(index) = self.config.engines.iter().position(|engine| engine == &id) {
                    let target = if up {
                        index.checked_sub(1)
                    } else {
                        index.checked_add(1)
                    };
                    if let Some(target) =
                        target.filter(|target| *target < self.config.engines.len())
                    {
                        self.config.engines.swap(index, target);
                    }
                }
                self.status.clear();
            }
            Message::PageSize(value) => {
                self.config.pinyin.page_size = value;
                self.status.clear();
            }
            Message::CandidateOrientation(value) => {
                self.config
                    .candidate_window
                    .insert(self.selected_source.clone(), value);
                self.status.clear();
            }
            Message::Theme(value) => {
                self.config.appearance.theme = value;
                self.status.clear();
            }
            Message::FontSize(value) => {
                self.config.appearance.font_size = value;
                self.status.clear();
            }
            Message::PunctuationStyle(value) => {
                if self.selected_source != "direct" {
                    self.config
                        .punctuation
                        .by_source
                        .insert(self.selected_source.clone(), value);
                }
                self.status.clear();
            }
            Message::TextWidth(value) => {
                self.config.text_width = value;
                self.status.clear();
            }
            Message::MaxInput(value) => {
                self.max_input = value;
                self.status.clear();
            }
            Message::Hotkey(value) => {
                self.config.hotkeys.switch_engine = value;
                self.status.clear();
            }
            Message::DirectToggle(value) => {
                self.config.hotkeys.toggle_direct = value;
                self.status.clear();
            }
            Message::UserWordCode(value) => self.user_word_code = value,
            Message::UserWordText(value) => self.user_word_text = value,
            Message::AddUserWord => self.change_user_word(
                true,
                source_id(self.word_source).unwrap_or("pinyin").into(),
                self.user_word_code.clone(),
                self.user_word_text.clone(),
            ),
            Message::RemoveUserWord(engine, code, text) => {
                self.change_user_word(false, engine, code, text)
            }
            Message::RefreshUserWords => self.reload_user_words(),
            Message::ArmClearLearning => self.learning_clear_armed = true,
            Message::CancelClearLearning => self.learning_clear_armed = false,
            Message::ClearLearning => self.clear_learning(),
            Message::UserWordPage(next) => {
                if next {
                    if self.user_word_offset + self.user_words.len() < self.user_word_total {
                        self.user_word_offset += self.user_words.len();
                    }
                } else {
                    self.user_word_offset = self.user_word_offset.saturating_sub(20);
                }
                self.reload_user_words();
            }
            Message::Reset => {
                self.config = Config::default();
                self.max_input = self.config.pinyin.max_input_chars.to_string();
                self.selected_source = self.config.engines[0].clone();
                self.loaded = true;
                self.status = "Defaults ready. Choose Save to apply them.".into();
            }
            Message::Save => self.save(),
        }
    }

    fn change_user_word(&mut self, add: bool, engine: String, code: String, text: String) {
        if engine == "direct" {
            self.user_word_status = "Choose a Chinese input source first.".into();
            return;
        }
        let Some(mut client) = fcitx_ipc::Client::connect() else {
            self.user_word_status = "Start fcitx-rs to edit user words.".into();
            return;
        };
        let request = if add {
            fcitx_ipc::Request::AddUserWord { engine, code, text }
        } else {
            fcitx_ipc::Request::RemoveUserWord { engine, code, text }
        };
        match client
            .request(&request)
            .and_then(|responses| responses.into_iter().next())
        {
            Some(fcitx_ipc::Response::UserWordChanged {
                changed,
                error: None,
            }) => {
                self.user_word_status = if changed {
                    if add {
                        "Word added."
                    } else {
                        "Word removed."
                    }
                } else {
                    "No change."
                }
                .into();
                if changed {
                    self.user_word_code.clear();
                    self.user_word_text.clear();
                    self.user_word_offset = 0;
                    self.reload_user_words();
                }
            }
            Some(fcitx_ipc::Response::UserWordChanged {
                error: Some(error), ..
            }) => self.user_word_status = error,
            _ => self.user_word_status = "Could not update user words.".into(),
        }
    }

    fn reload_user_words(&mut self) {
        let Some(mut client) = fcitx_ipc::Client::connect() else {
            self.user_words.clear();
            self.user_word_total = 0;
            self.user_word_status = "Start fcitx-rs to manage user words.".into();
            return;
        };
        match client
            .request(&fcitx_ipc::Request::ListUserWords {
                offset: self.user_word_offset,
                limit: 20,
            })
            .and_then(|responses| responses.into_iter().next())
        {
            Some(fcitx_ipc::Response::UserWords {
                entries,
                total,
                offset,
            }) if offset == self.user_word_offset => {
                self.user_words = entries;
                self.user_word_total = total;
            }
            _ => self.user_word_status = "Could not load user words.".into(),
        }
    }

    fn clear_learning(&mut self) {
        self.learning_clear_armed = false;
        let Some(mut client) = fcitx_ipc::Client::connect() else {
            self.learning_status = "Start fcitx-rs to clear learned choices.".into();
            return;
        };
        self.learning_status = match client
            .request(&fcitx_ipc::Request::ClearLearning {})
            .and_then(|responses| responses.into_iter().next())
        {
            Some(fcitx_ipc::Response::LearningCleared { changed: true }) => {
                self.reload_user_words();
                "Learned candidate order cleared. User words kept.".into()
            }
            Some(fcitx_ipc::Response::LearningCleared { changed: false }) => {
                "No learned choices to clear.".into()
            }
            _ => "Could not clear learned choices.".into(),
        };
    }

    fn save(&mut self) {
        if !self.loaded {
            return;
        }
        let Ok(max_input) = self.max_input.parse::<usize>() else {
            self.status = "Maximum input length must be a number from 1 to 64.".into();
            return;
        };
        self.max_input = max_input.to_string();
        self.config.pinyin.max_input_chars = max_input;
        if let Err(error) = self.config.registry() {
            self.status = format!("Could not load input sources: {error}");
            return;
        }
        if let Err(error) = fcitx_config::save(&self.config) {
            self.status = format!("Could not save: {error}");
            return;
        }
        self.saved_config = self.config.clone();
        if fcitx_ipc::active_socket().is_none() {
            self.status = "Saved. Settings will apply when the daemon starts.".into();
            return;
        }
        let daemon = match std::env::current_exe() {
            Ok(exe) => exe.with_file_name("fcitxd"),
            Err(error) => {
                self.status = format!("Saved, but could not locate daemon: {error}");
                return;
            }
        };
        match Command::new(daemon).arg("reload").output() {
            Ok(output) if output.status.success() => {
                self.status = "Saved and sent to the running daemon.".into();
            }
            Ok(output) => {
                self.status = format!(
                    "Saved, but daemon reload failed: {}",
                    String::from_utf8_lossy(&output.stderr).trim()
                );
            }
            Err(error) => self.status = format!("Saved, but daemon reload failed: {error}"),
        }
    }

    fn words_view(&self) -> Element<'_, Message> {
        let mut words = column![
            self.navigation(),
            text("User Words").size(28),
            text("Add a word to a Chinese input source. Changes apply immediately.").size(13),
            row![
                pick_list(
                    WORD_SOURCES,
                    Some(self.word_source),
                    Message::PickWordSource
                ),
                text_input(
                    if self.word_source == "Wubi 86" {
                        "wubi code"
                    } else {
                        "pinyin code (xi'an)"
                    },
                    &self.user_word_code,
                )
                .on_input(Message::UserWordCode)
                .width(Length::Fixed(160.0)),
                text_input("word or phrase", &self.user_word_text)
                    .on_input(Message::UserWordText)
                    .width(Length::Fill),
                button("Add word")
                    .on_press(Message::AddUserWord)
                    .style(accent_button),
            ]
            .spacing(8),
            text(&self.user_word_status).size(12),
            button("Refresh list")
                .on_press(Message::RefreshUserWords)
                .style(neutral_button),
        ]
        .spacing(12);
        for entry in &self.user_words {
            words = words.push(
                row![
                    text(format!(
                        "{} · {} · {}",
                        source_label(&entry.engine),
                        entry.code,
                        entry.text
                    ))
                    .width(Length::Fill),
                    button("Remove")
                        .on_press(Message::RemoveUserWord(
                            entry.engine.clone(),
                            entry.code.clone(),
                            entry.text.clone(),
                        ))
                        .style(neutral_button),
                ]
                .spacing(8),
            );
        }
        let previous = if self.user_word_offset > 0 {
            button("Previous")
                .on_press(Message::UserWordPage(false))
                .style(neutral_button)
        } else {
            button("Previous").style(neutral_button)
        };
        let next = if self.user_word_offset + self.user_words.len() < self.user_word_total {
            button("Next")
                .on_press(Message::UserWordPage(true))
                .style(neutral_button)
        } else {
            button("Next").style(neutral_button)
        };
        words = words.push(
            row![
                previous,
                text(format!(
                    "{}–{} of {}",
                    if self.user_word_total == 0 {
                        0
                    } else {
                        self.user_word_offset + 1
                    },
                    self.user_word_offset + self.user_words.len(),
                    self.user_word_total
                )),
                next,
            ]
            .spacing(8),
        );
        words = words.push(text("Candidate learning").size(18));
        words = words
            .push(text("Clear learned candidate order while keeping your added words.").size(13));
        words = words.push(if self.learning_clear_armed {
            row![
                button("Confirm clear")
                    .on_press(Message::ClearLearning)
                    .style(accent_button),
                button("Cancel")
                    .on_press(Message::CancelClearLearning)
                    .style(neutral_button),
            ]
            .spacing(8)
        } else {
            row![button("Clear learned choices")
                .on_press(Message::ArmClearLearning)
                .style(neutral_button)]
        });
        words = words.push(text(&self.learning_status).size(12));
        container(scrollable(words.padding(24)))
            .width(Length::Fill)
            .into()
    }

    fn view(&self) -> Element<'_, Message> {
        if self.section == Section::UserWords {
            return self.words_view();
        }
        let mut sources = column![text("Input sources").size(17)]
            .spacing(8)
            .width(Length::Fill);
        for (index, id) in self.config.engines.iter().enumerate() {
            let selected = id == &self.selected_source;
            let label = if selected {
                format!("● {}", source_label(id))
            } else {
                format!("  {}", source_label(id))
            };
            let up = if index > 0 {
                button("↑")
                    .on_press(Message::MoveSource(id.clone(), true))
                    .style(neutral_button)
            } else {
                button("↑").style(neutral_button)
            };
            let down = if index + 1 < self.config.engines.len() {
                button("↓")
                    .on_press(Message::MoveSource(id.clone(), false))
                    .style(neutral_button)
            } else {
                button("↓").style(neutral_button)
            };
            let remove = if self.config.engines.len() > 1 {
                button("−")
                    .on_press(Message::RemoveSource(id.clone()))
                    .style(neutral_button)
            } else {
                button("−").style(neutral_button)
            };
            sources = sources.push(
                row![
                    button(text(label).size(14))
                        .on_press(Message::SelectSource(id.clone()))
                        .style(if selected {
                            accent_button
                        } else {
                            neutral_button
                        })
                        .width(Length::Fill),
                    up,
                    down,
                    remove,
                ]
                .spacing(4),
            );
        }
        sources = sources.push(text("Add an input source").size(12));
        sources = sources.push(
            row![
                pick_list(
                    SOURCE_CHOICES,
                    Some(self.source_to_add),
                    Message::PickSource
                )
                .width(Length::Fill),
                button("Add")
                    .on_press(Message::AddSource)
                    .style(accent_button),
            ]
            .spacing(8),
        );

        let details = match self.selected_source.as_str() {
            "pinyin" => column![
                text("Pinyin").size(20),
                text("Chinese conversion using the bundled dictionary.").size(13),
                text("Candidates per page"),
                pick_list(
                    PAGE_SIZES,
                    Some(self.config.pinyin.page_size),
                    Message::PageSize
                ),
                text("Maximum input length (1–64)"),
                text_input("16", &self.max_input).on_input(Message::MaxInput),
            ]
            .spacing(10),
            "aosp-pinyin" => column![
                text("AOSP Pinyin").size(20),
                text("Chinese conversion using the open Android PinyinIME dictionary.")
                    .size(13),
                text("This is an independent Rust engine; it does not run Android software.")
                    .size(12),
            ]
            .spacing(10),
            "wubi" => column![
                text("Wubi 86").size(20),
                text("Shape-based Chinese input with four-letter codes.").size(13),
                text("Press Space or a selection number to commit a candidate.").size(12),
            ]
            .spacing(10),
            _ => column![
                text("Keyboard (ABC)").size(20),
                text("Keys pass directly to the application. This is a keyboard source, not a conversion engine.")
                    .size(13),
            ]
            .spacing(10),
        };

        let details = if self.selected_source == "direct" {
            details
        } else {
            let orientation = self
                .config
                .candidate_window
                .get(&self.selected_source)
                .copied()
                .unwrap_or_default();
            details
                .push(text("Candidate window").size(16))
                .push(pick_list(
                    ORIENTATIONS,
                    Some(orientation),
                    Message::CandidateOrientation,
                ))
                .push(text("Punctuation for this source").size(16))
                .push(pick_list(
                    PUNCTUATION_STYLES,
                    Some(self.config.punctuation_style_for(&self.selected_source)),
                    Message::PunctuationStyle,
                ))
        };

        let body: Element<'_, Message> = match self.section {
            Section::Sources => column![
                text("Keyboard & Input Sources").size(24),
                text("Choose sources, set their order, and edit the selected source.").size(13),
                row![
                    container(sources.padding(14))
                        .width(Length::Fixed(275.0))
                        .style(container::bordered_box),
                    container(details.padding(16))
                        .width(Length::Fill)
                        .style(container::bordered_box),
                ]
                .spacing(16),
            ]
            .spacing(14)
            .into(),
            Section::Appearance => column![
                text("Appearance & Text").size(24),
                text("These settings apply to all Chinese input sources.").size(13),
                text("Candidate preview").size(16),
                self.candidate_preview(),
                text("Candidate theme").size(16),
                pick_list(THEMES, Some(self.config.appearance.theme), Message::Theme),
                text("Candidate font size").size(16),
                row![
                    pick_list(
                        FONT_SIZES,
                        Some(self.config.appearance.font_size),
                        Message::FontSize,
                    ),
                    text("px"),
                ]
                .spacing(8),
                text("ASCII width").size(16),
                pick_list(
                    TEXT_WIDTHS,
                    Some(self.config.text_width),
                    Message::TextWidth,
                ),
                text("Full-width converts uncomposed ASCII and spaces in every source.").size(12),
            ]
            .spacing(14)
            .into(),
            Section::Shortcuts => column![
                text("Keyboard Shortcuts").size(24),
                text("These shortcuts apply to every input source.").size(13),
                text("Switch input source").size(16),
                text_input("Ctrl+Space or disabled", &self.config.hotkeys.switch_engine)
                    .on_input(Message::Hotkey),
                text("Use Ctrl, Shift, Alt, or Super with Space; or enter disabled.").size(12),
                text("Switch between ABC and the last Chinese source").size(16),
                pick_list(
                    DIRECT_TOGGLES,
                    Some(self.config.hotkeys.toggle_direct),
                    Message::DirectToggle,
                ),
                text("A Shift tap toggles sources when enabled; Shift+letter stays in the current source.")
                    .size(12),
            ]
            .spacing(14)
            .into(),
            Section::UserWords => unreachable!(),
        };

        let save = if self.loaded {
            button("Save and apply")
                .style(accent_button)
                .on_press(Message::Save)
        } else {
            button("Save and apply").style(accent_button)
        };
        let footer = container(
            column![
                row![
                    save,
                    button("Restore defaults")
                        .style(neutral_button)
                        .on_press(Message::Reset),
                    text(if self.has_unsaved_changes() {
                        "Unsaved changes"
                    } else {
                        "All changes saved"
                    })
                    .size(12),
                ]
                .spacing(12),
                text(&self.status).size(13),
                text("Changes take effect after Save and apply. Ctrl+S also saves.").size(12),
            ]
            .spacing(6),
        )
        .padding(12)
        .style(|theme: &iced::Theme| container::background(theme.palette().background))
        .width(Length::Fill);
        column![
            scrollable(column![self.navigation(), body,].spacing(14).padding(20))
                .height(Length::Fill),
            footer,
        ]
        .height(Length::Fill)
        .into()
    }
}

fn main() -> iced::Result {
    fn initial_settings() -> Settings {
        Settings {
            section: if std::env::args().nth(1).as_deref() == Some("--user-words") {
                Section::UserWords
            } else {
                Section::Sources
            },
            ..Settings::default()
        }
    }
    let window = iced::window::Settings {
        size: iced::Size::new(780.0, 650.0),
        platform_specific: iced::window::settings::PlatformSpecific {
            application_id: "org.fcitx.FcitxSettings".into(),
            ..Default::default()
        },
        ..Default::default()
    };
    iced::application(initial_settings, Settings::update, Settings::view)
        .title("fcitx-rs Settings")
        .window(window)
        .settings(iced::Settings {
            default_text_size: 14.0.into(),
            ..Default::default()
        })
        .font(include_bytes!("../../../assets/fonts/NotoSansCJK-Regular.ttc").as_slice())
        .default_font(iced::Font::with_name("Noto Sans CJK SC"))
        .theme(|_: &Settings| settings_theme())
        .subscription(Settings::subscription)
        .run()
}
