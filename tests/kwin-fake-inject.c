#include <stdio.h>
#include <stdlib.h>
#include <stdint.h>
#include <string.h>
#include <unistd.h>
#include <wayland-client.h>
#include "fake-input-client.h"

static struct org_kde_kwin_fake_input *input;

static void on_global(void *data, struct wl_registry *registry,
                      uint32_t name, const char *interface, uint32_t version) {
    (void)data;
    if (strcmp(interface, org_kde_kwin_fake_input_interface.name) == 0 && version >= 4) {
        input = wl_registry_bind(registry, name, &org_kde_kwin_fake_input_interface,
                                 version < 6 ? version : 6);
    }
}

static void on_remove(void *data, struct wl_registry *registry, uint32_t name) {
    (void)data; (void)registry; (void)name;
}

static uint32_t evdev_key(char character) {
    switch (character) {
        case 's': return 31;
        case 'h': return 35;
        case 'i': return 23;
        case 'a': return 30;
        case 'n': return 49;
        case 'o': return 24;
        case 'j': return 36;
        case 'e': return 18;
        case ' ': return 57;
        case ',': return 51;
        case '.': return 52;
        case '\t': return 15;
        default: return 0;
    }
}

static void send_key(struct wl_display *display, uint32_t key, uint32_t state) {
    org_kde_kwin_fake_input_keyboard_key(input, key, state);
    wl_display_flush(display);
    usleep(50000);
}

int main(int argc, char **argv) {
    if (argc > 2) return 2;
    const char *sequence = argc == 2 ? argv[1] : "shi,";
    struct wl_display *display = wl_display_connect(NULL);
    if (!display) return 2;
    struct wl_registry *registry = wl_display_get_registry(display);
    static const struct wl_registry_listener listener = { on_global, on_remove };
    wl_registry_add_listener(registry, &listener, NULL);
    if (wl_display_roundtrip(display) < 0 || !input) {
        fprintf(stderr, "KWin fake-input interface unavailable\n");
        return 2;
    }
    org_kde_kwin_fake_input_authenticate(input, "fcitx-rs-test", "isolated KWin input test");
    wl_display_roundtrip(display);
    for (const char *cursor = sequence; *cursor; ++cursor) {
        if (*cursor == '@') {
            send_key(display, 29, 1); /* Ctrl down */
            send_key(display, 57, 1); /* Space down */
            send_key(display, 57, 0); /* Space up */
            send_key(display, 29, 0); /* Ctrl up */
            continue;
        }
        if (*cursor == '^') {
            send_key(display, 29, 1); /* Ctrl down */
            send_key(display, 31, 1); /* S down */
            send_key(display, 31, 0); /* S up */
            send_key(display, 29, 0); /* Ctrl up */
            continue;
        }
        uint32_t key = evdev_key(*cursor);
        if (!key) {
            fprintf(stderr, "Unsupported fake-input character: %c\n", *cursor);
            return 2;
        }
        send_key(display, key, 1);
        send_key(display, key, 0);
    }
    wl_display_roundtrip(display);
    wl_display_disconnect(display);
    return 0;
}
