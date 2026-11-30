//! Test helper: send simple physical key codes to a selected Wayland seat.
use std::io::Write;
use std::os::fd::AsFd;
use std::time::Duration;

use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::{wl_registry, wl_seat};
use wayland_client::{delegate_noop, Connection, Dispatch, QueueHandle};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1 as manager, zwp_virtual_keyboard_v1 as keyboard,
};
use xkbcommon::xkb;

struct State;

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
delegate_noop!(State: ignore wl_seat::WlSeat);
delegate_noop!(State: ignore manager::ZwpVirtualKeyboardManagerV1);
delegate_noop!(State: ignore keyboard::ZwpVirtualKeyboardV1);

fn keycode(ch: char) -> Option<u32> {
    Some(match ch {
        's' => 31,
        'z' => 44,
        'h' => 35,
        'i' => 23,
        'j' => 36,
        ',' => 51,
        '<' => 14, // Backspace in this test helper's input notation.
        ' ' => 57,
        ']' => 108, // Down: next candidate page.
        '[' => 103, // Up: previous candidate page.
        '1' => 2,
        '3' => 4,
        'a' => 30,
        'b' => 48,
        'c' => 46,
        _ => return None,
    })
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let index: usize = args.next().ok_or("seat index missing")?.parse()?;
    let text = args.next().ok_or("text missing")?;
    let connection = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<State>(&connection)?;
    let qh = queue.handle();
    let seats: Vec<_> = globals
        .contents()
        .clone_list()
        .into_iter()
        .filter(|global| global.interface == "wl_seat")
        .collect();
    let global = seats.get(index).ok_or("seat index unavailable")?;
    let seat = globals
        .registry()
        .bind::<wl_seat::WlSeat, _, _>(global.name, 1, &qh, ());
    let manager = globals.bind::<manager::ZwpVirtualKeyboardManagerV1, _, _>(&qh, 1..=1, ())?;
    let keyboard = manager.create_virtual_keyboard(&seat, &qh, ());
    let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    let keymap = xkb::Keymap::new_from_names(
        &context,
        "evdev",
        "pc105",
        "us",
        "",
        None,
        xkb::COMPILE_NO_FLAGS,
    )
    .ok_or("cannot build US keymap")?;
    let mut keymap_text = keymap
        .get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1)
        .into_bytes();
    keymap_text.push(0);
    let mut file = tempfile::tempfile()?;
    file.write_all(&keymap_text)?;
    keyboard.keymap(1, file.as_fd(), keymap_text.len() as u32);
    queue.roundtrip(&mut State)?;
    std::thread::sleep(Duration::from_millis(2500));
    for ch in text.chars() {
        if ch == '|' {
            let directory = std::env::var_os("FCITX_SEAT_BARRIER_DIR")
                .ok_or("seat barrier directory missing")?;
            let directory = std::path::PathBuf::from(directory);
            std::fs::write(directory.join(format!("seat-{index}.ready")), b"ready")?;
            let release = directory.join("continue");
            for _ in 0..100 {
                if release.exists() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            if !release.exists() {
                return Err("seat barrier timed out".into());
            }
            continue;
        }
        let code = keycode(ch).ok_or("unsupported test character")?;
        keyboard.key(0, code, 1);
        connection.flush()?;
        std::thread::sleep(Duration::from_millis(30));
        keyboard.key(0, code, 0);
        connection.flush()?;
        std::thread::sleep(Duration::from_millis(30));
    }
    queue.roundtrip(&mut State)?;
    Ok(())
}
