/* A GTK reset discards open composition and keeps the context usable. */
#include <gtk/gtk.h>
#include <stdio.h>
#include <string.h>

static char committed[128];

static void on_commit(GtkIMContext *context, const gchar *text, gpointer data) {
    (void)context;
    (void)data;
    g_strlcat(committed, text, sizeof committed);
}

static gboolean key(GtkIMContext *context, guint keyval) {
    GdkEventKey event = {0};
    event.type = GDK_KEY_PRESS;
    event.keyval = keyval;
    return gtk_im_context_filter_keypress(context, &event);
}

int main(int argc, char **argv) {
    gtk_init(&argc, &argv);
    GtkIMContext *context = gtk_im_multicontext_new();
    g_signal_connect(context, "commit", G_CALLBACK(on_commit), NULL);
    gtk_im_context_focus_in(context);
    const char *id = gtk_im_multicontext_get_context_id(GTK_IM_MULTICONTEXT(context));
    if (g_strcmp0(id, "fcitx-rs") != 0) {
        fprintf(stderr, "GTK3 selected %s instead of fcitx-rs\n", id);
        return 1;
    }
    if (!key(context, GDK_KEY_s) || !key(context, GDK_KEY_h) ||
        !key(context, GDK_KEY_i)) return 2;
    gtk_im_context_reset(context);
    if (committed[0]) {
        fprintf(stderr, "GTK3 reset committed %s\n", committed);
        return 3;
    }
    if (!key(context, GDK_KEY_s) || !key(context, GDK_KEY_h) ||
        !key(context, GDK_KEY_i) || !key(context, GDK_KEY_space)) return 4;
    if (strcmp(committed, "是") != 0) {
        fprintf(stderr, "GTK3 post-reset composition committed %s\n", committed);
        return 5;
    }
    gtk_im_context_focus_out(context);
    g_object_unref(context);
    puts("GTK3 reset discarded preedit; next composition committed 是");
    return 0;
}
