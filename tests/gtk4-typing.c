/* A real GTK4 Entry receives XTest keys through the fcitx-rs module. */
#include <gtk/gtk.h>
#include <gdk/x11/gdkx.h>
#include <X11/Xlib.h>
#include <X11/keysym.h>
#include <X11/extensions/XTest.h>
#include <stdio.h>
#include <string.h>

typedef struct {
    GtkWidget *window;
    GtkWidget *entry;
    GtkWidget *second;
    GMainLoop *loop;
    unsigned commits;
    gboolean popup_seen;
} Fixture;

static void inject_key(Display *display, KeySym symbol) {
    KeyCode code = XKeysymToKeycode(display, symbol);
    if (!code) {
        fprintf(stderr, "no keycode for keysym %lu\n", symbol);
        return;
    }
    XTestFakeKeyEvent(display, code, True, CurrentTime);
    XTestFakeKeyEvent(display, code, False, CurrentTime);
}

static gboolean inject(gpointer data) {
    Fixture *fixture = data;
    GdkSurface *surface = gtk_native_get_surface(GTK_NATIVE(fixture->window));
    Display *display = XOpenDisplay(NULL);
    if (!surface || !display) {
        fputs("GTK4 typing fixture has no X11 surface\n", stderr);
        g_main_loop_quit(fixture->loop);
        return G_SOURCE_REMOVE;
    }
    G_GNUC_BEGIN_IGNORE_DEPRECATIONS
    Window xid = gdk_x11_surface_get_xid(surface);
    G_GNUC_END_IGNORE_DEPRECATIONS
    XSetInputFocus(display, xid, RevertToParent, CurrentTime);
    XSync(display, False);
    inject_key(display, XK_s);
    inject_key(display, XK_h);
    inject_key(display, XK_i);
    XSync(display, False);
    XCloseDisplay(display);
    return G_SOURCE_REMOVE;
}

static gboolean has_drawn_panel(GtkWidget *widget) {
    if (GTK_IS_DRAWING_AREA(widget) && gtk_widget_get_visible(widget) &&
        gtk_drawing_area_get_content_width(GTK_DRAWING_AREA(widget)) >= 300 &&
        gtk_drawing_area_get_content_height(GTK_DRAWING_AREA(widget)) >= 70)
        return TRUE;
    for (GtkWidget *child = gtk_widget_get_first_child(widget); child;
         child = gtk_widget_get_next_sibling(child)) {
        if (has_drawn_panel(child)) return TRUE;
    }
    return FALSE;
}

static gboolean find_candidate_popup(GtkWidget *widget) {
    if (GTK_IS_POPOVER(widget) && gtk_widget_get_visible(widget)) {
        GdkRectangle rectangle;
        if (gtk_popover_get_pointing_to(GTK_POPOVER(widget), &rectangle)
            && has_drawn_panel(widget))
            return TRUE;
    }
    for (GtkWidget *child = gtk_widget_get_first_child(widget); child;
         child = gtk_widget_get_next_sibling(child)) {
        if (find_candidate_popup(child)) return TRUE;
    }
    return FALSE;
}

static gboolean inspect_and_commit(gpointer data) {
    Fixture *fixture = data;
    fixture->popup_seen = find_candidate_popup(fixture->window);
    Display *display = XOpenDisplay(NULL);
    if (!display) {
        g_main_loop_quit(fixture->loop);
        return G_SOURCE_REMOVE;
    }
    inject_key(display, XK_comma);
    XSync(display, False);
    XCloseDisplay(display);
    return G_SOURCE_REMOVE;
}

static gboolean second_entry(gpointer data) {
    Fixture *fixture = data;
    gtk_widget_grab_focus(fixture->second);
    Display *display = XOpenDisplay(NULL);
    if (!display) {
        g_main_loop_quit(fixture->loop);
        return G_SOURCE_REMOVE;
    }
    inject_key(display, XK_s);
    inject_key(display, XK_h);
    inject_key(display, XK_i);
    inject_key(display, XK_comma);
    XSync(display, False);
    XCloseDisplay(display);
    return G_SOURCE_REMOVE;
}

static gboolean finish(gpointer data) {
    g_main_loop_quit(((Fixture *)data)->loop);
    return G_SOURCE_REMOVE;
}

static void on_changed(GtkEditable *editable, gpointer data) {
    (void)editable;
    ((Fixture *)data)->commits++;
}

int main(void) {
    gtk_init();
    Fixture fixture = {0};
    fixture.window = gtk_window_new();
    fixture.entry = gtk_entry_new();
    gtk_entry_set_input_hints(GTK_ENTRY(fixture.entry), GTK_INPUT_HINT_PRIVATE);
    fixture.second = gtk_entry_new();
    GtkWidget *box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 8);
    gtk_box_append(GTK_BOX(box), fixture.entry);
    gtk_box_append(GTK_BOX(box), fixture.second);
    gtk_window_set_child(GTK_WINDOW(fixture.window), box);
    g_signal_connect(fixture.entry, "changed", G_CALLBACK(on_changed), &fixture);
    fixture.loop = g_main_loop_new(NULL, FALSE);
    gtk_window_present(GTK_WINDOW(fixture.window));
    gtk_widget_grab_focus(fixture.entry);
    g_timeout_add(300, inject, &fixture);
    g_timeout_add(700, inspect_and_commit, &fixture);
    g_timeout_add(1150, second_entry, &fixture);
    g_timeout_add(2200, finish, &fixture);
    g_main_loop_run(fixture.loop);
    const char *text = gtk_editable_get_text(GTK_EDITABLE(fixture.entry));
    const char *other = gtk_editable_get_text(GTK_EDITABLE(fixture.second));
    int passed = strcmp(text, "是，") == 0 && strcmp(other, "是，") == 0 && fixture.popup_seen
        && !find_candidate_popup(fixture.window);
    if (passed)
        printf("GTK4 Entry typing: candidate popup shown; committed %s in both fields\n", text);
    else
        fprintf(stderr, "GTK4 Entry typing: got '%s' and '%s' (changed %u times, popup %d), expected '是，' in both fields and popup\n", text, other, fixture.commits, fixture.popup_seen);
    g_main_loop_unref(fixture.loop);
    gtk_window_destroy(GTK_WINDOW(fixture.window));
    return passed ? 0 : 1;
}
