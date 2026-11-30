#include <gtk/gtk.h>
#include <gdk/gdkwayland.h>
#include <stdint.h>
#include <stddef.h>
#include <string.h>

typedef struct FcitxClient FcitxClient;
typedef struct {
    void (*commit)(void *, const char *);
    void (*update)(void *, const char *, const char *, const char *const *, size_t,
                   const char *, size_t, size_t, size_t, size_t, int, int, int);
    void (*hide)(void *);
} FcitxCallbacks;

extern FcitxClient *fcitx_rs_client_new(void);
extern int fcitx_rs_client_is_current(const FcitxClient *);
extern void fcitx_rs_client_free(FcitxClient *);
extern int fcitx_rs_client_request(FcitxClient *, int, uint32_t, uint32_t,
                                   const char *, const char *, size_t, int32_t, int32_t,
                                   int32_t, int32_t, const FcitxCallbacks *, void *);
typedef struct FcitxPanelImage FcitxPanelImage;
extern FcitxPanelImage *fcitx_rs_panel_render(const char *, const char *,
                                             const char *const *, size_t,
                                             size_t, size_t, size_t, int, int, int, int);
extern const unsigned char *fcitx_rs_panel_pixels(const FcitxPanelImage *);
extern int fcitx_rs_panel_width(const FcitxPanelImage *);
extern int fcitx_rs_panel_height(const FcitxPanelImage *);
extern int fcitx_rs_panel_stride(const FcitxPanelImage *);
extern int fcitx_rs_panel_candidate_at(const FcitxPanelImage *, double, double, int);
extern void fcitx_rs_panel_free(FcitxPanelImage *);

static cairo_user_data_key_t panel_data_key;

static void free_panel_image(void *image) {
    fcitx_rs_panel_free(image);
}

enum { FOCUS, UNFOCUS, KEY, CURSOR, SURROUND, CANCEL_FOCUS, KEY_RELEASE,
       SELECT_CANDIDATE, PAGE_CANDIDATES, REFRESH, OUTPUT_HEIGHT };

typedef struct {
    GtkIMContext parent;
    FcitxClient *client;
    gchar *preedit;
    gchar *pending_commit;
    gint cursor_chars;
    GtkWidget *candidate_window;
    GdkWindow *client_window;
    GdkRectangle caret;
    gboolean focused;
    FcitxPanelImage *active_image; /* owned by the visible Cairo surface */
    gchar *candidate_input;
    gchar *candidate_labels[9];
    size_t candidate_page;
    int candidate_scale;
    gboolean repositioning;
    guint refresh_timer;
    guint notice_generation;
    int output_height;
} FcitxGtk3Context;

typedef struct { GtkIMContextClass parent; } FcitxGtk3ContextClass;

G_DEFINE_DYNAMIC_TYPE(FcitxGtk3Context, fcitx_gtk3_context, GTK_TYPE_IM_CONTEXT)

static const FcitxCallbacks callbacks;
static gboolean sensitive(GtkIMContext *context);
static gboolean refresh_candidate(gpointer user);

static void release_weak_ref(gpointer user) {
    GWeakRef *weak = user;
    g_weak_ref_clear(weak);
    g_free(weak);
}

static void set_preedit(FcitxGtk3Context *self, const char *text, size_t cursor_byte) {
    gboolean was_empty = !self->preedit || !*self->preedit;
    gboolean is_empty = !text || !*text;
    if (was_empty && !is_empty)
        g_signal_emit_by_name(self, "preedit-start");
    g_free(self->preedit);
    self->preedit = g_strdup(text ? text : "");
    size_t length = strlen(self->preedit);
    self->cursor_chars = (gint)g_utf8_strlen(self->preedit, MIN(cursor_byte, length));
    g_signal_emit_by_name(self, "preedit-changed");
    if (!was_empty && is_empty)
        g_signal_emit_by_name(self, "preedit-end");
}

static void hide_candidates(void *user) {
    FcitxGtk3Context *self = user;
    self->notice_generation++;
    self->active_image = NULL;
    if (self->candidate_window) gtk_widget_hide(self->candidate_window);
}

typedef struct {
    GWeakRef context;
    guint generation;
} NoticeTimeout;

static gboolean dismiss_source_notice(gpointer data) {
    NoticeTimeout *timeout = data;
    FcitxGtk3Context *self = g_weak_ref_get(&timeout->context);
    if (self) {
        if (self->notice_generation == timeout->generation)
            hide_candidates(self);
        g_object_unref(self);
    }
    return G_SOURCE_REMOVE;
}

static void release_notice_timeout(gpointer data) {
    NoticeTimeout *timeout = data;
    g_weak_ref_clear(&timeout->context);
    g_free(timeout);
}

static void position_candidates(FcitxGtk3Context *self) {
    if (!self->candidate_window) return;
    GtkWidget *owner = gtk_window_get_attached_to(GTK_WINDOW(self->candidate_window));
    GtkWindow *parent = gtk_window_get_transient_for(GTK_WINDOW(self->candidate_window));
    if (!GTK_IS_WIDGET(owner) || !GTK_IS_WINDOW(parent)) {
        /* Chromium supplies a GdkWindow to GtkIMContext without a GtkWidget.
           On X11, its caret rectangle is relative to that client window. */
        if (self->client_window &&
            !GDK_IS_WAYLAND_DISPLAY(gdk_window_get_display(self->client_window))) {
            GdkWindow *popup = gtk_widget_get_window(self->candidate_window);
            if (popup) {
                gdk_window_set_transient_for(popup, self->client_window);
                GdkRectangle rect = self->caret;
                rect.width = MAX(rect.width, 1);
                rect.height = MAX(rect.height, 1);
                gdk_window_move_to_rect(popup, &rect,
                                        GDK_GRAVITY_SOUTH_WEST, GDK_GRAVITY_NORTH_WEST,
                                        GDK_ANCHOR_SLIDE_X | GDK_ANCHOR_FLIP_Y, 0, 0);
            }
        }
        return;
    }
    int x = 0, y = 0;
    if (!gtk_widget_translate_coordinates(owner, GTK_WIDGET(parent),
                                          self->caret.x, self->caret.y, &x, &y))
        return;
    GdkWindow *popup_window = gtk_widget_get_window(self->candidate_window);
    if (!popup_window) return;
    /* GTK3 maps move_to_rect windows as constrained Wayland popups. Its
       backend cannot reposition those after mapping. At ordinary scale,
       use a movable subsurface; at high DPI, retain compositor bounds. */
    if (!GDK_IS_WAYLAND_DISPLAY(gdk_window_get_display(popup_window)) ||
        gtk_widget_get_scale_factor(self->candidate_window) >= 2) {
        GdkRectangle rect = {x, y, MAX(self->caret.width, 1), MAX(self->caret.height, 1)};
        gdk_window_move_to_rect(popup_window, &rect,
                                GDK_GRAVITY_SOUTH_WEST, GDK_GRAVITY_NORTH_WEST,
                                GDK_ANCHOR_SLIDE_X | GDK_ANCHOR_FLIP_Y, 0, 0);
    } else {
        gdk_window_move(popup_window, x, y + MAX(self->caret.height, 1));
    }
}

static void owner_size_allocate(GtkWidget *owner, GdkRectangle *allocation,
                                gpointer user) {
    (void)allocation;
    FcitxGtk3Context *self = user;
    if (self->repositioning) return;
    if (!self->candidate_window || !gtk_widget_get_visible(self->candidate_window) ||
        gtk_window_get_attached_to(GTK_WINDOW(self->candidate_window)) != owner)
        return;
    GtkWindow *parent = gtk_window_get_transient_for(GTK_WINDOW(self->candidate_window));
    GdkWindow *popup = gtk_widget_get_window(self->candidate_window);
    int x = 0, y = 0;
    if (!GTK_IS_WINDOW(parent) || !popup ||
        !gtk_widget_translate_coordinates(owner, GTK_WIDGET(parent),
                                          self->caret.x, self->caret.y, &x, &y))
        return;
    if (GDK_IS_WAYLAND_DISPLAY(gdk_window_get_display(popup)) &&
        gtk_widget_get_scale_factor(self->candidate_window) >= 2) {
        /* A mapped xdg_popup cannot be moved by this GTK3 backend. Recreate
           its role at the new caret location so the compositor can constrain
           the full panel to the output. Keep the widget and candidate state. */
        self->repositioning = TRUE;
        gtk_widget_hide(self->candidate_window);
        gtk_widget_unrealize(self->candidate_window);
        gtk_widget_realize(self->candidate_window);
        position_candidates(self);
        gtk_widget_show(self->candidate_window);
        self->repositioning = FALSE;
        return;
    }
    if (!GDK_IS_WAYLAND_DISPLAY(gdk_window_get_display(popup)))
        position_candidates(self);
    else
        gdk_window_move(popup, x, y + self->caret.height);
}

static void clear_candidate_snapshot(FcitxGtk3Context *self) {
    self->active_image = NULL;
    g_clear_pointer(&self->candidate_input, g_free);
    for (size_t i = 0; i < G_N_ELEMENTS(self->candidate_labels); i++)
        g_clear_pointer(&self->candidate_labels[i], g_free);
}

static gboolean candidate_button(GtkWidget *widget, GdkEventButton *event, gpointer user) {
    (void)widget;
    FcitxGtk3Context *self = user;
    if (event->type != GDK_2BUTTON_PRESS || event->button != 1 || !self->focused ||
        sensitive(GTK_IM_CONTEXT(self)) ||
        !self->active_image || !self->candidate_input || !self->client)
        return FALSE;
    int slot = fcitx_rs_panel_candidate_at(self->active_image, event->x, event->y,
                                           self->candidate_scale);
    if (slot < 0 || slot >= (int)G_N_ELEMENTS(self->candidate_labels) ||
        !self->candidate_labels[slot]) return FALSE;
    int result = fcitx_rs_client_request(self->client, SELECT_CANDIDATE,
        (uint32_t)slot, 0, self->candidate_input, self->candidate_labels[slot],
        self->candidate_page, 0, 0, 0, 0, &callbacks, self);
    return result >= 0;
}

static gboolean candidate_scroll(GtkWidget *widget, GdkEventScroll *event, gpointer user) {
    (void)widget;
    FcitxGtk3Context *self = user;
    if (!self->focused || sensitive(GTK_IM_CONTEXT(self)) || !self->active_image ||
        !self->candidate_input || !self->client)
        return FALSE;
    gboolean forward;
    if (event->direction == GDK_SCROLL_DOWN) forward = TRUE;
    else if (event->direction == GDK_SCROLL_UP) forward = FALSE;
    else if (event->direction == GDK_SCROLL_SMOOTH && event->delta_y != 0)
        forward = event->delta_y > 0;
    else return FALSE;
    int result = fcitx_rs_client_request(self->client, PAGE_CANDIDATES, 0,
        forward, self->candidate_input, NULL, self->candidate_page,
        0, 0, 0, 0, &callbacks, self);
    return result >= 0;
}

static void commit_text(void *user, const char *text) {
    FcitxGtk3Context *self = user;
    if (!self->focused) {
        g_free(self->pending_commit);
        self->pending_commit = g_strdup(text);
    } else {
        g_signal_emit_by_name(self, "commit", text);
    }
}

static void update_candidates(void *user, const char *preedit, const char *input,
                              const char *const *candidates, size_t count,
                              const char *engine, size_t page_index,
                              size_t page_count, size_t selected_slot, size_t cursor_byte,
                              int vertical_candidates, int theme, int font_size) {
    FcitxGtk3Context *self = user;
    self->notice_generation++;
    set_preedit(self, preedit, cursor_byte);
    if (!self->candidate_window) return;
    clear_candidate_snapshot(self);
    GtkWidget *old = gtk_bin_get_child(GTK_BIN(self->candidate_window));
    if (old) gtk_container_remove(GTK_CONTAINER(self->candidate_window), old);
    if (!count) {
        hide_candidates(user);
        return;
    }
    int scale = CLAMP(gtk_widget_get_scale_factor(self->candidate_window), 1, 8);
    FcitxPanelImage *image = fcitx_rs_panel_render(
        engine, input, candidates, count, page_index, page_count, selected_slot,
        vertical_candidates, theme, font_size, scale);
    if (!image) {
        hide_candidates(user);
        return;
    }
    cairo_surface_t *surface = cairo_image_surface_create_for_data(
        (unsigned char *)fcitx_rs_panel_pixels(image), CAIRO_FORMAT_ARGB32,
        fcitx_rs_panel_width(image), fcitx_rs_panel_height(image),
        fcitx_rs_panel_stride(image));
    if (cairo_surface_status(surface) != CAIRO_STATUS_SUCCESS ||
        cairo_surface_set_user_data(surface, &panel_data_key, image,
                                    free_panel_image) != CAIRO_STATUS_SUCCESS) {
        cairo_surface_destroy(surface);
        fcitx_rs_panel_free(image);
        hide_candidates(user);
        return;
    }
    cairo_surface_set_device_scale(surface, scale, scale);
    if (page_count > 0) {
        self->candidate_input = g_strdup(input);
        for (size_t i = 0; i < MIN(count, G_N_ELEMENTS(self->candidate_labels)); i++)
            self->candidate_labels[i] = g_strdup(candidates[i]);
    }
    self->candidate_page = page_index;
    self->candidate_scale = scale;
    self->active_image = image;
    GtkWidget *panel = gtk_image_new_from_surface(surface);
    cairo_surface_destroy(surface);
    GtkWidget *events = gtk_event_box_new();
    gtk_event_box_set_visible_window(GTK_EVENT_BOX(events), FALSE);
    gtk_widget_add_events(events, GDK_BUTTON_PRESS_MASK | GDK_SCROLL_MASK |
                                  GDK_SMOOTH_SCROLL_MASK);
    g_signal_connect(events, "button-press-event", G_CALLBACK(candidate_button), self);
    g_signal_connect(events, "scroll-event", G_CALLBACK(candidate_scroll), self);
    gtk_container_add(GTK_CONTAINER(events), panel);
    gtk_container_add(GTK_CONTAINER(self->candidate_window), events);
    /* GtkWindow can retain the previous, wider natural size when an open
       horizontal panel is replaced by a narrower vertical one. Resize the
       popup to the Rust image so GTK cannot expose its themed background. */
    int logical_width = (fcitx_rs_panel_width(image) + scale - 1) / scale;
    int logical_height = (fcitx_rs_panel_height(image) + scale - 1) / scale;
    gtk_window_resize(GTK_WINDOW(self->candidate_window), logical_width, logical_height);
    gtk_widget_show_all(events);
    gtk_widget_realize(self->candidate_window);
    position_candidates(self);
    gtk_widget_show(self->candidate_window);
    if (self->client_window &&
        !gtk_window_get_attached_to(GTK_WINDOW(self->candidate_window)) &&
        !GDK_IS_WAYLAND_DISPLAY(gdk_window_get_display(self->client_window)))
        position_candidates(self);
    if (page_count == 0) {
        NoticeTimeout *timeout = g_new0(NoticeTimeout, 1);
        g_weak_ref_init(&timeout->context, self);
        timeout->generation = self->notice_generation;
        g_timeout_add_full(G_PRIORITY_DEFAULT, 900, dismiss_source_notice,
                           timeout, release_notice_timeout);
    }
    if (!self->refresh_timer) {
        GWeakRef *weak = g_new0(GWeakRef, 1);
        g_weak_ref_init(weak, self);
        self->refresh_timer = g_timeout_add_full(
            G_PRIORITY_DEFAULT, 150, refresh_candidate, weak, release_weak_ref);
    }
}

static const FcitxCallbacks callbacks = {
    commit_text, update_candidates, hide_candidates
};

static gboolean sensitive(GtkIMContext *context) {
    GtkInputPurpose purpose = GTK_INPUT_PURPOSE_FREE_FORM;
    g_object_get(context, "input-purpose", &purpose, NULL);
    return purpose == GTK_INPUT_PURPOSE_PASSWORD || purpose == GTK_INPUT_PURPOSE_PIN;
}

static void disconnect_client(FcitxGtk3Context *self) {
    if (self->client) fcitx_rs_client_free(self->client);
    self->client = NULL;
    self->output_height = 0;
}

static gboolean ensure_client(FcitxGtk3Context *self, int op) {
    if (self->client && !fcitx_rs_client_is_current(self->client)) {
        fcitx_rs_client_free(self->client);
        self->client = NULL;
        self->output_height = 0;
    }
    if (self->client) return TRUE;
    self->client = fcitx_rs_client_new();
    if (!self->client) return FALSE;
    if (self->focused && op != FOCUS) {
        int result = fcitx_rs_client_request(self->client, FOCUS, 0, 0, NULL, NULL, 0,
                                             0, 0, 0, 0, &callbacks, self);
        if (result < 0) {
            fcitx_rs_client_free(self->client);
            self->client = NULL;
            self->output_height = 0;
            return FALSE;
        }
    }
    return TRUE;
}

static int send_request(FcitxGtk3Context *self, int op, uint32_t keysym,
                        uint32_t modifiers, const char *text, size_t cursor,
                        const GdkRectangle *rect) {
    if (!ensure_client(self, op)) return -1;
    int result = fcitx_rs_client_request(self->client, op, keysym, modifiers,
                                         text, NULL, cursor,
                                         rect ? rect->x : 0, rect ? rect->y : 0,
                                         rect ? rect->width : 0, rect ? rect->height : 0,
                                         &callbacks, self);
    if (result < 0) {
        fcitx_rs_client_free(self->client);
        self->client = NULL;
        self->output_height = 0;
    }
    return result;
}

static gboolean report_output_height(FcitxGtk3Context *self) {
    if (!self->candidate_window) return TRUE;
    if (!ensure_client(self, OUTPUT_HEIGHT)) return FALSE;
    GtkWidget *owner = gtk_window_get_attached_to(GTK_WINDOW(self->candidate_window));
    GdkWindow *window = GTK_IS_WIDGET(owner)
        ? gtk_widget_get_window(owner) : self->client_window;
    if (!window) return TRUE;
    GdkDisplay *display = gdk_window_get_display(window);
    GdkMonitor *monitor = gdk_display_get_monitor_at_window(display, window);
    if (!monitor) monitor = gdk_display_get_primary_monitor(display);
    if (!monitor) return TRUE;
    GdkRectangle geometry;
    gdk_monitor_get_geometry(monitor, &geometry);
    if (geometry.height <= 0 || geometry.height == self->output_height) return TRUE;
    if (send_request(self, OUTPUT_HEIGHT, 0, 0, NULL, 0,
                     &(GdkRectangle){0, geometry.height, 0, 0}) < 0)
        return FALSE;
    self->output_height = geometry.height;
    return TRUE;
}

static gboolean refresh_candidate(gpointer user) {
    GObject *object = g_weak_ref_get(user);
    if (!object) return G_SOURCE_REMOVE;
    FcitxGtk3Context *self = (FcitxGtk3Context *)object;
    gboolean keep = self->focused && self->candidate_window &&
                    gtk_widget_get_visible(self->candidate_window) &&
                    !sensitive(GTK_IM_CONTEXT(self)) && self->client &&
                    fcitx_rs_client_is_current(self->client);
    if (keep && (!report_output_height(self) ||
                 send_request(self, REFRESH, 0, 0, NULL, 0, NULL) < 0)) {
        set_preedit(self, "", 0);
        hide_candidates(self);
        keep = FALSE;
    }
    if (!keep) self->refresh_timer = 0;
    g_object_unref(object);
    return keep ? G_SOURCE_CONTINUE : G_SOURCE_REMOVE;
}

static void set_client_window(GtkIMContext *context, GdkWindow *window) {
    FcitxGtk3Context *self = (FcitxGtk3Context *)context;
    clear_candidate_snapshot(self);
    if (self->candidate_window) {
        gtk_widget_destroy(self->candidate_window);
        g_object_unref(self->candidate_window);
        self->candidate_window = NULL;
    }
    g_clear_object(&self->client_window);
    if (!window) return;
    self->client_window = g_object_ref(window);
    gpointer owner = NULL;
    gdk_window_get_user_data(window, &owner);
    GtkWidget *toplevel = GTK_IS_WIDGET(owner)
        ? gtk_widget_get_toplevel(GTK_WIDGET(owner)) : NULL;
    gboolean widget_parent = GTK_IS_WINDOW(toplevel);
    if (!widget_parent &&
        GDK_IS_WAYLAND_DISPLAY(gdk_window_get_display(window))) return;
    self->candidate_window = g_object_ref_sink(gtk_window_new(GTK_WINDOW_POPUP));
    gtk_window_set_screen(GTK_WINDOW(self->candidate_window), gdk_window_get_screen(window));
    GdkVisual *rgba = gdk_screen_get_rgba_visual(
        gtk_widget_get_screen(self->candidate_window));
    if (rgba) gtk_widget_set_visual(self->candidate_window, rgba);
    gtk_widget_set_app_paintable(self->candidate_window, TRUE);
    gtk_window_set_title(GTK_WINDOW(self->candidate_window), "fcitx-rs candidates");
    if (widget_parent) {
        gtk_window_set_transient_for(GTK_WINDOW(self->candidate_window), GTK_WINDOW(toplevel));
        gtk_window_set_attached_to(GTK_WINDOW(self->candidate_window), GTK_WIDGET(owner));
        g_signal_handlers_disconnect_by_func(owner, G_CALLBACK(owner_size_allocate), self);
        g_signal_connect_object(owner, "size-allocate", G_CALLBACK(owner_size_allocate),
                                self, 0);
    }
    gtk_window_set_decorated(GTK_WINDOW(self->candidate_window), FALSE);
    gtk_window_set_accept_focus(GTK_WINDOW(self->candidate_window), FALSE);
    gtk_window_set_focus_on_map(GTK_WINDOW(self->candidate_window), FALSE);
    if (self->caret.width <= 0) self->caret.width = 1;
    if (self->caret.height <= 0) self->caret.height = 1;
}

static void get_preedit(GtkIMContext *context, gchar **text,
                        PangoAttrList **attrs, gint *cursor) {
    FcitxGtk3Context *self = (FcitxGtk3Context *)context;
    if (text) *text = g_strdup(self->preedit ? self->preedit : "");
    if (attrs) *attrs = pango_attr_list_new();
    if (cursor) *cursor = self->cursor_chars;
}

static gboolean filter_key(GtkIMContext *context, GdkEventKey *event) {
    FcitxGtk3Context *self = (FcitxGtk3Context *)context;
    if (!self->focused) return FALSE;
    if (event->type == GDK_KEY_RELEASE) {
        if (!sensitive(context) &&
            (event->keyval == GDK_KEY_Shift_L || event->keyval == GDK_KEY_Shift_R))
            send_request(self, KEY_RELEASE, event->keyval, 0, NULL, 0, NULL);
        return FALSE;
    }
    if (event->type != GDK_KEY_PRESS) return FALSE;
    if (sensitive(context)) {
        g_clear_pointer(&self->pending_commit, g_free);
        disconnect_client(self);
        set_preedit(self, "", 0);
        hide_candidates(self);
        if (!(event->state & (GDK_CONTROL_MASK | GDK_MOD1_MASK | GDK_SUPER_MASK))) {
            gunichar direct = gdk_keyval_to_unicode(event->keyval);
            if (direct && g_unichar_isprint(direct)) {
                char utf8[8] = {0};
                g_unichar_to_utf8(direct, utf8);
                g_signal_emit_by_name(self, "commit", utf8);
                return TRUE;
            }
        }
        return FALSE;
    }
    if (self->pending_commit) {
        gchar *pending = g_steal_pointer(&self->pending_commit);
        g_signal_emit_by_name(self, "commit", pending);
        g_free(pending);
    }
    guint modifiers = 0;
    if (event->state & GDK_SHIFT_MASK) modifiers |= 0x1;
    if (event->state & GDK_LOCK_MASK) modifiers |= 0x2;
    if (event->state & GDK_CONTROL_MASK) modifiers |= 0x4;
    if (event->state & GDK_MOD1_MASK) modifiers |= 0x8;
    if (event->state & GDK_SUPER_MASK) modifiers |= 0x40;
    char utf8[8] = {0};
    gunichar ch = gdk_keyval_to_unicode(event->keyval);
    if (ch) g_unichar_to_utf8(ch, utf8);
    gboolean retrieved = FALSE;
    g_signal_emit_by_name(self, "retrieve-surrounding", &retrieved);
    int result = report_output_height(self)
        ? send_request(self, KEY, event->keyval, modifiers,
                       ch ? utf8 : NULL, 0, NULL)
        : -1;
    if (result < 0) {
        set_preedit(self, "", 0);
        hide_candidates(self);
        if (!(event->state & (GDK_CONTROL_MASK | GDK_MOD1_MASK | GDK_SUPER_MASK)) &&
            ch && g_unichar_isprint(ch)) {
            g_signal_emit_by_name(self, "commit", utf8);
            return TRUE;
        }
    }
    return result > 0;
}

static void focus_in(GtkIMContext *context) {
    FcitxGtk3Context *self = (FcitxGtk3Context *)context;
    self->focused = TRUE;
    if (sensitive(context)) {
        g_clear_pointer(&self->pending_commit, g_free);
        disconnect_client(self);
        set_preedit(self, "", 0);
        hide_candidates(self);
        return;
    }
    if (send_request(self, FOCUS, 0, 0, NULL, 0, NULL) >= 0)
        report_output_height(self);
}

static void focus_out(GtkIMContext *context) {
    FcitxGtk3Context *self = (FcitxGtk3Context *)context;
    GtkWidget *toplevel = self->candidate_window
        ? GTK_WIDGET(gtk_window_get_transient_for(GTK_WINDOW(self->candidate_window))) : NULL;
    /* GTK can call focus_out while is_active is still true for a window
       that is losing application focus. has_toplevel_focus is updated first. */
    gboolean window_active = GTK_IS_WINDOW(toplevel) &&
                             gtk_window_has_toplevel_focus(GTK_WINDOW(toplevel));
    gchar *open_preedit = g_strdup(self->preedit);
    if (!window_active) self->focused = FALSE;
    if (self->client) send_request(self, UNFOCUS, 0, 0, NULL, 0, NULL);
    if (!window_active && !self->pending_commit && open_preedit && *open_preedit) {
        self->pending_commit = g_strdup(open_preedit);
        if (self->client) send_request(self, CANCEL_FOCUS, 0, 0, NULL, 0, NULL);
    }
    self->focused = FALSE;
    g_free(open_preedit);
    set_preedit(self, "", 0);
    hide_candidates(self);
}

static void reset(GtkIMContext *context) {
    FcitxGtk3Context *self = (FcitxGtk3Context *)context;
    set_preedit(self, "", 0);
    hide_candidates(self);
    if (self->focused) {
        if (self->client)
            send_request(self, CANCEL_FOCUS, 0, 0, NULL, 0, NULL);
        send_request(self, FOCUS, 0, 0, NULL, 0, NULL);
    }
}

static void set_cursor(GtkIMContext *context, GdkRectangle *area) {
    FcitxGtk3Context *self = (FcitxGtk3Context *)context;
    if (sensitive(context)) return;
    if (!area) return;
    self->caret = *area;
    if (self->caret.width <= 0) self->caret.width = 1;
    if (self->caret.height <= 0) self->caret.height = 1;
    if (self->candidate_window && gtk_widget_get_visible(self->candidate_window))
        position_candidates(self);
    send_request(self, CURSOR, 0, 0, NULL, 0, area);
}

static void set_surrounding(GtkIMContext *context, const gchar *text,
                            gint length, gint cursor) {
    FcitxGtk3Context *self = (FcitxGtk3Context *)context;
    if (sensitive(context)) return;
    if (!text) return;
    gchar *copy = length < 0 ? g_strdup(text) : g_strndup(text, length);
    size_t at = cursor < 0 ? 0 : (size_t)cursor;
    if (at <= strlen(copy) && g_utf8_validate(copy, at, NULL))
        send_request(self, SURROUND, 0, 0, copy, at, NULL);
    g_free(copy);
}

static void finalize(GObject *object) {
    FcitxGtk3Context *self = (FcitxGtk3Context *)object;
    clear_candidate_snapshot(self);
    if (self->client) fcitx_rs_client_free(self->client);
    if (self->candidate_window) {
        gtk_widget_destroy(self->candidate_window);
        g_object_unref(self->candidate_window);
    }
    g_clear_object(&self->client_window);
    g_free(self->preedit);
    g_free(self->pending_commit);
    G_OBJECT_CLASS(fcitx_gtk3_context_parent_class)->finalize(object);
}

static void fcitx_gtk3_context_class_init(FcitxGtk3ContextClass *klass) {
    G_OBJECT_CLASS(klass)->finalize = finalize;
    GtkIMContextClass *im = GTK_IM_CONTEXT_CLASS(klass);
    im->set_client_window = set_client_window;
    im->get_preedit_string = get_preedit;
    im->filter_keypress = filter_key;
    im->focus_in = focus_in;
    im->focus_out = focus_out;
    im->reset = reset;
    im->set_cursor_location = set_cursor;
    im->set_surrounding = set_surrounding;
}

static void fcitx_gtk3_context_class_finalize(FcitxGtk3ContextClass *klass) {
    (void)klass;
}

static void fcitx_gtk3_context_init(FcitxGtk3Context *self) {
    self->preedit = g_strdup("");
}

void fcitx_gtk3_module_init(GTypeModule *module) {
    fcitx_gtk3_context_register_type(module);
}

void fcitx_gtk3_module_list(const GtkIMContextInfo ***contexts, guint *count) {
    static const GtkIMContextInfo info = {
        "fcitx-rs", "fcitx-rs", "fcitx-rs", "", "*"
    };
    static const GtkIMContextInfo *items[] = { &info };
    if (contexts) *contexts = items;
    if (count) *count = 1;
}

GtkIMContext *fcitx_gtk3_module_create(const gchar *id) {
    if (g_strcmp0(id, "fcitx-rs") != 0) return NULL;
    return g_object_new(fcitx_gtk3_context_get_type(), NULL);
}
