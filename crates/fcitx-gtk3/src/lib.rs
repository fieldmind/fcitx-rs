//! GTK3 module ABI and Rust IPC bridge.
//!
//! The small C shim registers a GTK3 `GtkIMContext` subclass and owns
//! GTK objects. Key processing and composition remain in the Rust
//! daemon; this bridge carries typed requests and effects across the
//! toolkit ABI boundary.

use std::ffi::{c_char, c_int, c_void, CStr, CString};

use fcitx_ipc::{Client, Request, Response};

pub struct PanelImage(fcitx_panel::Image);

/// Render the shared Rust candidate panel for the GTK-owned popover.
///
/// # Safety
/// Strings must be NUL-terminated. `candidates` must point to `count`
/// valid string pointers. Free the returned image exactly once.
#[no_mangle]
pub unsafe extern "C" fn fcitx_rs_panel_render(
    engine: *const c_char,
    input: *const c_char,
    candidates: *const *const c_char,
    count: usize,
    page_index: usize,
    page_count: usize,
    selected_slot: usize,
    vertical_candidates: c_int,
    theme: c_int,
    font_size: c_int,
    scale: c_int,
) -> *mut PanelImage {
    if engine.is_null() || input.is_null() || candidates.is_null() || count == 0 {
        return std::ptr::null_mut();
    }
    let Some(engine) = (unsafe { CStr::from_ptr(engine) }).to_str().ok() else {
        return std::ptr::null_mut();
    };
    let Some(input) = (unsafe { CStr::from_ptr(input) }).to_str().ok() else {
        return std::ptr::null_mut();
    };
    let mut labels = Vec::with_capacity(count.min(9));
    for &pointer in unsafe { std::slice::from_raw_parts(candidates, count.min(9)) } {
        if pointer.is_null() {
            return std::ptr::null_mut();
        }
        let Some(label) = (unsafe { CStr::from_ptr(pointer) }).to_str().ok() else {
            return std::ptr::null_mut();
        };
        labels.push(label.to_owned());
    }
    let rendered = if page_count == 0 {
        fcitx_panel::render_source_notice(
            engine,
            fcitx_panel::appearance(
                if theme == 1 { "dark" } else { "light" },
                u8::try_from(font_size).unwrap_or(18),
            ),
            scale,
        )
        .map(Some)
    } else {
        fcitx_panel::render(
            &fcitx_panel::Panel {
                engine,
                input,
                candidates: &labels,
                page_index,
                page_count,
                selected_slot,
                vertical_candidates: vertical_candidates != 0,
                appearance: fcitx_panel::appearance(
                    if theme == 1 { "dark" } else { "light" },
                    u8::try_from(font_size).unwrap_or(18),
                ),
            },
            scale,
        )
    };
    match rendered {
        Ok(Some(image)) => Box::into_raw(Box::new(PanelImage(image))),
        _ => std::ptr::null_mut(),
    }
}

/// # Safety
/// `image` must be a live pointer returned by `fcitx_rs_panel_render`.
#[no_mangle]
pub unsafe extern "C" fn fcitx_rs_panel_pixels(image: *const PanelImage) -> *const u8 {
    unsafe { &*image }.0.pixels.as_ptr()
}

/// # Safety
/// `image` must be a live pointer returned by `fcitx_rs_panel_render`.
#[no_mangle]
pub unsafe extern "C" fn fcitx_rs_panel_width(image: *const PanelImage) -> c_int {
    unsafe { &*image }.0.width
}

/// # Safety
/// `image` must be a live pointer returned by `fcitx_rs_panel_render`.
#[no_mangle]
pub unsafe extern "C" fn fcitx_rs_panel_height(image: *const PanelImage) -> c_int {
    unsafe { &*image }.0.height
}

/// # Safety
/// `image` must be a live pointer returned by `fcitx_rs_panel_render`.
#[no_mangle]
pub unsafe extern "C" fn fcitx_rs_panel_stride(image: *const PanelImage) -> c_int {
    unsafe { &*image }.0.stride
}

/// Returns the candidate slot at logical popup coordinates, or -1.
///
/// # Safety
/// `image` must be a live pointer returned by `fcitx_rs_panel_render`.
#[no_mangle]
pub unsafe extern "C" fn fcitx_rs_panel_candidate_at(
    image: *const PanelImage,
    x: f64,
    y: f64,
    scale: c_int,
) -> c_int {
    if image.is_null() {
        return -1;
    }
    unsafe { &*image }
        .0
        .candidate_at(x, y, scale)
        .and_then(|slot| c_int::try_from(slot).ok())
        .unwrap_or(-1)
}

/// # Safety
/// `image` must be null or a live pointer returned by `fcitx_rs_panel_render`.
#[no_mangle]
pub unsafe extern "C" fn fcitx_rs_panel_free(image: *mut PanelImage) {
    if !image.is_null() {
        drop(unsafe { Box::from_raw(image) });
    }
}

#[repr(C)]
pub struct Callbacks {
    commit: Option<extern "C" fn(*mut c_void, *const c_char)>,
    update: Option<UpdateCallback>,
    hide: Option<extern "C" fn(*mut c_void)>,
}

type UpdateCallback = extern "C" fn(
    *mut c_void,
    *const c_char,
    *const c_char,
    *const *const c_char,
    usize,
    *const c_char,
    usize,
    usize,
    usize,
    usize,
    c_int,
    c_int,
    c_int,
);

unsafe extern "C" {
    fn fcitx_gtk3_module_init(module: *mut c_void);
    fn fcitx_gtk3_module_list(
        contexts: *mut *const *const gtk_sys::GtkIMContextInfo,
        count: *mut libc::c_uint,
    );
    fn fcitx_gtk3_module_create(id: *const c_char) -> *mut gtk_sys::GtkIMContext;
}

/// GTK3's loader passes a `GTypeModule` and expects no return value.
///
/// # Safety
/// `module` must be GTK's live `GTypeModule` for this load call.
#[no_mangle]
pub unsafe extern "C" fn im_module_init(module: *mut c_void) {
    unsafe { fcitx_gtk3_module_init(module) }
}

/// GTK3's loader reads the static context metadata through two output
/// pointers. The C shim owns those process-lifetime strings.
///
/// # Safety
/// Both output pointers must be writable when non-null.
#[no_mangle]
pub unsafe extern "C" fn im_module_list(
    contexts: *mut *const *const gtk_sys::GtkIMContextInfo,
    count: *mut libc::c_uint,
) {
    unsafe { fcitx_gtk3_module_list(contexts, count) }
}

/// GTK3 creates one context for each text field.
///
/// # Safety
/// `id` must be a valid NUL-terminated context identifier.
#[no_mangle]
pub unsafe extern "C" fn im_module_create(id: *const c_char) -> *mut gtk_sys::GtkIMContext {
    unsafe { fcitx_gtk3_module_create(id) }
}

/// GTK3's process-lifetime unload hook.
#[no_mangle]
pub extern "C" fn im_module_exit() {}

/// Opens an independent daemon connection for one GTK input context.
#[no_mangle]
pub extern "C" fn fcitx_rs_client_new() -> *mut Client {
    Client::connect().map_or(std::ptr::null_mut(), |client| {
        Box::into_raw(Box::new(client))
    })
}

/// Reports whether this connection still belongs to the advertised daemon.
///
/// # Safety
/// `client` must be a live pointer returned by `fcitx_rs_client_new`.
#[no_mangle]
pub unsafe extern "C" fn fcitx_rs_client_is_current(client: *const Client) -> c_int {
    i32::from(!client.is_null() && unsafe { &*client }.connection_is_current())
}

/// Frees the connection when GTK destroys the input context.
///
/// # Safety
/// `client` must be a non-null pointer returned by `fcitx_rs_client_new`
/// and must be freed exactly once.
#[no_mangle]
pub unsafe extern "C" fn fcitx_rs_client_free(client: *mut Client) {
    if !client.is_null() {
        drop(unsafe { Box::from_raw(client) });
    }
}

/// Processes one GTK3 request. Returns 1 when the key was handled,
/// 0 when it must pass through, and -1 on transport failure.
///
/// # Safety
/// `client` and `callbacks` must be live pointers supplied by the C
/// module. Non-null `text` and `candidate_text` must point to
/// NUL-terminated strings.
#[no_mangle]
pub unsafe extern "C" fn fcitx_rs_client_request(
    client: *mut Client,
    op: c_int,
    keysym: u32,
    modifiers: u32,
    text: *const c_char,
    candidate_text: *const c_char,
    cursor: usize,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    callbacks: *const Callbacks,
    user: *mut c_void,
) -> c_int {
    if client.is_null() || callbacks.is_null() {
        return -1;
    }
    let text_value = || {
        if text.is_null() {
            None
        } else {
            unsafe { CStr::from_ptr(text) }
                .to_str()
                .ok()
                .map(str::to_owned)
        }
    };
    let request = match op {
        0 => Request::Focus {},
        1 => Request::Unfocus {},
        2 => Request::Key {
            keysym,
            modifiers,
            utf8: text_value(),
        },
        3 => Request::SetCursorRect {
            x,
            y,
            width,
            height,
        },
        4 => {
            let Some(text) = text_value() else {
                return -1;
            };
            Request::Surround { text, cursor }
        }
        5 => Request::CancelFocus {},
        6 => Request::KeyRelease { keysym, modifiers },
        7 => {
            let (Some(input), Some(candidate)) = (
                text_value(),
                (!candidate_text.is_null())
                    .then(|| unsafe { CStr::from_ptr(candidate_text) }.to_str().ok())
                    .flatten(),
            ) else {
                return -1;
            };
            Request::SelectCandidate {
                slot: keysym as usize,
                page_index: cursor,
                input,
                text: candidate.to_owned(),
            }
        }
        8 => {
            let Some(input) = text_value() else {
                return -1;
            };
            Request::PageCandidates {
                forward: modifiers != 0,
                page_index: cursor,
                input,
            }
        }
        9 => Request::Refresh {},
        10 => Request::SetOutputHeight { logical_height: y },
        _ => return -1,
    };
    let forward_text = (op == 2 && modifiers & (0x4 | 0x8 | 0x40) == 0)
        .then(text_value)
        .flatten()
        .filter(|text| !text.is_empty() && text.chars().all(|ch| !ch.is_control()));
    let Some(effects) = (unsafe { &mut *client }).request(&request) else {
        return -1;
    };
    let callbacks = unsafe { &*callbacks };
    let mut handled = false;
    let mut forwarded = false;
    for effect in effects {
        match effect {
            Response::Commit { text } => {
                let Ok(value) = CString::new(text) else {
                    return -1;
                };
                if let Some(callback) = callbacks.commit {
                    callback(user, value.as_ptr());
                }
                handled = true;
            }
            Response::Update {
                engine,
                input,
                preedit,
                candidates,
                cursor_byte,
                page_index,
                page_count,
                selected_slot,
                vertical_candidates,
                theme,
                font_size,
                ..
            } => {
                let Ok(engine) = CString::new(engine) else {
                    return -1;
                };
                let Ok(preedit) = CString::new(preedit) else {
                    return -1;
                };
                let Ok(input) = CString::new(input) else {
                    return -1;
                };
                let mut values = Vec::with_capacity(candidates.len());
                for candidate in candidates {
                    let Ok(value) = CString::new(candidate) else {
                        return -1;
                    };
                    values.push(value);
                }
                let pointers: Vec<*const c_char> = values.iter().map(|v| v.as_ptr()).collect();
                if let Some(callback) = callbacks.update {
                    callback(
                        user,
                        preedit.as_ptr(),
                        input.as_ptr(),
                        pointers.as_ptr(),
                        pointers.len(),
                        engine.as_ptr(),
                        page_index,
                        page_count,
                        selected_slot,
                        cursor_byte,
                        i32::from(vertical_candidates),
                        i32::from(theme == "dark"),
                        i32::from(font_size),
                    );
                }
                handled = true;
            }
            Response::Hide => {
                if let Some(callback) = callbacks.hide {
                    callback(user);
                }
                handled = true;
            }
            Response::SourceChanged {
                engine,
                theme,
                font_size,
            } => {
                let Ok(engine_id) = CString::new(engine) else {
                    return -1;
                };
                let empty = CString::new("").expect("empty C string");
                let pointer = [engine_id.as_ptr()];
                if let Some(callback) = callbacks.update {
                    callback(
                        user,
                        empty.as_ptr(),
                        empty.as_ptr(),
                        pointer.as_ptr(),
                        1,
                        engine_id.as_ptr(),
                        0,
                        0,
                        0,
                        0,
                        0,
                        i32::from(theme == "dark"),
                        i32::from(font_size),
                    );
                }
                handled = true;
            }
            Response::ForwardKey => forwarded = true,
            Response::Ready { .. }
            | Response::EngineStatus { .. }
            | Response::UserWordChanged { .. }
            | Response::UserWords { .. }
            | Response::LearningCleared { .. }
            | Response::Done => return -1,
        }
    }
    if forwarded {
        if let (Some(text), Some(callback)) = (&forward_text, callbacks.commit) {
            let Ok(value) = CString::new(text.as_str()) else {
                return -1;
            };
            callback(user, value.as_ptr());
            return 1;
        }
        return 0;
    }
    i32::from(handled)
}
