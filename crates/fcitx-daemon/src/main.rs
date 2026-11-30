//! `fcitxd` — the resident input-method daemon.
//!
//! # Topology
//!
//! Stock GNOME does not advertise `zwp_input_method_manager_v2`, so
//! application coverage comes from client-side modules living inside
//! each application process. Those modules talk to this daemon over a
//! Unix socket in `$XDG_RUNTIME_DIR/fcitx-rs/`. The socket file is named
//! `socket_<pid>`; the `socket` pointer file names it, so a module finds
//! the live daemon without configuration. Stale socket files are pruned
//! at bind time, and a second `run` refuses to start while a live daemon
//! still owns the pointer.
//!
//! # Structure
//!
//! The IPC service has one `poll` set and one core instance. The native
//! Wayland worker owns separate seat instances, so blocking compositor
//! calls cannot delay IPC. Selection history is synchronized separately.
//! The IPC poll set is ordered: live connections first, then
//! the listener, then the signalfd carrying SIGINT, SIGTERM and SIGHUP. The
//! listener entry is retired last so a shutdown signal never waits
//! behind a connection being retired.
//!
//! # Tick
//!
//! Each tick blocks in `poll` for at most `POLL_TIMEOUT_MS` and then
//! takes one pass over the readiness snapshot. A connection is retired
//! when its peer closes the socket, when it sends a malformed frame, when
//! its inbound or outbound buffer exceeds its limit, or when an unfocused
//! connection stays silent past `IDLE_TIMEOUT_MS`. The focused context
//! remains live so a paused composition is not discarded. Ready
//! connections and those with buffered complete frames are serviced
//! each tick, at most
//! `MAX_FRAMES_PER_TICK` frames decoded and `WRITE_CHUNK` bytes flushed
//! per service. Retirements apply last,
//! in descending index order, so earlier indices stay valid.
//!
//! # Modes
//! - `probe` (default): snapshot the live `wl_registry`, write the sorted
//!   unique global list to stdout and the resolved-path diagnostic to
//!   stderr, then exit.
//! - `status`: report whether a live daemon is advertised by the pointer
//!   file.
//! - `run`: stay resident and serve client modules until SIGINT or
//!   SIGTERM, then remove the socket and pointer files. SIGHUP validates
//!   and reloads configuration without replacing live contexts.
//!
//! # Popup placement
//!
//! The daemon resolves the candidate-window placement strategy from
//! the live registry at startup and carries it in the handshake
//! frame, so a client module never inspects the registry itself.
//! A compositor advertising `zwp_input_method_manager_v2` is reported
//! as `native` only after the daemon binds the seat and popup role;
//! failed binding reports `native-unavailable`. A registry without it resolves `client`,
//! which means a toolkit module draws candidates in its application.

#[cfg(feature = "wayland")]
use fcitx_adapter_wayland as wayland_adapter;
use fcitx_config as config;
#[cfg(feature = "wayland")]
use std::io::Write;

fn main() {
    match std::env::args().nth(1).as_deref() {
        None | Some("probe") => probe(),
        Some("status") => status(),
        Some("engine") => engine_command(),
        Some("user-word") => user_word_command(),
        Some("learning") => learning_command(),
        Some("strategy") => strategy(),
        Some("display") => display(),
        Some("check-config") => check_config(),
        Some("reload") => reload_command(),
        Some("run") => run(),
        Some("-h") | Some("--help") => help(),
        Some("-V") | Some("--version") => {
            println!("fcitxd {}", env!("CARGO_PKG_VERSION"));
        }
        Some(unknown) => {
            eprintln!("fcitxd: unknown command: {unknown}");
            help();
            std::process::exit(2);
        }
    }
}

fn help() {
    eprintln!(
        "usage: fcitxd [probe|status|engine [id|--list]|user-word add|remove <engine> <code> <text>|user-word list|learning clear|strategy|display|check-config|reload|run|--version]"
    );
    eprintln!("  probe     snapshot the live wl_registry (default)");
    eprintln!("  status    report whether a daemon is advertised");
    eprintln!("  engine    show, select, or list enabled input sources");
    eprintln!("  user-word add|remove|list  manage user dictionary entries");
    eprintln!("  learning clear  forget selected-candidate ranking, keep user words");
    eprintln!("  strategy  report the candidate-window placement strategy");
    eprintln!("  display   report current compositor output modes in physical pixels");
    eprintln!("  check-config validate the user configuration");
    eprintln!("  reload    ask the resident daemon to reload the configuration");
    eprintln!("  run       stay resident and serve client modules");
}

fn check_config() {
    match config::load().and_then(|config| {
        config.registry()?;
        Ok(config)
    }) {
        Ok(config) => println!("valid configuration v{}", config.version),
        Err(error) => {
            eprintln!("fcitxd: invalid configuration: {error}");
            std::process::exit(1);
        }
    }
}

fn reload_command() {
    let Some(socket) = fcitx_ipc::active_socket() else {
        eprintln!("fcitxd: no resident daemon to reload");
        std::process::exit(1);
    };
    let pid = socket
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_prefix("socket_"))
        .and_then(|pid| pid.parse::<i32>().ok())
        .expect("active socket has validated pid");
    if unsafe { libc::kill(pid, libc::SIGHUP) } != 0 {
        eprintln!(
            "fcitxd: reload signal failed: {}",
            std::io::Error::last_os_error()
        );
        std::process::exit(1);
    }
    println!("reload requested");
}

/// Snapshots the live compositor's advertised globals, resolves the
/// input path, and exits: the sorted unique interface list on stdout, the
/// resolved-path diagnostic on stderr. The list is stable for a running
/// session, which is what makes it a usable golden contract.
#[cfg(feature = "wayland")]
fn probe() {
    let Some(mut globals) = wayland_adapter::snapshot() else {
        eprintln!("fcitxd: no Wayland session reachable");
        std::process::exit(1);
    };
    globals.sort();
    globals.dedup();
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    for name in &globals {
        let _ = writeln!(out, "{name}");
    }
    match wayland_adapter::resolve(&globals) {
        wayland_adapter::InputPath::Native => {
            eprintln!("fcitxd: native endpoint advertised; run mode binds it when authorized")
        }
        wayland_adapter::InputPath::UnsupportedNativeV1 => {
            eprintln!("fcitxd: input-method-v1 endpoint advertised, but this frontend does not support it")
        }
        wayland_adapter::InputPath::ClientModules => {
            eprintln!("fcitxd: no native endpoint \u{2014} clients need client-side input modules")
        }
    }
}

#[cfg(not(feature = "wayland"))]
fn probe() {
    eprintln!("fcitxd: this build has no Wayland adapter");
    std::process::exit(1);
}

/// Reports whether a live daemon is advertised by the pointer file.
fn status() {
    match fcitx_ipc::active_socket() {
        Some(socket) => println!("running: {}", socket.display()),
        None => println!("not running"),
    }
}

fn engine_command() {
    let requested = std::env::args().nth(2);
    let list = requested.as_deref() == Some("--list");
    let Some(mut client) = fcitx_ipc::Client::connect() else {
        eprintln!("fcitxd: no running daemon");
        std::process::exit(1);
    };
    let Some(responses) = client.request(&fcitx_ipc::Request::Engine {
        set: if list { None } else { requested },
    }) else {
        eprintln!("fcitxd: engine request failed");
        std::process::exit(1);
    };
    if let Some(fcitx_ipc::Response::EngineStatus { active, engines }) = responses.first() {
        if list {
            for engine in engines {
                println!("{engine}");
            }
        } else {
            println!("{active}");
        }
    } else {
        eprintln!("fcitxd: unknown engine or invalid control response");
        std::process::exit(1);
    }
}

fn user_word_command() {
    use fcitx_ipc::{Request, Response};
    let mut args = std::env::args().skip(2);
    let action = args.next().unwrap_or_default();
    let mut client = fcitx_ipc::Client::connect().unwrap_or_else(|| {
        eprintln!("fcitxd: no running daemon");
        std::process::exit(1);
    });
    match action.as_str() {
        "add" | "remove" => {
            let (Some(engine), Some(code), Some(text), None) =
                (args.next(), args.next(), args.next(), args.next())
            else {
                help();
                std::process::exit(2);
            };
            let request = if action == "add" {
                Request::AddUserWord { engine, code, text }
            } else {
                Request::RemoveUserWord { engine, code, text }
            };
            let Some(responses) = client.request(&request) else {
                eprintln!("fcitxd: user-word request failed");
                std::process::exit(1);
            };
            match responses.first() {
                Some(Response::UserWordChanged {
                    changed,
                    error: None,
                }) => {
                    println!("{}", if *changed { "changed" } else { "unchanged" });
                }
                Some(Response::UserWordChanged {
                    error: Some(error), ..
                }) => {
                    eprintln!("fcitxd: {error}");
                    std::process::exit(1);
                }
                _ => {
                    eprintln!("fcitxd: invalid user-word response");
                    std::process::exit(1);
                }
            }
        }
        "list" if args.next().is_none() => {
            let mut offset = 0;
            loop {
                let Some(responses) =
                    client.request(&Request::ListUserWords { offset, limit: 100 })
                else {
                    eprintln!("fcitxd: user-word list failed");
                    std::process::exit(1);
                };
                let Some(Response::UserWords {
                    entries,
                    total,
                    offset: reply_offset,
                }) = responses.first()
                else {
                    eprintln!("fcitxd: invalid user-word list response");
                    std::process::exit(1);
                };
                if *reply_offset != offset {
                    eprintln!("fcitxd: invalid user-word list offset");
                    std::process::exit(1);
                }
                for entry in entries {
                    println!(
                        "{}\t{}\t{}\t{}",
                        entry.engine, entry.code, entry.text, entry.selections
                    );
                }
                offset += entries.len();
                if offset >= *total || entries.is_empty() {
                    break;
                }
            }
        }
        _ => {
            help();
            std::process::exit(2);
        }
    }
}

fn learning_command() {
    use fcitx_ipc::{Request, Response};
    let mut args = std::env::args().skip(2);
    if args.next().as_deref() != Some("clear") || args.next().is_some() {
        help();
        std::process::exit(2);
    }
    let mut client = fcitx_ipc::Client::connect().unwrap_or_else(|| {
        eprintln!("fcitxd: no running daemon");
        std::process::exit(1);
    });
    match client
        .request(&Request::ClearLearning {})
        .and_then(|responses| responses.into_iter().next())
    {
        Some(Response::LearningCleared { changed }) => {
            println!("{}", if changed { "changed" } else { "unchanged" });
        }
        _ => {
            eprintln!("fcitxd: learning clear failed");
            std::process::exit(1);
        }
    }
}

/// Reports where the candidate window is drawn for the registry
/// named by `WAYLAND_DISPLAY`. The strategy is a property of the
/// running compositor: it is stable for a running session and changes
/// when the compositor changes. The `@script` gate script records the
/// value as a contract and refuses to compare across targets.
#[cfg(feature = "wayland")]
fn strategy() {
    let Some(globals) = wayland_adapter::snapshot() else {
        eprintln!("fcitxd: no Wayland session reachable");
        std::process::exit(1);
    };
    let strategy = wayland_adapter::popup_strategy(&globals);
    println!("{}", strategy.name());
}

#[cfg(not(feature = "wayland"))]
fn strategy() {
    println!("client");
}

#[cfg(feature = "wayland")]
fn display() {
    match wayland_adapter::display::snapshot() {
        Ok(outputs) => {
            for output in outputs {
                println!("{}", output.description());
            }
        }
        Err(error) => {
            eprintln!("fcitxd: cannot read session outputs: {error}");
            std::process::exit(1);
        }
    }
}

#[cfg(not(feature = "wayland"))]
fn display() {
    eprintln!("fcitxd: this build has no display adapter");
    std::process::exit(1);
}

fn run() {
    #[cfg(feature = "wayland")]
    let result = fcitx_service::run(|config, engine, learning| {
        Box::new(wayland_adapter::WaylandFrontend::new(
            config, engine, learning,
        ))
    });
    #[cfg(not(feature = "wayland"))]
    let result = fcitx_service::run(|_, _, _| Box::new(fcitx_frontend::Headless));
    if let Err(error) = result {
        eprintln!("fcitxd: {error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    #[cfg(feature = "wayland")]
    fn probe_reports_the_client_module_path() {
        let globals = vec![
            "wl_compositor".to_string(),
            "xdg_wm_base".to_string(),
            "gtk_shell1".to_string(),
        ];
        assert_eq!(
            super::wayland_adapter::resolve(&globals),
            super::wayland_adapter::InputPath::ClientModules
        );
    }
}
