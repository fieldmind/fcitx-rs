//! Rust-owned IPC state behind the Qt 6 input-context ABI shim.

use std::ffi::{c_char, c_int, c_void, CStr, CString};

use fcitx_ipc::{Client, Request, Response};

pub struct PanelImage(fcitx_panel::Image);

/// Render the shared Rust panel into premultiplied ARGB32 pixels.
///
/// # Safety
/// All strings must be NUL-terminated; `candidates` must point to `count`
/// valid string pointers. The returned image must be freed once.
#[no_mangle]
pub unsafe extern "C" fn fcitx_qt6_panel_render(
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
    let visible_count = count.min(9);
    let mut labels = Vec::with_capacity(visible_count);
    for &pointer in unsafe { std::slice::from_raw_parts(candidates, visible_count) } {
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
/// `image` must be a live pointer returned by `fcitx_qt6_panel_render`.
#[no_mangle]
pub unsafe extern "C" fn fcitx_qt6_panel_pixels(image: *const PanelImage) -> *const u8 {
    unsafe { &*image }.0.pixels.as_ptr()
}

/// # Safety
/// `image` must be a live pointer returned by `fcitx_qt6_panel_render`.
#[no_mangle]
pub unsafe extern "C" fn fcitx_qt6_panel_width(image: *const PanelImage) -> c_int {
    unsafe { &*image }.0.width
}

/// # Safety
/// `image` must be a live pointer returned by `fcitx_qt6_panel_render`.
#[no_mangle]
pub unsafe extern "C" fn fcitx_qt6_panel_height(image: *const PanelImage) -> c_int {
    unsafe { &*image }.0.height
}

/// # Safety
/// `image` must be a live pointer returned by `fcitx_qt6_panel_render`.
#[no_mangle]
pub unsafe extern "C" fn fcitx_qt6_panel_stride(image: *const PanelImage) -> c_int {
    unsafe { &*image }.0.stride
}

/// Copies one candidate hit region in rendered pixel coordinates.
///
/// # Safety
/// `image` must be a live pointer returned by `fcitx_qt6_panel_render`, and
/// all four output pointers must be writable.
#[no_mangle]
pub unsafe extern "C" fn fcitx_qt6_panel_candidate_region(
    image: *const PanelImage,
    slot: usize,
    x: *mut c_int,
    y: *mut c_int,
    width: *mut c_int,
    height: *mut c_int,
) -> c_int {
    if image.is_null() || x.is_null() || y.is_null() || width.is_null() || height.is_null() {
        return 0;
    }
    let Some(region) = (unsafe { &*image }).0.candidate_regions.get(slot) else {
        return 0;
    };
    unsafe {
        *x = region.x;
        *y = region.y;
        *width = region.width;
        *height = region.height;
    }
    1
}

/// # Safety
/// `image` must be null or a live pointer returned by `fcitx_qt6_panel_render`.
#[no_mangle]
pub unsafe extern "C" fn fcitx_qt6_panel_free(image: *mut PanelImage) {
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

/// Open one daemon connection for this Qt input context.
#[no_mangle]
pub extern "C" fn fcitx_qt6_new() -> *mut Client {
    Client::connect().map_or(std::ptr::null_mut(), |client| {
        Box::into_raw(Box::new(client))
    })
}

/// Whether the connection points to the active daemon.
///
/// # Safety
/// `client` must be null or a live pointer returned by `fcitx_qt6_new`.
#[no_mangle]
pub unsafe extern "C" fn fcitx_qt6_is_current(client: *const Client) -> c_int {
    i32::from(!client.is_null() && unsafe { &*client }.connection_is_current())
}

/// Release a client connection once.
///
/// # Safety
/// `client` must be null or a live pointer returned by `fcitx_qt6_new`.
#[no_mangle]
pub unsafe extern "C" fn fcitx_qt6_free(client: *mut Client) {
    if !client.is_null() {
        drop(unsafe { Box::from_raw(client) });
    }
}

/// Perform one request and synchronously deliver its effects. Returns -1 on
/// transport failure, 0 for an unhandled key, and 1 for a handled key.
/// Non-key requests return 0 on success.
///
/// Op 0=hello, 1=focus, 2=unfocus, 3=key, 4=surround, 5=cursor,
/// 6=cancel-focus, 7=key-release, 8=select-candidate, 9=page-candidates,
/// 10=refresh, 11=set-output-height (in `y`).
/// `text` is UTF-8 and required for hello/surround/pointer actions.
///
/// # Safety
/// `client` and `callbacks` must be live pointers. Non-null `text` must be
/// NUL-terminated; `candidate_text` is required for candidate selection.
/// Callback strings are valid only until callback return.
#[no_mangle]
pub unsafe extern "C" fn fcitx_qt6_request(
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
        0 => Request::Hello {
            client: "qt6".into(),
            app_id: text_value(),
        },
        1 => Request::Focus {},
        2 => Request::Unfocus {},
        3 => Request::Key {
            keysym,
            modifiers,
            utf8: text_value(),
        },
        7 => Request::KeyRelease { keysym, modifiers },
        4 => {
            let Some(text) = text_value() else { return -1 };
            Request::Surround { text, cursor }
        }
        5 => Request::SetCursorRect {
            x,
            y,
            width,
            height,
        },
        6 => Request::CancelFocus {},
        8 => {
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
        9 => {
            let Some(input) = text_value() else { return -1 };
            Request::PageCandidates {
                forward: modifiers != 0,
                page_index: cursor,
                input,
            }
        }
        10 => Request::Refresh {},
        11 => Request::SetOutputHeight { logical_height: y },
        _ => return -1,
    };
    let Some(effects) = (unsafe { &mut *client }).request(&request) else {
        return -1;
    };
    let callbacks = unsafe { &*callbacks };
    let mut handled = false;
    let mut forwarded = false;
    for effect in effects {
        match effect {
            Response::Commit { text } => {
                let Ok(text) = CString::new(text) else {
                    return -1;
                };
                if let Some(callback) = callbacks.commit {
                    callback(user, text.as_ptr());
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
            } => {
                let (Ok(engine), Ok(input), Ok(preedit)) = (
                    CString::new(engine),
                    CString::new(input),
                    CString::new(preedit),
                ) else {
                    return -1;
                };
                let values: Option<Vec<_>> = candidates
                    .into_iter()
                    .map(|s| CString::new(s).ok())
                    .collect();
                let Some(values) = values else { return -1 };
                let pointers: Vec<_> = values.iter().map(|v| v.as_ptr()).collect();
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
            Response::EngineStatus { .. }
            | Response::UserWordChanged { .. }
            | Response::UserWords { .. }
            | Response::LearningCleared { .. }
            | Response::Ready { .. }
            | Response::Done => return -1,
        }
    }
    if op == 3 && forwarded {
        0
    } else if op == 3 && handled {
        1
    } else {
        0
    }
}
