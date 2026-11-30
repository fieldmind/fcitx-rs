//! Compositor output modes, independent of desktop settings or toolkit APIs.

use std::collections::HashMap;

use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::{wl_output, wl_registry};
use wayland_client::{Connection, Dispatch};
use wayland_protocols::xdg::xdg_output::zv1::client::{zxdg_output_manager_v1, zxdg_output_v1};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LogicalGeometry {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    pub id: u32,
    pub name: String,
    /// Current compositor mode in physical pixels.
    pub width: i32,
    pub height: i32,
    /// Integer buffer scale advertised by wl_output.
    pub scale: i32,
    /// Compositor layout in logical coordinates, when xdg-output is available.
    pub logical: Option<LogicalGeometry>,
}

impl Output {
    pub fn description(&self) -> String {
        let base = format!(
            "{} {}x{} scale {}",
            self.name, self.width, self.height, self.scale
        );
        match self.logical {
            Some(logical) => format!(
                "{base} logical {}x{} at {},{}",
                logical.width, logical.height, logical.x, logical.y
            ),
            None => base,
        }
    }
}

#[derive(Default)]
struct State {
    outputs: HashMap<u32, Output>,
    logical_positions: HashMap<u32, (i32, i32)>,
    logical_sizes: HashMap<u32, (i32, i32)>,
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &wayland_client::QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_output::WlOutput, u32> for State {
    fn event(
        state: &mut Self,
        _: &wl_output::WlOutput,
        event: wl_output::Event,
        id: &u32,
        _: &Connection,
        _: &wayland_client::QueueHandle<Self>,
    ) {
        let Some(output) = state.outputs.get_mut(id) else {
            return;
        };
        match event {
            wl_output::Event::Mode {
                flags,
                width,
                height,
                ..
            } if u32::from(flags) & 1 != 0 => {
                output.width = width;
                output.height = height;
            }
            wl_output::Event::Scale { factor } => output.scale = factor.max(1),
            wl_output::Event::Name { name } => output.name = name,
            _ => {}
        }
    }
}

impl Dispatch<zxdg_output_manager_v1::ZxdgOutputManagerV1, ()> for State {
    fn event(
        _: &mut Self,
        _: &zxdg_output_manager_v1::ZxdgOutputManagerV1,
        _: zxdg_output_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &wayland_client::QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<zxdg_output_v1::ZxdgOutputV1, u32> for State {
    fn event(
        state: &mut Self,
        _: &zxdg_output_v1::ZxdgOutputV1,
        event: zxdg_output_v1::Event,
        id: &u32,
        _: &Connection,
        _: &wayland_client::QueueHandle<Self>,
    ) {
        match event {
            zxdg_output_v1::Event::LogicalPosition { x, y } => {
                state.logical_positions.insert(*id, (x, y));
            }
            zxdg_output_v1::Event::LogicalSize { width, height } if width > 0 && height > 0 => {
                state.logical_sizes.insert(*id, (width, height));
            }
            zxdg_output_v1::Event::Name { name } => {
                if let Some(output) = state.outputs.get_mut(id) {
                    output.name = name;
                }
            }
            _ => {}
        }
    }
}

/// Reads current physical modes directly from the session compositor.
pub fn snapshot() -> Result<Vec<Output>, String> {
    let connection = Connection::connect_to_env().map_err(|e| e.to_string())?;
    let (globals, mut queue) =
        registry_queue_init::<State>(&connection).map_err(|e| e.to_string())?;
    let qh = queue.handle();
    let mut state = State::default();
    let available = globals.contents().clone_list();
    let manager = available
        .iter()
        .find(|global| global.interface == "zxdg_output_manager_v1")
        .map(|global| {
            globals
                .registry()
                .bind::<zxdg_output_manager_v1::ZxdgOutputManagerV1, _, _>(
                    global.name,
                    global.version.min(3),
                    &qh,
                    (),
                )
        });
    let bound: Vec<_> = available
        .into_iter()
        .filter(|global| global.interface == "wl_output")
        .map(|global| {
            let id = global.name;
            state.outputs.insert(
                id,
                Output {
                    id,
                    name: format!("output-{id}"),
                    width: 0,
                    height: 0,
                    scale: 1,
                    logical: None,
                },
            );
            (
                id,
                globals.registry().bind::<wl_output::WlOutput, _, _>(
                    id,
                    global.version.min(4),
                    &qh,
                    id,
                ),
            )
        })
        .collect();
    let _logical: Vec<_> = if let Some(manager) = &manager {
        bound
            .iter()
            .map(|(id, output)| manager.get_xdg_output(output, &qh, *id))
            .collect()
    } else {
        Vec::new()
    };
    queue.roundtrip(&mut state).map_err(|e| e.to_string())?;
    for (id, output) in &mut state.outputs {
        if let (Some(&(x, y)), Some(&(width, height))) =
            (state.logical_positions.get(id), state.logical_sizes.get(id))
        {
            output.logical = Some(LogicalGeometry {
                x,
                y,
                width,
                height,
            });
        }
    }
    let mut outputs: Vec<_> = state.outputs.into_values().collect();
    outputs.sort_by_key(|output| output.id);
    Ok(outputs)
}
