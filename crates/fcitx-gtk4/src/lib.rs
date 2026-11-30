//! GTK4 input context hosted in an application process.
//!
//! GTK loads this library as a GIO input-method extension. Each text
//! field gets its own context and daemon connection, so focus and
//! composition cannot leak between fields.

use gtk4::glib::{self, prelude::*, translate::from_glib_borrow};

glib::wrapper! {
    /// The GTK input context backed by the fcitx-rs daemon.
    pub struct FcitxContext(ObjectSubclass<imp::FcitxContext>) @extends gtk4::IMContext;
}

mod imp {
    use std::cell::{Cell, RefCell};
    use std::time::Duration;

    use fcitx_core::modifiers;
    use fcitx_ipc::{Client, Request, Response};
    use gtk4::gdk;
    use gtk4::glib::{
        self,
        translate::{from_glib_borrow, IntoGlib, IntoGlibPtr},
    };
    use gtk4::prelude::*;
    use gtk4::subclass::prelude::*;

    #[derive(Default)]
    pub struct FcitxContext {
        client: RefCell<Option<Client>>,
        preedit: RefCell<String>,
        pending_commit: RefCell<Vec<String>>,
        cursor_chars: Cell<i32>,
        focused: Cell<bool>,
        popup: RefCell<Option<gtk4::Popover>>,
        caret: Cell<Option<gdk::Rectangle>>,
        refresh_timer: Cell<bool>,
        output_height: Cell<i32>,
        learning_enabled: Cell<Option<bool>>,
        notice_generation: Cell<u64>,
    }

    #[glib::object_subclass]
    #[object_subclass_dynamic]
    impl ObjectSubclass for FcitxContext {
        const NAME: &'static str = "FcitxRsGtk4Context";
        type Type = super::FcitxContext;
        type ParentType = gtk4::IMContext;

        fn class_init(klass: &mut Self::Class) {
            // GTK permits any of these output pointers to be null.
            // gtk-rs 0.11's default trampoline assumes all are present.
            unsafe {
                let raw = klass as *mut _ as *mut gtk4::ffi::GtkIMContextClass;
                (*raw).get_preedit_string = Some(preedit_string_nullable);
            }
        }
    }

    unsafe extern "C" fn preedit_string_nullable(
        context: *mut gtk4::ffi::GtkIMContext,
        text: *mut *mut libc::c_char,
        attrs: *mut *mut gtk4::pango::ffi::PangoAttrList,
        cursor: *mut libc::c_int,
    ) {
        let object: glib::translate::Borrowed<super::FcitxContext> =
            unsafe { from_glib_borrow(context.cast()) };
        let imp = object.imp();
        if !text.is_null() {
            let value: glib::GString = imp.preedit.borrow().as_str().into();
            unsafe { *text = value.into_glib_ptr() };
        }
        if !attrs.is_null() {
            unsafe { *attrs = gtk4::pango::AttrList::new().into_glib_ptr() };
        }
        if !cursor.is_null() {
            unsafe { *cursor = imp.cursor_chars.get() };
        }
    }

    impl ObjectImpl for FcitxContext {
        fn dispose(&self) {
            if let Some(popup) = self.popup.take() {
                popup.popdown();
                popup.unparent();
            }
        }
    }

    impl FcitxContext {
        fn sensitive(&self) -> bool {
            matches!(
                self.obj().input_purpose(),
                gtk4::InputPurpose::Password | gtk4::InputPurpose::Pin
            )
        }

        fn send(&self, request: &Request) -> Option<Vec<Response>> {
            let mut client = self.client.borrow_mut();
            if client
                .as_ref()
                .is_some_and(|client| !client.connection_is_current())
            {
                *client = None;
                self.output_height.set(0);
                self.learning_enabled.set(None);
            }
            if client.is_none() {
                *client = Client::connect();
                self.learning_enabled.set(None);
                if self.focused.get() && !matches!(request, Request::Focus {}) {
                    let result = client.as_mut()?.request(&Request::Focus {});
                    if result.is_none() {
                        *client = None;
                        return None;
                    }
                }
            }
            let enabled = !self.obj().input_hints().contains(gtk4::InputHints::PRIVATE);
            if self.learning_enabled.get() != Some(enabled) {
                if client
                    .as_mut()?
                    .request(&Request::SetLearningEnabled { enabled })
                    .is_none()
                {
                    *client = None;
                    return None;
                }
                self.learning_enabled.set(Some(enabled));
            }
            let result = client.as_mut()?.request(request);
            if result.is_none() {
                *client = None;
                self.learning_enabled.set(None);
            }
            result
        }

        fn monitor_height(&self) -> Option<i32> {
            self.popup
                .borrow()
                .as_ref()
                .and_then(|popup| popup.parent())
                .and_then(|widget| widget.native())
                .and_then(|native| native.surface())
                .and_then(|surface| surface.display().monitor_at_surface(&surface))
                .map(|monitor| monitor.geometry().height())
                .or_else(|| {
                    gdk::Display::default()?
                        .monitors()
                        .item(0)?
                        .downcast::<gdk::Monitor>()
                        .ok()
                        .map(|monitor| monitor.geometry().height())
                })
        }

        fn report_output_height(&self) -> bool {
            if !self
                .client
                .borrow()
                .as_ref()
                .is_some_and(Client::connection_is_current)
            {
                self.output_height.set(0);
            }
            let Some(height) = self.monitor_height().filter(|height| *height > 0) else {
                return true;
            };
            if self.output_height.get() == height {
                return true;
            }
            let Some(effects) = self.send(&Request::SetOutputHeight {
                logical_height: height,
            }) else {
                return false;
            };
            self.output_height.set(height);
            self.apply(effects);
            true
        }

        fn set_preedit(&self, text: &str, cursor_byte: usize) {
            let was_empty = self.preedit.borrow().is_empty();
            if was_empty && !text.is_empty() {
                self.obj().emit_by_name::<()>("preedit-start", &[]);
            }
            let mut cursor = cursor_byte.min(text.len());
            while !text.is_char_boundary(cursor) {
                cursor -= 1;
            }
            let cursor_chars = text[..cursor].chars().count() as i32;
            self.cursor_chars.set(cursor_chars);
            *self.preedit.borrow_mut() = text.to_owned();
            self.obj().emit_by_name::<()>("preedit-changed", &[]);
            if !was_empty && text.is_empty() {
                self.obj().emit_by_name::<()>("preedit-end", &[]);
            }
        }

        fn show_candidates(&self, panel: &fcitx_panel::Panel<'_>) {
            self.notice_generation
                .set(self.notice_generation.get().wrapping_add(1));
            let popup = self.popup.borrow();
            let Some(popup) = popup.as_ref() else {
                return;
            };
            if panel.candidates.is_empty() {
                popup.popdown();
                return;
            }
            let scale = popup.scale_factor().clamp(1, 8);
            let Ok(Some(image)) = fcitx_panel::render(panel, scale) else {
                popup.popdown();
                return;
            };
            let width = image.width / scale;
            let height = image.height / scale;
            let regions = image.candidate_regions.clone();
            let displayed_input = panel.input.to_owned();
            let scroll_input = displayed_input.clone();
            let displayed_page = panel.page_index;
            let displayed_candidates = panel.candidates.to_vec();
            let Ok(surface) = gtk4::cairo::ImageSurface::create_for_data(
                image.pixels,
                gtk4::cairo::Format::ARgb32,
                image.width,
                image.height,
                image.stride,
            ) else {
                popup.popdown();
                return;
            };
            surface.set_device_scale(scale as f64, scale as f64);
            let panel = gtk4::DrawingArea::new();
            panel.set_content_width(width);
            panel.set_content_height(height);
            panel.set_draw_func(move |_, cr, _, _| {
                if cr.set_source_surface(&surface, 0.0, 0.0).is_ok() {
                    let _ = cr.paint();
                }
            });
            let click = gtk4::GestureClick::new();
            click.set_button(1);
            let context = self.obj().downgrade();
            click.connect_pressed(move |_, presses, x, y| {
                if presses != 2 {
                    return;
                }
                let Some(context) = context.upgrade() else {
                    return;
                };
                let imp = context.imp();
                if !imp.focused.get() || imp.sensitive() {
                    return;
                }
                let Some(slot) = regions
                    .iter()
                    .position(|region| region.contains_logical(x, y, scale))
                else {
                    return;
                };
                let Some(text) = displayed_candidates.get(slot) else {
                    return;
                };
                if let Some(effects) = imp.send(&Request::SelectCandidate {
                    slot,
                    page_index: displayed_page,
                    input: displayed_input.clone(),
                    text: text.clone(),
                }) {
                    imp.apply(effects);
                }
            });
            panel.add_controller(click);
            let scroll =
                gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::VERTICAL);
            let context = self.obj().downgrade();
            scroll.connect_scroll(move |_, _, dy| {
                let Some(context) = context.upgrade() else {
                    return glib::Propagation::Proceed;
                };
                let imp = context.imp();
                if !imp.focused.get() || imp.sensitive() || dy == 0.0 {
                    return glib::Propagation::Proceed;
                }
                if let Some(effects) = imp.send(&Request::PageCandidates {
                    forward: dy > 0.0,
                    page_index: displayed_page,
                    input: scroll_input.clone(),
                }) {
                    imp.apply(effects);
                    glib::Propagation::Stop
                } else {
                    glib::Propagation::Proceed
                }
            });
            panel.add_controller(scroll);
            popup.set_child(Some(&panel));
            popup.set_pointing_to(self.caret.get().as_ref());
            popup.popup();
            if !self.refresh_timer.replace(true) {
                let context = self.obj().downgrade();
                glib::timeout_add_local(Duration::from_millis(150), move || {
                    let Some(context) = context.upgrade() else {
                        return glib::ControlFlow::Break;
                    };
                    let imp = context.imp();
                    let visible = imp
                        .popup
                        .borrow()
                        .as_ref()
                        .is_some_and(|popup| popup.is_visible());
                    if !imp.focused.get() || !visible || imp.sensitive() {
                        imp.refresh_timer.set(false);
                        return glib::ControlFlow::Break;
                    }
                    if !imp
                        .client
                        .borrow()
                        .as_ref()
                        .is_some_and(Client::connection_is_current)
                    {
                        imp.set_preedit("", 0);
                        imp.hide_candidates();
                        imp.refresh_timer.set(false);
                        return glib::ControlFlow::Break;
                    }
                    if !imp.report_output_height() {
                        imp.set_preedit("", 0);
                        imp.hide_candidates();
                        imp.refresh_timer.set(false);
                        return glib::ControlFlow::Break;
                    }
                    let Some(effects) = imp.send(&Request::Refresh {}) else {
                        imp.set_preedit("", 0);
                        imp.hide_candidates();
                        imp.refresh_timer.set(false);
                        return glib::ControlFlow::Break;
                    };
                    imp.apply(effects);
                    if imp
                        .popup
                        .borrow()
                        .as_ref()
                        .is_some_and(|popup| popup.is_visible())
                    {
                        glib::ControlFlow::Continue
                    } else {
                        imp.refresh_timer.set(false);
                        glib::ControlFlow::Break
                    }
                });
            }
        }

        fn hide_candidates(&self) {
            self.notice_generation
                .set(self.notice_generation.get().wrapping_add(1));
            if let Some(popup) = self.popup.borrow().as_ref() {
                popup.popdown();
            }
        }

        fn show_source_notice(&self, engine: &str, theme: &str, font_size: u8) {
            if !self.focused.get() || self.sensitive() {
                return;
            }
            let popup = self.popup.borrow();
            let Some(popup) = popup.as_ref() else {
                return;
            };
            let scale = popup.scale_factor().clamp(1, 8);
            let Ok(image) = fcitx_panel::render_source_notice(
                engine,
                fcitx_panel::appearance(theme, font_size),
                scale,
            ) else {
                return;
            };
            let width = image.width / scale;
            let height = image.height / scale;
            let Ok(surface) = gtk4::cairo::ImageSurface::create_for_data(
                image.pixels,
                gtk4::cairo::Format::ARgb32,
                image.width,
                image.height,
                image.stride,
            ) else {
                return;
            };
            surface.set_device_scale(scale as f64, scale as f64);
            let panel = gtk4::DrawingArea::new();
            panel.set_content_width(width);
            panel.set_content_height(height);
            panel.set_draw_func(move |_, cr, _, _| {
                if cr.set_source_surface(&surface, 0.0, 0.0).is_ok() {
                    let _ = cr.paint();
                }
            });
            popup.set_child(Some(&panel));
            popup.set_pointing_to(self.caret.get().as_ref());
            popup.popup();
            let generation = self.notice_generation.get().wrapping_add(1);
            self.notice_generation.set(generation);
            let context = self.obj().downgrade();
            glib::timeout_add_local(Duration::from_millis(900), move || {
                if let Some(context) = context.upgrade() {
                    let imp = context.imp();
                    if imp.notice_generation.get() == generation {
                        imp.hide_candidates();
                    }
                }
                glib::ControlFlow::Break
            });
        }

        fn apply(&self, effects: Vec<Response>) -> bool {
            let mut handled = false;
            let mut forwarded = false;
            for effect in effects {
                match effect {
                    Response::Commit { text } => {
                        self.obj().emit_by_name::<()>("commit", &[&text]);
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
                        self.set_preedit(&preedit, cursor_byte);
                        self.show_candidates(&fcitx_panel::Panel {
                            engine: &engine,
                            input: &input,
                            candidates: &candidates,
                            page_index,
                            page_count,
                            selected_slot,
                            vertical_candidates,
                            appearance: fcitx_panel::appearance(&theme, font_size),
                        });
                        handled = true;
                    }
                    Response::Hide => {
                        self.set_preedit("", 0);
                        self.hide_candidates();
                        handled = true;
                    }
                    Response::SourceChanged {
                        engine,
                        theme,
                        font_size,
                    } => {
                        self.show_source_notice(&engine, &theme, font_size);
                        handled = true;
                    }
                    Response::ForwardKey => forwarded = true,
                    Response::Ready { .. }
                    | Response::EngineStatus { .. }
                    | Response::UserWordChanged { .. }
                    | Response::UserWords { .. }
                    | Response::LearningCleared { .. }
                    | Response::Done => {}
                }
            }
            handled && !forwarded
        }
    }

    impl IMContextImpl for FcitxContext {
        fn filter_keypress(&self, event: &gdk::Event) -> bool {
            if !self.focused.get() {
                return false;
            }
            let Some(key) = event.downcast_ref::<gdk::KeyEvent>() else {
                return false;
            };
            if event.event_type() == gdk::EventType::KeyRelease {
                let keysym = key.keyval().into_glib();
                if !self.sensitive() && (keysym == 0xffe1 || keysym == 0xffe2) {
                    if let Some(effects) = self.send(&Request::KeyRelease {
                        keysym,
                        modifiers: 0,
                    }) {
                        self.apply(effects);
                    }
                }
                return false;
            }
            if event.event_type() != gdk::EventType::KeyPress {
                return false;
            }
            let state = event.modifier_state();
            if self.sensitive() {
                self.pending_commit.borrow_mut().clear();
                self.client.borrow_mut().take();
                self.set_preedit("", 0);
                self.hide_candidates();
                if !state.intersects(
                    gdk::ModifierType::CONTROL_MASK
                        | gdk::ModifierType::ALT_MASK
                        | gdk::ModifierType::SUPER_MASK,
                ) {
                    if let Some(ch) = key.keyval().to_unicode().filter(|ch| !ch.is_control()) {
                        self.obj().emit_by_name::<()>("commit", &[&ch.to_string()]);
                        return true;
                    }
                }
                return false;
            }
            for text in self.pending_commit.take() {
                self.obj().emit_by_name::<()>("commit", &[&text]);
            }
            let mut mods = 0;
            if state.contains(gdk::ModifierType::SHIFT_MASK) {
                mods |= modifiers::SHIFT;
            }
            if state.contains(gdk::ModifierType::LOCK_MASK) {
                mods |= modifiers::CAPS_LOCK;
            }
            if state.contains(gdk::ModifierType::CONTROL_MASK) {
                mods |= modifiers::CTRL;
            }
            if state.contains(gdk::ModifierType::ALT_MASK) {
                mods |= modifiers::ALT;
            }
            if state.contains(gdk::ModifierType::SUPER_MASK) {
                mods |= modifiers::SUPER;
            }
            self.obj().emit_by_name::<bool>("retrieve-surrounding", &[]);
            let request = Request::Key {
                keysym: key.keyval().into_glib(),
                modifiers: mods,
                utf8: key.keyval().to_unicode().map(|ch| ch.to_string()),
            };
            let effects = if self.report_output_height() {
                self.send(&request)
            } else {
                None
            };
            let Some(effects) = effects else {
                self.set_preedit("", 0);
                self.hide_candidates();
                if !state.intersects(
                    gdk::ModifierType::CONTROL_MASK
                        | gdk::ModifierType::ALT_MASK
                        | gdk::ModifierType::SUPER_MASK,
                ) {
                    if let Some(ch) = key.keyval().to_unicode().filter(|ch| !ch.is_control()) {
                        self.obj().emit_by_name::<()>("commit", &[&ch.to_string()]);
                        return true;
                    }
                }
                return false;
            };
            let forwarded = effects
                .iter()
                .any(|effect| matches!(effect, Response::ForwardKey));
            let handled = self.apply(effects);
            if forwarded && mods & (modifiers::CTRL | modifiers::ALT | modifiers::SUPER) == 0 {
                if let Some(ch) = key.keyval().to_unicode().filter(|ch| !ch.is_control()) {
                    self.obj().emit_by_name::<()>("commit", &[&ch.to_string()]);
                    return true;
                }
            }
            handled
        }

        fn focus_in(&self) {
            self.focused.set(true);
            if self.sensitive() {
                self.pending_commit.borrow_mut().clear();
                self.client.borrow_mut().take();
                return;
            }
            if let Some(effects) = self.send(&Request::Focus {}) {
                self.apply(effects);
                self.report_output_height();
            }
        }

        fn focus_out(&self) {
            let open_preedit = self.preedit.borrow().clone();
            let effects = if self.client.borrow().is_some() {
                self.send(&Request::Unfocus {}).unwrap_or_default()
            } else {
                Vec::new()
            };
            self.focused.set(false);
            self.set_preedit("", 0);
            self.hide_candidates();
            // GTK4 can report a window as active during focus_out even when
            // Mutter is deactivating it. Check after that transition settles.
            let context = self.obj().downgrade();
            glib::timeout_add_local_once(Duration::from_millis(30), move || {
                let Some(context) = context.upgrade() else {
                    return;
                };
                let imp = context.imp();
                let window_active = imp
                    .popup
                    .borrow()
                    .as_ref()
                    .and_then(|popup| popup.parent())
                    .and_then(|widget| widget.root())
                    .and_then(|root| root.downcast::<gtk4::Window>().ok())
                    .is_some_and(|window| window.is_active());
                let mut received_commit = false;
                if window_active {
                    imp.apply(effects);
                } else {
                    let mut pending = imp.pending_commit.borrow_mut();
                    let remaining = effects
                        .into_iter()
                        .filter(|effect| {
                            if let Response::Commit { text } = effect {
                                received_commit = true;
                                pending.push(text.clone());
                                false
                            } else {
                                true
                            }
                        })
                        .collect();
                    drop(pending);
                    imp.apply(remaining);
                }
                if !window_active && !received_commit && !open_preedit.is_empty() {
                    imp.pending_commit.borrow_mut().push(open_preedit);
                    // A newer client may have claimed daemon focus already.
                    let _ = imp.send(&Request::CancelFocus {});
                }
            });
        }

        fn reset(&self) {
            self.set_preedit("", 0);
            self.hide_candidates();
            if self.focused.get() && !self.sensitive() {
                let _ = self.send(&Request::CancelFocus {});
                let _ = self.send(&Request::Focus {});
            }
        }

        fn set_cursor_location(&self, area: &gdk::Rectangle) {
            if self.sensitive() {
                return;
            }
            self.caret.set(Some(*area));
            if let Some(popup) = self.popup.borrow().as_ref() {
                popup.set_pointing_to(Some(area));
            }
            let _ = self.send(&Request::SetCursorRect {
                x: area.x(),
                y: area.y(),
                width: area.width(),
                height: area.height(),
            });
        }

        fn set_client_widget<P: IsA<gtk4::Widget>>(&self, widget: Option<&P>) {
            if let Some(popup) = self.popup.take() {
                popup.popdown();
                popup.unparent();
            }
            if let Some(widget) = widget {
                let popup = gtk4::Popover::new();
                static PANEL_CSS: std::sync::Once = std::sync::Once::new();
                PANEL_CSS.call_once(|| {
                    let provider = gtk4::CssProvider::new();
                    provider.load_from_bytes(&glib::Bytes::from_static(
                        b"popover.fcitx-rs-panel > contents { background: transparent; border: none; box-shadow: none; padding: 0; margin: 0; }",
                    ));
                    gtk4::style_context_add_provider_for_display(
                        &widget.display(), &provider, gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
                    );
                });
                popup.add_css_class("fcitx-rs-panel");
                popup.set_has_arrow(false);
                popup.set_autohide(false);
                popup.set_position(gtk4::PositionType::Bottom);
                popup.set_parent(widget);
                popup.set_pointing_to(self.caret.get().as_ref());
                *self.popup.borrow_mut() = Some(popup);
            }
            self.parent_set_client_widget(widget);
        }

        fn set_surrounding_with_selection(&self, text: &str, cursor_index: i32, _: i32) {
            if self.sensitive() {
                return;
            }
            let cursor = cursor_index.max(0) as usize;
            if text.is_char_boundary(cursor) {
                let _ = self.send(&Request::Surround {
                    text: text.to_owned(),
                    cursor,
                });
            }
        }
    }
}

/// GTK's GIO loader calls this hook with its module. Registering a
/// concrete `GtkIMContext` type makes `GTK_IM_MODULE=fcitx-rs` usable.
#[no_mangle]
pub extern "C" fn g_io_fcitx_gtk4_load(module: *mut gtk4::gio::ffi::GIOModule) {
    let module: glib::translate::Borrowed<glib::TypeModule> =
        unsafe { from_glib_borrow(module.cast()) };
    if !imp::FcitxContext::on_implementation_load(&module) {
        return;
    }
    let _ = gtk4::gio::IOExtensionPoint::implement(
        "gtk-im-module",
        FcitxContext::static_type(),
        "fcitx-rs",
        10,
    );
}

/// GTK's GIO loader unload hook.
#[no_mangle]
pub extern "C" fn g_io_fcitx_gtk4_unload(module: *mut gtk4::gio::ffi::GIOModule) {
    let module: glib::translate::Borrowed<glib::TypeModule> =
        unsafe { from_glib_borrow(module.cast()) };
    imp::FcitxContext::on_implementation_unload(&module);
}
