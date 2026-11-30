#include <gtk/gtk.h>
#include <stdio.h>

static void on_commit(GtkIMContext *context, const gchar *text, gpointer user) {
    (void)context;
    g_string_append((GString *)user, text);
}

int main(void) {
    gtk_init(NULL, NULL);
    GtkIMContext *context = gtk_im_multicontext_new();
    gtk_im_context_focus_in(context);
    const char *selected = gtk_im_multicontext_get_context_id(GTK_IM_MULTICONTEXT(context));
    if (g_strcmp0(selected, "fcitx-rs") != 0) {
        fprintf(stderr, "GTK3 selected %s instead of fcitx-rs\n", selected ? selected : "(null)");
        return 1;
    }
    GString *committed = g_string_new("");
    g_signal_connect(context, "commit", G_CALLBACK(on_commit), committed);
    if (g_getenv("FCITX_GTK3_TYPE_PROOF")) {
        const guint keys[] = { GDK_KEY_s, GDK_KEY_h, GDK_KEY_i, GDK_KEY_comma };
        for (guint i = 0; i < G_N_ELEMENTS(keys); i++) {
            GdkEvent *event = gdk_event_new(GDK_KEY_PRESS);
            event->key.keyval = keys[i];
            gboolean handled = gtk_im_context_filter_keypress(context, &event->key);
            gdk_event_free(event);
            if (!handled) {
                fprintf(stderr, "GTK3 did not handle key %u\n", keys[i]);
                return 1;
            }
        }
        if (g_strcmp0(committed->str, "是，") != 0) {
            fprintf(stderr, "GTK3 committed '%s' instead of '是，'\n", committed->str);
            return 1;
        }
        printf("GTK3 type proof: committed %s through the IM context\n", committed->str);
    }
    gtk_im_context_focus_out(context);
    if (!g_type_from_name("FcitxGtk3Context")) {
        fputs("GTK3 did not instantiate the fcitx-rs context\n", stderr);
        return 1;
    }
    g_object_unref(context);
    g_string_free(committed, TRUE);
    puts("GTK3 ABI smoke: loaded and instantiated fcitx-rs");
    return 0;
}
