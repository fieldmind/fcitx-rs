//! Minimal text-input-v3 client for native input-method seat acceptance.
use std::io::Write;
use std::os::fd::AsFd;
use std::time::{Duration, Instant};

use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::{
    wl_buffer, wl_compositor, wl_registry, wl_seat, wl_shm, wl_shm_pool, wl_surface,
};
use wayland_client::{delegate_noop, Connection, Dispatch, QueueHandle};
use wayland_protocols::wp::text_input::zv3::client::{
    zwp_text_input_manager_v3 as text_manager, zwp_text_input_v3 as text_input,
};
use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};

struct State {
    surface: wl_surface::WlSurface,
    buffer: wl_buffer::WlBuffer,
    text_input: text_input::ZwpTextInputV3,
    surrounding_text: String,
    entered: bool,
    committed: String,
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
delegate_noop!(State: ignore wl_compositor::WlCompositor);
delegate_noop!(State: ignore wl_surface::WlSurface);
delegate_noop!(State: ignore wl_shm::WlShm);
delegate_noop!(State: ignore wl_shm_pool::WlShmPool);
delegate_noop!(State: ignore wl_buffer::WlBuffer);
delegate_noop!(State: ignore wl_seat::WlSeat);
delegate_noop!(State: ignore text_manager::ZwpTextInputManagerV3);

impl Dispatch<xdg_wm_base::XdgWmBase, ()> for State {
    fn event(
        _: &mut Self,
        wm_base: &xdg_wm_base::XdgWmBase,
        event: xdg_wm_base::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            wm_base.pong(serial);
        }
    }
}

impl Dispatch<xdg_surface::XdgSurface, ()> for State {
    fn event(
        state: &mut Self,
        xdg_surface: &xdg_surface::XdgSurface,
        event: xdg_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            xdg_surface.ack_configure(serial);
            state.surface.attach(Some(&state.buffer), 0, 0);
            state.surface.damage_buffer(0, 0, 320, 160);
            state.surface.commit();
        }
    }
}

impl Dispatch<xdg_toplevel::XdgToplevel, ()> for State {
    fn event(
        _: &mut Self,
        _: &xdg_toplevel::XdgToplevel,
        _: xdg_toplevel::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<text_input::ZwpTextInputV3, ()> for State {
    fn event(
        state: &mut Self,
        _: &text_input::ZwpTextInputV3,
        event: text_input::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            text_input::Event::Enter { .. } => {
                state.entered = true;
                state.text_input.enable();
                // UTF-8 byte offset 5 is after α (2 bytes) and 是 (3 bytes).
                state
                    .text_input
                    .set_surrounding_text(state.surrounding_text.clone(), 5, 5);
                state.text_input.set_cursor_rectangle(10, 10, 1, 20);
                state.text_input.commit();
            }
            text_input::Event::Leave { .. } => {
                state.text_input.disable();
                state.text_input.commit();
            }
            text_input::Event::CommitString { text: Some(text) } => {
                state.committed.push_str(&text);
            }
            _ => {}
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let index: usize = args.next().ok_or("seat index missing")?.parse()?;
    let expected = args.next().ok_or("expected text missing")?;
    let connection = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<State>(&connection)?;
    let qh = queue.handle();
    let seats: Vec<_> = globals
        .contents()
        .clone_list()
        .into_iter()
        .filter(|global| global.interface == "wl_seat")
        .collect();
    let seat_global = seats.get(index).ok_or("seat index unavailable")?;
    let seat = globals
        .registry()
        .bind::<wl_seat::WlSeat, _, _>(seat_global.name, 1, &qh, ());
    let compositor = globals.bind::<wl_compositor::WlCompositor, _, _>(&qh, 4..=4, ())?;
    let shm = globals.bind::<wl_shm::WlShm, _, _>(&qh, 1..=1, ())?;
    let wm_base = globals.bind::<xdg_wm_base::XdgWmBase, _, _>(&qh, 1..=1, ())?;
    let manager = globals.bind::<text_manager::ZwpTextInputManagerV3, _, _>(&qh, 1..=1, ())?;
    let surface = compositor.create_surface(&qh, ());
    let xdg_surface = wm_base.get_xdg_surface(&surface, &qh, ());
    let toplevel = xdg_surface.get_toplevel(&qh, ());
    toplevel.set_title(format!("fcitx-rs seat {index}"));
    let mut file = tempfile::tempfile()?;
    file.write_all(&vec![0xff; 320 * 160 * 4])?;
    let pool = shm.create_pool(file.as_fd(), 320 * 160 * 4, &qh, ());
    let buffer = pool.create_buffer(0, 320, 160, 320 * 4, wl_shm::Format::Argb8888, &qh, ());
    let text_input = manager.get_text_input(&seat, &qh, ());
    let mut state = State {
        surface,
        buffer,
        text_input,
        surrounding_text: format!("α是β{index}"),
        entered: false,
        committed: String::new(),
    };
    state.surface.commit();
    let timeout = std::env::var("FCITX_SEAT_CLIENT_TIMEOUT_SECS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(6)
        .clamp(1, 30);
    let deadline = Instant::now() + Duration::from_secs(timeout);
    while Instant::now() < deadline && state.committed != expected {
        queue.roundtrip(&mut state)?;
        std::thread::sleep(Duration::from_millis(30));
    }
    println!(
        "seat {index}: entered={} committed='{}' expected='{expected}'",
        state.entered, state.committed
    );
    if state.entered && state.committed == expected {
        Ok(())
    } else {
        Err("text-input-v3 acceptance failed".into())
    }
}
