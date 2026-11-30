#pragma once

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct FcitxClient FcitxClient;
typedef struct FcitxPanelImage FcitxPanelImage;
typedef struct FcitxCallbacks {
    void (*commit)(void *, const char *);
    void (*update)(void *, const char *, const char *, const char *const *, size_t,
                   const char *, size_t, size_t, size_t, size_t, int, int, int);
    void (*hide)(void *);
} FcitxCallbacks;

FcitxClient *fcitx_qt6_new(void);
int fcitx_qt6_is_current(const FcitxClient *client);
void fcitx_qt6_free(FcitxClient *client);
int fcitx_qt6_request(FcitxClient *client, int op, uint32_t keysym,
                      uint32_t modifiers, const char *text, const char *candidate_text,
                      size_t cursor,
                      int x, int y, int width, int height,
                      const FcitxCallbacks *callbacks, void *user);
FcitxPanelImage *fcitx_qt6_panel_render(const char *engine, const char *input,
                                        const char *const *candidates, size_t count,
                                        size_t page_index, size_t page_count, size_t selected_slot,
                                        int vertical_candidates, int theme, int font_size,
                                        int scale);
const unsigned char *fcitx_qt6_panel_pixels(const FcitxPanelImage *image);
int fcitx_qt6_panel_width(const FcitxPanelImage *image);
int fcitx_qt6_panel_height(const FcitxPanelImage *image);
int fcitx_qt6_panel_stride(const FcitxPanelImage *image);
int fcitx_qt6_panel_candidate_region(const FcitxPanelImage *image, size_t slot,
                                     int *x, int *y, int *width, int *height);
void fcitx_qt6_panel_free(FcitxPanelImage *image);

#ifdef __cplusplus
}
#endif
