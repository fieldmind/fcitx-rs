// Minimal protocol peer for the private KWin input-method-v1 connection.
// It validates wire behavior, not KWin's compositor implementation.
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/mman.h>
#include <time.h>
#include <unistd.h>
#include <wayland-server.h>
#include <xkbcommon/xkbcommon.h>
#include "input-method-v1-server.h"

struct test_state {
    struct wl_display *display;
    struct wl_client *client;
    struct wl_resource *method;
    struct wl_resource *context;
    struct wl_resource *keyboard;
    struct wl_resource *surface;
    struct wl_resource *output;
    struct wl_resource *output2;
    struct wl_global *output2_global;
    int32_t surface_scale;
    bool panel_overlay;
    int popup_commits;
    int scaled_popup_commits;
    int unscaled_popup_commits;
    int last_popup_width;
    int last_popup_height;
    int unscaled_popup_width;
    int unscaled_popup_height;
    int hidden_commits;
    int preedit_seen;
    int preedit_serial46;
    int reset_cleared;
    bool reset_requested;
    int commit_word;
    int commit_punct;
    int forwarded;
    int forwarded_modifiers;
    bool secret_mode;
    int context_destroyed;
    int popup_before_restart;
    bool hold_releases;
    struct wl_resource *held_buffers[32];
    int held_count;
    size_t held_bytes;
};

static void noop_destroy(struct wl_client *client, struct wl_resource *resource) {
    (void)client;
    wl_resource_destroy(resource);
}

static void surface_attach(struct wl_client *client, struct wl_resource *resource,
                           struct wl_resource *buffer, int32_t x, int32_t y) {
    (void)client; (void)x; (void)y;
    wl_resource_set_user_data(resource, buffer);
}

static struct test_state *global_state;

static void surface_commit_observe(struct wl_client *client, struct wl_resource *resource) {
    (void)client;
    struct wl_resource *buffer = wl_resource_get_user_data(resource);
    if (buffer) {
        global_state->popup_commits++;
        struct wl_shm_buffer *shm = wl_shm_buffer_get(buffer);
        if (!shm) {
            fprintf(stderr, "candidate popup did not attach a SHM buffer\n");
            exit(3);
        }
        global_state->last_popup_width = wl_shm_buffer_get_width(shm);
        global_state->last_popup_height = wl_shm_buffer_get_height(shm);
        if (global_state->surface_scale == 2 &&
            global_state->unscaled_popup_width > 0 &&
            global_state->last_popup_width == 2 * global_state->unscaled_popup_width &&
            global_state->last_popup_height == 2 * global_state->unscaled_popup_height) {
            global_state->scaled_popup_commits++;
        }
        if (global_state->surface_scale == 1) {
            global_state->unscaled_popup_width = global_state->last_popup_width;
            global_state->unscaled_popup_height = global_state->last_popup_height;
            global_state->unscaled_popup_commits++;
        }
        if (global_state->hold_releases) {
            if (global_state->held_count >= 32) {
                fprintf(stderr, "too many retained popup buffers\n");
                exit(3);
            }
            global_state->held_buffers[global_state->held_count++] = buffer;
            global_state->held_bytes +=
                (size_t)wl_shm_buffer_get_stride(shm) * wl_shm_buffer_get_height(shm);
        } else {
            wl_buffer_send_release(buffer);
        }
    } else {
        global_state->hidden_commits++;
    }
}

static void surface_set_buffer_scale(struct wl_client *client,
                                     struct wl_resource *resource, int32_t scale) {
    (void)client; (void)resource;
    global_state->surface_scale = scale;
}

static void surface_damage_buffer(struct wl_client *client, struct wl_resource *resource,
                                  int32_t x, int32_t y, int32_t width, int32_t height) {
    (void)client; (void)resource; (void)x; (void)y; (void)width; (void)height;
}

static const struct wl_surface_interface surface_impl = {
    .destroy = noop_destroy,
    .attach = surface_attach,
    .commit = surface_commit_observe,
    .damage_buffer = surface_damage_buffer,
    .set_buffer_scale = surface_set_buffer_scale,
};

static void compositor_create_surface(struct wl_client *client, struct wl_resource *parent,
                                      uint32_t id) {
    (void)parent;
    struct wl_resource *surface = wl_resource_create(client, &wl_surface_interface, 4, id);
    wl_resource_set_implementation(surface, &surface_impl, NULL, NULL);
    global_state->surface = surface;
}

static void bind_output(struct wl_client *client, void *data,
                        uint32_t version, uint32_t id) {
    struct test_state *state = data;
    state->output = wl_resource_create(client, &wl_output_interface, version, id);
    wl_output_send_scale(state->output, 1);
    wl_output_send_done(state->output);
}

static void bind_output2(struct wl_client *client, void *data,
                         uint32_t version, uint32_t id) {
    struct test_state *state = data;
    state->output2 = wl_resource_create(client, &wl_output_interface, version, id);
    wl_output_send_scale(state->output2, 2);
    wl_output_send_done(state->output2);
}

static const struct wl_compositor_interface compositor_impl = {
    .create_surface = compositor_create_surface,
};

static void bind_compositor(struct wl_client *client, void *data,
                            uint32_t version, uint32_t id) {
    (void)data;
    struct wl_resource *resource = wl_resource_create(client, &wl_compositor_interface,
                                                      version, id);
    wl_resource_set_implementation(resource, &compositor_impl, NULL, NULL);
}

static void panel_overlay(struct wl_client *client, struct wl_resource *resource) {
    (void)client; (void)resource;
    global_state->panel_overlay = true;
}

static const struct zwp_input_panel_surface_v1_interface panel_surface_impl = {
    .set_overlay_panel = panel_overlay,
};

static void get_panel_surface(struct wl_client *client, struct wl_resource *parent,
                              uint32_t id, struct wl_resource *surface) {
    (void)parent; (void)surface;
    struct wl_resource *role = wl_resource_create(client,
        &zwp_input_panel_surface_v1_interface, 1, id);
    wl_resource_set_implementation(role, &panel_surface_impl, NULL, NULL);
}

static const struct zwp_input_panel_v1_interface panel_impl = {
    .get_input_panel_surface = get_panel_surface,
};

static void bind_panel(struct wl_client *client, void *data,
                       uint32_t version, uint32_t id) {
    (void)data;
    struct wl_resource *resource = wl_resource_create(client,
        &zwp_input_panel_v1_interface, version, id);
    wl_resource_set_implementation(resource, &panel_impl, NULL, NULL);
}

static void context_commit_string(struct wl_client *client, struct wl_resource *resource,
                                  uint32_t serial, const char *text) {
    (void)client; (void)resource;
    if (global_state->secret_mode || (serial != 42 && serial != 44 && serial != 46)) {
        fprintf(stderr, "unexpected text commit in sensitive context or wrong serial: %u\n", serial);
        exit(3);
    }
    if (strcmp(text, "是") == 0) global_state->commit_word++;
    if (strcmp(text, "，") == 0) global_state->commit_punct++;
}

static void context_preedit_string(struct wl_client *client, struct wl_resource *resource,
                                   uint32_t serial, const char *text, const char *commit) {
    (void)client; (void)resource; (void)commit;
    if (global_state->secret_mode && text[0]) {
        fprintf(stderr, "preedit appeared in sensitive context\n");
        exit(3);
    }
    if (serial == 44 && strcmp(text, "是") == 0) global_state->preedit_seen++;
    if (serial == 46 && strcmp(text, "是") == 0) global_state->preedit_serial46++;
    if (global_state->reset_requested && serial == 46 && !text[0])
        global_state->reset_cleared++;
}

static void context_preedit_cursor(struct wl_client *client, struct wl_resource *resource,
                                   int32_t index) {
    (void)client; (void)resource; (void)index;
}

static void context_forward_key(struct wl_client *client, struct wl_resource *resource,
                                uint32_t serial, uint32_t time, uint32_t key, uint32_t pressed) {
    (void)client; (void)resource; (void)serial; (void)time; (void)key; (void)pressed;
    global_state->forwarded++;
}

static void context_forward_modifiers(struct wl_client *client, struct wl_resource *resource,
                                      uint32_t serial, uint32_t depressed, uint32_t latched,
                                      uint32_t locked, uint32_t group) {
    (void)client; (void)resource; (void)serial; (void)depressed;
    (void)latched; (void)locked; (void)group;
    global_state->forwarded_modifiers++;
}

static void context_grab_keyboard(struct wl_client *client, struct wl_resource *resource,
                                  uint32_t id) {
    (void)resource;
    global_state->keyboard = wl_resource_create(client, &wl_keyboard_interface, 1, id);
}

static void context_destroy(struct wl_client *client, struct wl_resource *resource) {
    (void)client;
    global_state->context_destroyed++;
    wl_resource_destroy(resource);
    global_state->context = NULL;
}

static const struct zwp_input_method_context_v1_interface context_impl = {
    .destroy = context_destroy,
    .commit_string = context_commit_string,
    .preedit_string = context_preedit_string,
    .preedit_cursor = context_preedit_cursor,
    .grab_keyboard = context_grab_keyboard,
    .key = context_forward_key,
    .modifiers = context_forward_modifiers,
};

static void bind_method(struct wl_client *client, void *data,
                        uint32_t version, uint32_t id) {
    struct test_state *state = data;
    state->method = wl_resource_create(client, &zwp_input_method_v1_interface, version, id);
}

static int send_keymap(struct wl_resource *keyboard) {
    struct xkb_context *context = xkb_context_new(XKB_CONTEXT_NO_FLAGS);
    struct xkb_rule_names names = { .layout = "us" };
    struct xkb_keymap *keymap = xkb_keymap_new_from_names(context, &names,
                                                           XKB_KEYMAP_COMPILE_NO_FLAGS);
    char *text = xkb_keymap_get_as_string(keymap, XKB_KEYMAP_FORMAT_TEXT_V1);
    int fd = memfd_create("kwin-v1-mock-keymap", 0);
    size_t size = strlen(text) + 1;
    if (fd >= 0 && write(fd, text, size) == (ssize_t)size) {
        wl_keyboard_send_keymap(keyboard, WL_KEYBOARD_KEYMAP_FORMAT_XKB_V1, fd, size);
    } else {
        fd = -1;
    }
    free(text);
    xkb_keymap_unref(keymap);
    xkb_context_unref(context);
    if (fd >= 0) close(fd);
    return fd >= 0 ? 0 : -1;
}

static long milliseconds(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return ts.tv_sec * 1000 + ts.tv_nsec / 1000000;
}

int main(int argc, char **argv) {
    if (argc != 2) return 2;
    int fd = atoi(argv[1]);
    struct test_state state = {0};
    global_state = &state;
    state.display = wl_display_create();
    if (!state.display || wl_display_init_shm(state.display) < 0) return 2;
    wl_global_create(state.display, &wl_compositor_interface, 4, &state, bind_compositor);
    wl_global_create(state.display, &wl_output_interface, 2, &state, bind_output);
    wl_global_create(state.display, &zwp_input_panel_v1_interface, 1, &state, bind_panel);
    wl_global_create(state.display, &zwp_input_method_v1_interface, 1, &state, bind_method);
    state.client = wl_client_create(state.display, fd);
    if (!state.client) return 2;
    struct wl_event_loop *loop = wl_display_get_event_loop(state.display);
    long deadline = milliseconds() + 15000;
    int phase = 0;
    int pressure_attempts = 0;
    int pressure_observed = 0;
    long pressure_sent_at = 0;
    int popup_before_reset = 0;
    int preedit_before_reset = 0;
    int hidden_before_reset = 0;
    while (milliseconds() < deadline) {
        if (wl_event_loop_dispatch(loop, 10) < 0) break;
        if (phase == 0 && state.method && state.panel_overlay &&
            state.surface && state.output) {
            wl_surface_send_enter(state.surface, state.output);
            state.context = wl_resource_create(state.client,
                &zwp_input_method_context_v1_interface, 1, 0);
            wl_resource_set_implementation(state.context, &context_impl, NULL, NULL);
            zwp_input_method_v1_send_activate(state.method, state.context);
            zwp_input_method_context_v1_send_commit_state(state.context, 42);
            phase = 1;
        }
        if (phase == 1 && state.keyboard) {
            if (send_keymap(state.keyboard) < 0) return 2;
            wl_keyboard_send_modifiers(state.keyboard, 1, 0, 0, 0, 0);
            phase = 2;
        }
        if (phase == 2) {
            state.secret_mode = true;
            wl_keyboard_send_key(state.keyboard, 2, 100, 31, 1); // s
            wl_keyboard_send_key(state.keyboard, 3, 101, 31, 0);
            zwp_input_method_context_v1_send_content_type(state.context, 0x80, 8);
            zwp_input_method_context_v1_send_commit_state(state.context, 43);
            wl_keyboard_send_key(state.keyboard, 4, 102, 51, 1); // literal comma
            wl_keyboard_send_key(state.keyboard, 5, 103, 51, 0);
            phase = 21;
        }
        if (phase == 21 && state.forwarded == 2 &&
            state.commit_word == 0 && state.commit_punct == 0) {
            state.secret_mode = false;
            zwp_input_method_context_v1_send_content_type(state.context, 0, 0);
            zwp_input_method_context_v1_send_commit_state(state.context, 44);
            wl_keyboard_send_key(state.keyboard, 2, 100, 31, 1); // s
            wl_keyboard_send_key(state.keyboard, 3, 101, 31, 0);
            wl_keyboard_send_key(state.keyboard, 4, 102, 35, 1); // h
            wl_keyboard_send_key(state.keyboard, 5, 103, 35, 0);
            wl_keyboard_send_key(state.keyboard, 6, 104, 23, 1); // i
            wl_keyboard_send_key(state.keyboard, 7, 105, 23, 0);
            phase = 3;
        }
        if (phase == 3 && state.preedit_seen && state.popup_commits) {
            state.output2_global = wl_global_create(state.display,
                &wl_output_interface, 2, &state, bind_output2);
            if (!state.output2_global) return 2;
            phase = 30;
        }
        if (phase == 30 && state.output2) {
            wl_surface_send_leave(state.surface, state.output);
            wl_surface_send_enter(state.surface, state.output2);
            phase = 31;
        }
        if (phase == 31 && state.scaled_popup_commits) {
            wl_surface_send_leave(state.surface, state.output2);
            wl_global_destroy(state.output2_global);
            state.output2_global = NULL;
            pressure_observed = state.unscaled_popup_commits;
            phase = 311;
        }
        if (phase == 311 && state.unscaled_popup_commits > pressure_observed) {
            wl_surface_send_enter(state.surface, state.output);
            // Delay releases and force fresh large renders until the byte cap
            // defers one. Releasing the held buffers must render that pending frame.
            state.hold_releases = true;
            pressure_observed = state.popup_commits;
            wl_output_send_scale(state.output, 8);
            wl_output_send_done(state.output);
            pressure_attempts = 1;
            pressure_sent_at = milliseconds();
            phase = 32;
        }
        if (phase == 32 && state.popup_commits > pressure_observed) {
            pressure_observed = state.popup_commits;
            wl_output_send_scale(state.output, pressure_attempts % 2 ? 7 : 8);
            wl_output_send_done(state.output);
            pressure_attempts++;
            pressure_sent_at = milliseconds();
        }
        if (phase == 32 && pressure_attempts >= 5 &&
            milliseconds() - pressure_sent_at > 700) {
            if (state.held_count >= 16 || state.held_bytes > 64u * 1024u * 1024u ||
                state.held_bytes < 32u * 1024u * 1024u) {
                fprintf(stderr, "popup SHM byte cap failed: %d buffers, %zu bytes\n",
                    state.held_count, state.held_bytes);
                return 3;
            }
            state.hold_releases = false;
            for (int index = 0; index < state.held_count; index++) {
                wl_buffer_send_release(state.held_buffers[index]);
            }
            pressure_observed = state.popup_commits;
            phase = 33;
        }
        if (phase == 33 && state.popup_commits > pressure_observed) {
            wl_keyboard_send_key(state.keyboard, 8, 106, 51, 1); // comma
            wl_keyboard_send_key(state.keyboard, 9, 107, 51, 0);
            phase = 4;
        }
        if (phase == 4 && state.commit_word && state.commit_punct) {
            state.secret_mode = true;
            zwp_input_method_context_v1_send_content_type(state.context, 0x80, 8);
            zwp_input_method_context_v1_send_commit_state(state.context, 45);
            wl_keyboard_send_key(state.keyboard, 10, 108, 31, 1); // password: s
            wl_keyboard_send_key(state.keyboard, 11, 109, 31, 0);
            wl_keyboard_send_key(state.keyboard, 12, 110, 51, 1); // password: literal comma
            wl_keyboard_send_key(state.keyboard, 13, 111, 51, 0);
            phase = 41;
        }
        if (phase == 41 && state.forwarded == 6 &&
            state.commit_word == 1 && state.commit_punct == 1) {
            state.secret_mode = false;
            zwp_input_method_context_v1_send_content_type(state.context, 0, 0);
            zwp_input_method_context_v1_send_commit_state(state.context, 46);
            wl_keyboard_send_key(state.keyboard, 14, 112, 59, 1); // F1, not consumed
            wl_keyboard_send_key(state.keyboard, 15, 113, 59, 0);
            phase = 5;
        }
        if (phase == 5 && state.forwarded == 8 && state.forwarded_modifiers > 0) {
            state.popup_before_restart = state.popup_commits;
            puts("KWIN_V1_RESTART_READY");
            fflush(stdout);
            if (getchar() != 'x') return 2;
            wl_keyboard_send_key(state.keyboard, 16, 114, 59, 1); // F1 while daemon is down
            wl_keyboard_send_key(state.keyboard, 17, 115, 59, 0);
            phase = 6;
        }
        if (phase == 6 && state.forwarded == 10) {
            puts("KWIN_V1_FALLBACK_READY");
            fflush(stdout);
            if (getchar() != 'r') return 2;
            wl_keyboard_send_key(state.keyboard, 18, 116, 31, 1); // s
            wl_keyboard_send_key(state.keyboard, 19, 117, 31, 0);
            wl_keyboard_send_key(state.keyboard, 20, 118, 35, 1); // h
            wl_keyboard_send_key(state.keyboard, 21, 119, 35, 0);
            wl_keyboard_send_key(state.keyboard, 22, 120, 23, 1); // i
            wl_keyboard_send_key(state.keyboard, 23, 121, 23, 0);
            wl_keyboard_send_key(state.keyboard, 24, 122, 51, 1); // comma
            wl_keyboard_send_key(state.keyboard, 25, 123, 51, 0);
            phase = 7;
        }
        if (phase == 7 && state.commit_word == 2 && state.commit_punct == 2 &&
            state.popup_commits > state.popup_before_restart) {
            popup_before_reset = state.popup_commits;
            preedit_before_reset = state.preedit_serial46;
            wl_keyboard_send_key(state.keyboard, 26, 124, 31, 1); // s
            wl_keyboard_send_key(state.keyboard, 27, 125, 31, 0);
            wl_keyboard_send_key(state.keyboard, 28, 126, 35, 1); // h
            wl_keyboard_send_key(state.keyboard, 29, 127, 35, 0);
            wl_keyboard_send_key(state.keyboard, 30, 128, 23, 1); // i
            wl_keyboard_send_key(state.keyboard, 31, 129, 23, 0);
            phase = 71;
        }
        if (phase == 71 && state.preedit_serial46 > preedit_before_reset &&
            state.popup_commits > popup_before_reset) {
            hidden_before_reset = state.hidden_commits;
            state.reset_requested = true;
            zwp_input_method_context_v1_send_reset(state.context);
            phase = 72;
        }
        if (phase == 72 && state.reset_cleared &&
            state.hidden_commits > hidden_before_reset) {
            if (state.commit_word != 2 || state.commit_punct != 2) {
                fputs("KWin reset committed unfinished composition\n", stderr);
                return 3;
            }
            wl_keyboard_send_key(state.keyboard, 32, 130, 31, 1); // s
            wl_keyboard_send_key(state.keyboard, 33, 131, 31, 0);
            wl_keyboard_send_key(state.keyboard, 34, 132, 35, 1); // h
            wl_keyboard_send_key(state.keyboard, 35, 133, 35, 0);
            wl_keyboard_send_key(state.keyboard, 36, 134, 23, 1); // i
            wl_keyboard_send_key(state.keyboard, 37, 135, 23, 0);
            wl_keyboard_send_key(state.keyboard, 38, 136, 51, 1); // comma
            wl_keyboard_send_key(state.keyboard, 39, 137, 51, 0);
            phase = 73;
        }
        if (phase == 73 && state.commit_word == 3 && state.commit_punct == 3) {
            zwp_input_method_v1_send_deactivate(state.method, state.context);
            phase = 8;
        }
        if (phase == 8 && state.context_destroyed && state.hidden_commits) {
            printf("KWin v1 mock: preedit, hotplugged scale-2 panel and removal, stalled-buffer cap and recovery, commit, password bypass, key forwarding, daemon restart, reset, deactivate passed\n");
            printf("KWin v1 stalled popup: %d buffers, %zu bytes retained before release\n",
                   state.held_count, state.held_bytes);
            fflush(stdout);
            wl_display_destroy(state.display);
            return 0;
        }
        wl_display_flush_clients(state.display);
    }
    fprintf(stderr, "KWin v1 mock timeout: phase=%d attempts=%d held=%d bytes=%zu preedit=%d popup=%d last=%dx%d scale=%d word=%d punct=%d forwarded=%d modifiers=%d destroyed=%d hidden=%d\n",
        phase, pressure_attempts, state.held_count, state.held_bytes,
        state.preedit_seen, state.popup_commits, state.last_popup_width,
        state.last_popup_height, state.surface_scale, state.commit_word,
        state.commit_punct, state.forwarded, state.forwarded_modifiers,
        state.context_destroyed, state.hidden_commits);
    wl_display_destroy(state.display);
    return 1;
}
