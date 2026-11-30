/* Chromium-style GTK IM context: a GdkWindow with no GtkWidget owner. */
#include <gtk/gtk.h>
#include <gdk/gdkx.h>
#include <X11/Xlib.h>
#include <stdio.h>
#include <string.h>

static char committed[128];

static void on_commit(GtkIMContext *context, const gchar *text, gpointer data) {
    (void)context;
    (void)data;
    g_strlcat(committed, text, sizeof committed);
}

static gboolean key(GtkIMContext *context, GdkWindow *window, guint keyval) {
    GdkEventKey event = {0};
    event.type = GDK_KEY_PRESS;
    event.window = window;
    event.keyval = keyval;
    return gtk_im_context_filter_keypress(context, &event);
}

static gboolean candidate_position(int *x, int *y) {
    Display *display = GDK_DISPLAY_XDISPLAY(gdk_display_get_default());
    XSync(display, False);
    Window root = DefaultRootWindow(display), parent, *children = NULL;
    unsigned int count = 0;
    if (!XQueryTree(display, root, &root, &parent, &children, &count)) return FALSE;
    gboolean found = FALSE;
    for (unsigned int i = 0; i < count; i++) {
        char *title = NULL;
        XWindowAttributes attrs = {0};
        if (!XFetchName(display, children[i], &title)) continue;
        if (title && strcmp(title, "fcitx-rs candidates") == 0 &&
            XGetWindowAttributes(display, children[i], &attrs) &&
            attrs.map_state == IsViewable) {
            Window child;
            XTranslateCoordinates(display, children[i], root, 0, 0, x, y, &child);
            found = TRUE;
        }
        if (title) XFree(title);
        if (found) break;
    }
    if (children) XFree(children);
    return found;
}

static void flush_events(void) {
    while (gtk_events_pending()) gtk_main_iteration();
    gdk_display_flush(gdk_display_get_default());
}

static gboolean wait_candidate(int expected_x, int expected_y, int *x, int *y) {
    for (int attempt = 0; attempt < 200; attempt++) {
        flush_events();
        if (candidate_position(x, y) && *x == expected_x && *y == expected_y)
            return TRUE;
        g_usleep(10000);
    }
    return FALSE;
}

int main(int argc, char **argv) {
    gtk_init(&argc, &argv);
    GtkWidget *host = gtk_window_new(GTK_WINDOW_TOPLEVEL);
    gtk_window_set_default_size(GTK_WINDOW(host), 500, 200);
    gtk_window_move(GTK_WINDOW(host), 100, 100);
    gtk_widget_show(host);
    gtk_window_present(GTK_WINDOW(host));
    flush_events();
    GdkWindowAttr attrs = {0};
    attrs.window_type = GDK_WINDOW_CHILD;
    attrs.wclass = GDK_INPUT_OUTPUT;
    attrs.x = 0;
    attrs.y = 0;
    attrs.width = 500;
    attrs.height = 200;
    attrs.event_mask = GDK_KEY_PRESS_MASK;
    GdkWindow *window = gdk_window_new(gtk_widget_get_window(host), &attrs,
                                       GDK_WA_X | GDK_WA_Y);
    gdk_window_show(window);
    gdk_window_focus(window, GDK_CURRENT_TIME);
    flush_events();
    int origin_x = 0, origin_y = 0;
    gdk_window_get_origin(window, &origin_x, &origin_y);
    int scale = gdk_window_get_scale_factor(window);
    gpointer owner = NULL;
    gdk_window_get_user_data(window, &owner);
    if (owner) {
        fprintf(stderr, "test client unexpectedly has a GtkWidget owner\n");
        return 1;
    }

    GtkIMContext *context = gtk_im_multicontext_new();
    g_signal_connect(context, "commit", G_CALLBACK(on_commit), NULL);
    gtk_im_context_set_client_window(context, window);
    gtk_im_context_focus_in(context);
    if (g_strcmp0(gtk_im_multicontext_get_context_id(GTK_IM_MULTICONTEXT(context)),
                  "fcitx-rs") != 0) return 2;
    GdkRectangle caret = {40, 50, 1, 20};
    gtk_im_context_set_cursor_location(context, &caret);
    if (!key(context, window, GDK_KEY_s) || !key(context, window, GDK_KEY_h) ||
        !key(context, window, GDK_KEY_i)) return 3;
    int x = 0, y = 0;
    if (!wait_candidate((origin_x + 40) * scale, (origin_y + 70) * scale,
                        &x, &y)) {
        fprintf(stderr, "foreign-window candidate at %d,%d; client origin %d,%d; expected %d,%d\n",
                x, y, origin_x, origin_y, (origin_x + 40) * scale,
                (origin_y + 70) * scale);
        return 4;
    }
    caret.x = 80;
    caret.y = 70;
    gtk_im_context_set_cursor_location(context, &caret);
    if (!wait_candidate((origin_x + 80) * scale, (origin_y + 90) * scale,
                        &x, &y)) {
        fprintf(stderr, "foreign-window candidate at %d,%d; client origin %d,%d; expected %d,%d\n",
                x, y, origin_x, origin_y, (origin_x + 80) * scale,
                (origin_y + 90) * scale);
        return 5;
    }
    if (!key(context, window, GDK_KEY_space) || strcmp(committed, "是") != 0)
        return 6;
    flush_events();
    if (candidate_position(&x, &y)) return 7;
    gtk_im_context_focus_out(context);
    gtk_im_context_set_client_window(context, NULL);
    g_object_unref(context);
    gdk_window_destroy(window);
    gtk_widget_destroy(host);
    puts("GTK3 foreign X11 window: candidate follows caret and commits 是");
    return 0;
}
