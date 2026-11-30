/* GTK4 Wayland Entry used by native and client-module acceptance fixtures. */
#include <gtk/gtk.h>
#include <stdio.h>
#include <string.h>

typedef struct { GtkWidget *entry; GtkWidget *second; GtkWidget *window; GMainLoop *loop; gboolean popup_seen; gboolean preedit_seen; gboolean complete_preedit_seen; gboolean restart_ready; gboolean password_switched; gboolean reset_requested; gboolean commit_ready; } Fixture;

static gboolean reset_after_preedit(gpointer data) {
    Fixture *fixture = data;
    gtk_entry_reset_im_context(GTK_ENTRY(fixture->entry));
    if (*gtk_editable_get_text(GTK_EDITABLE(fixture->entry))) {
        fputs("GTK4 reset committed unfinished composition\n", stderr);
        g_main_loop_quit(fixture->loop);
        return G_SOURCE_REMOVE;
    }
    const char *marker = g_getenv("FCITX_RESET_MARKER");
    if (marker) g_file_set_contents(marker, "ready\n", -1, NULL);
    return G_SOURCE_REMOVE;
}

static gboolean switch_to_password_after_preedit(gpointer data) {
    Fixture *fixture = data;
    if (!fixture->complete_preedit_seen) return G_SOURCE_CONTINUE;
    gtk_entry_set_input_purpose(GTK_ENTRY(fixture->entry), GTK_INPUT_PURPOSE_PASSWORD);
    gtk_entry_set_visibility(GTK_ENTRY(fixture->entry), FALSE);
    fixture->password_switched = TRUE;
    const char *marker = g_getenv("FCITX_PASSWORD_SWITCH_MARKER");
    if (marker) g_file_set_contents(marker, "ready\n", -1, NULL);
    return G_SOURCE_REMOVE;
}

static gboolean present_on_file(gpointer data) {
    Fixture *fixture = data;
    static gboolean requested = FALSE;
    const char *marker = g_getenv("FCITX_PRESENT_ON_FILE");
    if (!marker || !g_file_test(marker, G_FILE_TEST_EXISTS))
        return G_SOURCE_CONTINUE;
    if (!requested) {
        gtk_window_present(GTK_WINDOW(fixture->window));
        gtk_widget_grab_focus(fixture->entry);
        puts("PRESENT_REQUESTED");
        fflush(stdout);
        requested = TRUE;
    }
    if (!gtk_window_is_active(GTK_WINDOW(fixture->window)))
        return G_SOURCE_CONTINUE;
    gtk_editable_set_position(GTK_EDITABLE(fixture->entry), -1);
    puts("FOCUS_RETURNED");
    fflush(stdout);
    return G_SOURCE_REMOVE;
}

static GtkWidget *find_text(GtkWidget *widget) {
    if (GTK_IS_TEXT(widget)) return widget;
    for (GtkWidget *child = gtk_widget_get_first_child(widget); child;
         child = gtk_widget_get_next_sibling(child)) {
        GtkWidget *found = find_text(child);
        if (found) return found;
    }
    return NULL;
}

static void on_preedit(GtkWidget *text_widget, const char *preedit, gpointer data) {
    (void)text_widget;
    Fixture *fixture = data;
    if (preedit && *preedit)
        fixture->preedit_seen = TRUE;
    if (g_strcmp0(preedit, "是") == 0)
        fixture->complete_preedit_seen = TRUE;
    if (g_getenv("FCITX_RESET_MARKER") && !fixture->reset_requested &&
        g_strcmp0(preedit, "是") == 0) {
        fixture->reset_requested = TRUE;
        g_idle_add(reset_after_preedit, fixture);
    }
}

static gboolean has_candidate(GtkWidget *widget) {
    if (GTK_IS_LABEL(widget) && strstr(gtk_label_get_text(GTK_LABEL(widget)), "是")) return TRUE;
    for (GtkWidget *child = gtk_widget_get_first_child(widget); child;
         child = gtk_widget_get_next_sibling(child)) {
        if (has_candidate(child)) return TRUE;
    }
    return FALSE;
}

static gboolean has_input_label(GtkWidget *widget) {
    if (GTK_IS_LABEL(widget) && g_strcmp0(gtk_label_get_text(GTK_LABEL(widget)), "shi") == 0)
        return TRUE;
    for (GtkWidget *child = gtk_widget_get_first_child(widget); child;
         child = gtk_widget_get_next_sibling(child)) {
        if (has_input_label(child)) return TRUE;
    }
    return FALSE;
}

static gboolean has_status_label(GtkWidget *widget) {
    if (GTK_IS_LABEL(widget)) {
        const char *text = gtk_label_get_text(GTK_LABEL(widget));
        if (strstr(text, "拼音") && strstr(text, "1/") && strstr(text, "↑↓"))
            return TRUE;
    }
    for (GtkWidget *child = gtk_widget_get_first_child(widget); child;
         child = gtk_widget_get_next_sibling(child)) {
        if (has_status_label(child)) return TRUE;
    }
    return FALSE;
}

static gboolean has_drawn_panel(GtkWidget *widget) {
    if (GTK_IS_DRAWING_AREA(widget) && gtk_widget_get_visible(widget) &&
        gtk_drawing_area_get_content_width(GTK_DRAWING_AREA(widget)) >= 240 &&
        gtk_drawing_area_get_content_height(GTK_DRAWING_AREA(widget)) >= 70)
        return TRUE;
    for (GtkWidget *child = gtk_widget_get_first_child(widget); child;
         child = gtk_widget_get_next_sibling(child)) {
        if (has_drawn_panel(child)) return TRUE;
    }
    return FALSE;
}

static gboolean find_candidate_popup(GtkWidget *widget) {
    if (GTK_IS_POPOVER(widget) && gtk_widget_get_visible(widget)
        && ((has_candidate(widget) && has_input_label(widget) &&
             has_status_label(widget)) || has_drawn_panel(widget))) return TRUE;
    for (GtkWidget *child = gtk_widget_get_first_child(widget); child;
         child = gtk_widget_get_next_sibling(child)) {
        if (find_candidate_popup(child)) return TRUE;
    }
    return FALSE;
}

static gboolean inspect_popup(gpointer data) {
    Fixture *fixture = data;
    fixture->popup_seen |= find_candidate_popup(fixture->window);
    if (g_strcmp0(g_getenv("FCITX_MANUAL_TEST"), "1") != 0)
        return G_SOURCE_REMOVE;
    if (g_strcmp0(g_getenv("FCITX_RESTART_TEST"), "1") == 0 &&
        !fixture->restart_ready &&
        g_strcmp0(gtk_editable_get_text(GTK_EDITABLE(fixture->entry)), "是，") == 0) {
        fixture->restart_ready = TRUE;
        puts("FIRST_COMMIT_READY");
        fflush(stdout);
    }
    const char *expected = g_getenv("FCITX_EXPECT_TEXT");
    gboolean popup_required = g_strcmp0(g_getenv("FCITX_CHECK_POPUP"), "1") == 0;
    if (expected && (!popup_required || fixture->popup_seen) &&
        g_strcmp0(gtk_editable_get_text(GTK_EDITABLE(fixture->entry)), expected) == 0 &&
        (!fixture->second ||
         g_strcmp0(gtk_editable_get_text(GTK_EDITABLE(fixture->second)), expected) == 0)) {
        if (g_strcmp0(g_getenv("FCITX_HOLD_AFTER_COMMIT"), "1") == 0) {
            if (!fixture->commit_ready) {
                fixture->commit_ready = TRUE;
                puts("COMMIT_READY");
                fflush(stdout);
            }
            return G_SOURCE_CONTINUE;
        }
        g_main_loop_quit(fixture->loop);
        return G_SOURCE_REMOVE;
    }
    return G_SOURCE_CONTINUE;
}

static gboolean focus_second(gpointer data) {
    Fixture *fixture = data;
    gtk_widget_grab_focus(fixture->second);
    return G_SOURCE_REMOVE;
}

static gboolean focus_first(gpointer data) {
    Fixture *fixture = data;
    gtk_widget_grab_focus(fixture->entry);
    return G_SOURCE_REMOVE;
}

static gboolean finish(gpointer data) {
    Fixture *fixture = data;
    g_main_loop_quit(fixture->loop);
    return G_SOURCE_REMOVE;
}

static gboolean seed_surround(gpointer data) {
    GtkWidget *entry = ((Fixture *)data)->entry;
    gtk_editable_set_text(GTK_EDITABLE(entry), "α是β");
    gtk_editable_set_position(GTK_EDITABLE(entry), 2);
    puts("SURROUND_READY");
    fflush(stdout);
    return G_SOURCE_REMOVE;
}

int main(void) {
    gtk_init();
    const char *expected_display_type = g_getenv("FCITX_EXPECT_GDK_DISPLAY_TYPE");
    if (expected_display_type) {
        GdkDisplay *display = gdk_display_get_default();
        const char *display_type = display ? G_OBJECT_TYPE_NAME(display) : "none";
        if (g_strcmp0(display_type, expected_display_type) != 0) {
            fprintf(stderr, "GTK4 display type '%s', expected '%s'\n",
                    display_type, expected_display_type);
            return 1;
        }
        printf("GTK4 display type: %s\n", display_type);
        fflush(stdout);
    }
    GtkIMContext *context = gtk_im_multicontext_new();
    const char *id = gtk_im_multicontext_get_context_id(GTK_IM_MULTICONTEXT(context));
    const char *expected_id = g_getenv("FCITX_EXPECT_CONTEXT");
    const char *rejected_id = g_getenv("FCITX_REJECT_CONTEXT");
    if (!expected_id) expected_id = "wayland";
    if ((rejected_id && g_strcmp0(id, rejected_id) == 0) ||
        (!rejected_id && g_strcmp0(id, expected_id) != 0)) {
        fprintf(stderr, "Wayland fixture selected '%s' rather than '%s'\n",
                id ? id : "(null)", rejected_id ? "a non-fcitx-rs context" : expected_id);
        return 1;
    }
    g_object_unref(context);

    Fixture fixture = {0};
    GtkWidget *window = gtk_window_new();
    fixture.window = window;
    fixture.entry = gtk_entry_new();
    GtkWidget *text_widget = find_text(fixture.entry);
    if (text_widget)
        g_signal_connect(text_widget, "preedit-changed", G_CALLBACK(on_preedit), &fixture);
    if (g_strcmp0(g_getenv("FCITX_PASSWORD_TEST"), "1") == 0) {
        gtk_entry_set_visibility(GTK_ENTRY(fixture.entry), FALSE);
        gtk_entry_set_input_purpose(GTK_ENTRY(fixture.entry), GTK_INPUT_PURPOSE_PASSWORD);
    }
    fixture.loop = g_main_loop_new(NULL, FALSE);
    gboolean manual_test = g_strcmp0(g_getenv("FCITX_MANUAL_TEST"), "1") == 0;
    gboolean focus_test = g_strcmp0(g_getenv("FCITX_FOCUS_TEST"), "1") == 0;
    if (focus_test) {
        GtkWidget *box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 8);
        fixture.second = gtk_entry_new();
        gtk_box_append(GTK_BOX(box), fixture.entry);
        gtk_box_append(GTK_BOX(box), fixture.second);
        gtk_window_set_child(GTK_WINDOW(window), box);
        if (!manual_test) {
            g_timeout_add(2000, focus_second, &fixture);
            g_timeout_add(4000, focus_first, &fixture);
        }
    } else if (g_strcmp0(g_getenv("FCITX_ENTRY_BOTTOM"), "1") == 0) {
        GtkWidget *box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        GtkWidget *spacer = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_widget_set_vexpand(spacer, TRUE);
        gtk_box_append(GTK_BOX(box), spacer);
        gtk_box_append(GTK_BOX(box), fixture.entry);
        gtk_window_set_default_size(GTK_WINDOW(window), 400, 650);
        gtk_window_set_child(GTK_WINDOW(window), box);
    } else {
        gtk_window_set_child(GTK_WINDOW(window), fixture.entry);
    }
    gtk_window_present(GTK_WINDOW(window));
    gtk_widget_grab_focus(fixture.entry);
    if (g_getenv("FCITX_PASSWORD_SWITCH_MARKER"))
        g_timeout_add(50, switch_to_password_after_preedit, &fixture);
    if (g_getenv("FCITX_PRESENT_ON_FILE"))
        g_timeout_add(100, present_on_file, &fixture);
    if (g_strcmp0(g_getenv("FCITX_SURROUND_TEST"), "1") == 0)
        g_timeout_add(350, seed_surround, &fixture);
    if (manual_test || g_strcmp0(g_getenv("FCITX_CHECK_POPUP"), "1") == 0)
        g_timeout_add(manual_test ? 100 : 2500, inspect_popup, &fixture);
    gboolean sustained_test = g_strcmp0(g_getenv("FCITX_SUSTAINED_TEST"), "1") == 0;
    gboolean restart_test = g_strcmp0(g_getenv("FCITX_RESTART_TEST"), "1") == 0;
    gboolean idle_test = g_strcmp0(g_getenv("FCITX_IDLE_TEST"), "1") == 0;
    g_timeout_add(restart_test ? 60000 : idle_test ? 45000 : manual_test ? 60000 : focus_test ? 8500 : sustained_test ? 15000 : 5000,
                  finish, &fixture);
    g_main_loop_run(fixture.loop);

    const char *actual = gtk_editable_get_text(GTK_EDITABLE(fixture.entry));
    const char *expected = g_getenv("FCITX_EXPECT_TEXT");
    const char *second = focus_test ? gtk_editable_get_text(GTK_EDITABLE(fixture.second)) : NULL;
    int passed = expected && strcmp(actual, expected) == 0;
    if (focus_test)
        passed = passed && strcmp(second, "是，") == 0;
    if (g_strcmp0(g_getenv("FCITX_CHECK_POPUP"), "1") == 0)
        passed = passed && fixture.popup_seen;
    if (g_strcmp0(g_getenv("FCITX_CHECK_PREEDIT"), "1") == 0) {
        if (!fixture.preedit_seen) fputs("GTK4 preedit was not observed\n", stderr);
        passed = passed && fixture.preedit_seen;
    }
    if (g_strcmp0(g_getenv("FCITX_REJECT_PREEDIT"), "1") == 0) {
        if (fixture.preedit_seen) fputs("GTK4 preedit appeared in a sensitive field\n", stderr);
        passed = passed && !fixture.preedit_seen;
    }
    if (g_getenv("FCITX_PASSWORD_SWITCH_MARKER"))
        passed = passed && fixture.password_switched;
    if (g_getenv("FCITX_RESET_MARKER"))
        passed = passed && fixture.reset_requested;
    const char *scale_text = g_getenv("FCITX_EXPECT_SCALE");
    if (scale_text && *scale_text) {
        int expected_scale = (int)g_ascii_strtoll(scale_text, NULL, 10);
        int actual_scale = gtk_widget_get_scale_factor(window);
        if (actual_scale != expected_scale)
            fprintf(stderr, "GTK4 scale factor %d, expected %d\n", actual_scale, expected_scale);
        passed = passed && actual_scale == expected_scale;
    }
    if (passed)
        printf("GTK4 Wayland Entry: committed %s%s%s\n", actual,
               focus_test ? " / " : "", focus_test ? second : "");
    else
        fprintf(stderr, "GTK4 Wayland Entry: got '%s' / '%s', expected '%s' / '%s'\n",
                actual, second ? second : "", expected ? expected : "(unset)",
                focus_test ? "是，" : "");
    g_main_loop_unref(fixture.loop);
    if (text_widget) g_signal_handlers_disconnect_by_data(text_widget, &fixture);
    gtk_window_destroy(GTK_WINDOW(window));
    return passed ? 0 : 1;
}
