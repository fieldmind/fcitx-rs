//! Desktop status icon for sessions with a StatusNotifierItem host.
use fcitx_ipc::{Client, Request, Response};
use ksni::{blocking::TrayMethods, menu::StandardItem, MenuItem, Tray};
use std::{
    fs::OpenOptions,
    os::unix::fs::OpenOptionsExt,
    path::PathBuf,
    process::{Command, Stdio},
    thread,
    time::Duration,
};

struct InputTray {
    settings: PathBuf,
    active: Option<String>,
    sources: Vec<String>,
}

const SOURCES: [(&str, &str); 4] = [
    ("pinyin", "拼音 Pinyin"),
    ("aosp-pinyin", "AOSP Pinyin"),
    ("wubi", "五笔 Wubi 86"),
    ("direct", "Keyboard (ABC)"),
];

impl InputTray {
    fn query_status(set: Option<&str>) -> Option<(String, Vec<String>)> {
        let effects = Client::connect()?.request(&Request::Engine {
            set: set.map(str::to_owned),
        })?;
        effects.into_iter().find_map(|effect| match effect {
            Response::EngineStatus { active, engines } => Some((active, engines)),
            _ => None,
        })
    }
}

impl Tray for InputTray {
    const MENU_ON_ACTIVATE: bool = true;

    fn id(&self) -> String {
        "fcitx-rs".into()
    }

    fn title(&self) -> String {
        match self.active.as_deref() {
            Some("pinyin") => "fcitx-rs · 拼音".into(),
            Some("aosp-pinyin") => "fcitx-rs · AOSP Pinyin".into(),
            Some("wubi") => "fcitx-rs · 五笔".into(),
            Some("direct") => "fcitx-rs · Keyboard".into(),
            _ => "fcitx-rs · disconnected".into(),
        }
    }

    fn icon_name(&self) -> String {
        "input-keyboard-symbolic".into()
    }

    fn x_ayatana_label(&self) -> String {
        match self.active.as_deref() {
            Some("pinyin") => "拼".into(),
            Some("aosp-pinyin") => "安".into(),
            Some("wubi") => "五".into(),
            Some("direct") => "A".into(),
            _ => "×".into(),
        }
    }

    fn menu_about_to_show(&mut self) {
        let status = Self::query_status(None);
        self.active = status.as_ref().map(|(active, _)| active.clone());
        self.sources = status.map_or_else(Vec::new, |(_, sources)| sources);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let active = self.active.as_deref();
        let mut items = Vec::new();
        for (id, label) in SOURCES {
            if !self.sources.iter().any(|source| source == id) {
                continue;
            }
            items.push(
                StandardItem {
                    label: format!("{}{label}", if active == Some(id) { "✓ " } else { "" }),
                    activate: Box::new(move |tray: &mut Self| {
                        tray.active = Self::query_status(Some(id)).map(|(active, _)| active);
                    }),
                    ..Default::default()
                }
                .into(),
            );
        }
        items.push(
            StandardItem {
                label: "Settings…".into(),
                activate: Box::new(|tray: &mut Self| {
                    let _ = Command::new(&tray.settings)
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .spawn();
                }),
                ..Default::default()
            }
            .into(),
        );
        items
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let runtime = fcitx_ipc::ensure_runtime_dir()?;
    let lock_path = runtime.join("tray.lock");
    let lock = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .mode(0o600)
        .open(lock_path)?;
    match lock.try_lock() {
        Ok(()) => (),
        Err(std::fs::TryLockError::WouldBlock) => return Ok(()),
        Err(std::fs::TryLockError::Error(error)) => return Err(error.into()),
    }
    let settings = std::env::current_exe()?.with_file_name("fcitx-settings");
    let mut tray = InputTray {
        active: None,
        sources: Vec::new(),
        settings,
    };
    let mut status = InputTray::query_status(None);
    if let Some((active, sources)) = &status {
        tray.active = Some(active.clone());
        tray.sources = sources.clone();
    }
    // The desktop host may start after the autostart entry.
    let handle = tray.assume_sni_available(true).spawn()?;
    while !handle.is_closed() {
        thread::sleep(Duration::from_millis(250));
        let next = InputTray::query_status(None);
        if next != status {
            handle.update(|tray| {
                tray.active = next.as_ref().map(|(active, _)| active.clone());
                tray.sources = next
                    .as_ref()
                    .map_or_else(Vec::new, |(_, sources)| sources.clone());
            });
            status = next;
        }
    }
    Ok(())
}
