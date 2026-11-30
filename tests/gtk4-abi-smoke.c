#include <gio/gio.h>
#include <gtk/gtk.h>
#include <gtk/gtkimmodule.h>
#include <stdio.h>

int main(void) {
    gtk_init();

    GtkIMContext *selected = gtk_im_multicontext_new();
    const char *selected_id = gtk_im_multicontext_get_context_id(GTK_IM_MULTICONTEXT(selected));
    if (g_strcmp0(selected_id, "fcitx-rs") != 0) {
        fprintf(stderr, "GTK selected %s instead of fcitx-rs\n", selected_id ? selected_id : "(null)");
        return 1;
    }
    g_object_unref(selected);

    GIOExtensionPoint *point = g_io_extension_point_lookup(GTK_IM_MODULE_EXTENSION_POINT_NAME);
    GIOExtension *extension = point ? g_io_extension_point_get_extension_by_name(point, "fcitx-rs") : NULL;
    if (!extension || !g_type_is_a(g_io_extension_get_type(extension), GTK_TYPE_IM_CONTEXT)) {
        fputs("GTK did not register a fcitx-rs input context\n", stderr);
        return 1;
    }

    GtkIMContext *context = g_object_new(g_io_extension_get_type(extension), NULL);
    GtkWidget *entry = g_object_ref_sink(gtk_entry_new());
    GdkRectangle caret = {4, 4, 2, 18};
    gtk_im_context_set_client_widget(context, entry);
    gtk_im_context_set_cursor_location(context, &caret);
    gtk_im_context_focus_in(context);
    gtk_im_context_focus_out(context);
    gtk_im_context_set_client_widget(context, NULL);
    g_object_unref(entry);
    g_object_unref(context);
    puts("GTK4 ABI smoke: loaded and instantiated fcitx-rs");
    return 0;
}
