#define _POSIX_C_SOURCE 200809L
/* Keep headless output commits going between application repaints. */
#include "wayland.h"
#include <stdlib.h>
#include <time.h>

#define SIDE 24
#define BUFFER_COUNT 8

struct flip {
    struct wayland w;
    struct wl_surface *surface;
    struct pixels pixels[BUFFER_COUNT];
    int configured, frame_ready;
};

static void frame_done(void *data, struct wl_callback *callback, uint32_t ms) {
    (void)ms;
    ((struct flip *)data)->frame_ready = 1;
    wl_callback_destroy(callback);
}

static const struct wl_callback_listener frames = {.done = frame_done};

static void configured(void *data, struct zwlr_layer_surface_v1 *surface,
                       uint32_t serial, uint32_t width, uint32_t height) {
    (void)width;
    (void)height;
    zwlr_layer_surface_v1_ack_configure(surface, serial);
    ((struct flip *)data)->configured = 1;
}

static void closed(void *data, struct zwlr_layer_surface_v1 *surface) {
    (void)data;
    (void)surface;
    die("heartbeat surface closed");
}

static const struct zwlr_layer_surface_v1_listener surfaces = {configured, closed};

static void open_layer(struct flip *f) {
    f->surface = wl_compositor_create_surface(f->w.compositor);
    struct zwlr_layer_surface_v1 *layer = zwlr_layer_shell_v1_get_layer_surface(
        f->w.layers, f->surface, f->w.output, ZWLR_LAYER_SHELL_V1_LAYER_OVERLAY, "keypath-heartbeat");
    zwlr_layer_surface_v1_add_listener(layer, &surfaces, f);
    zwlr_layer_surface_v1_set_size(layer, SIDE, SIDE);
    zwlr_layer_surface_v1_set_anchor(layer, ZWLR_LAYER_SURFACE_V1_ANCHOR_BOTTOM |
        ZWLR_LAYER_SURFACE_V1_ANCHOR_RIGHT);
    zwlr_layer_surface_v1_set_exclusive_zone(layer, -1);
    struct wl_region *input = wl_compositor_create_region(f->w.compositor);
    wl_surface_set_input_region(f->surface, input);
    wl_region_destroy(input);
    wl_surface_commit(f->surface);
    while (!f->configured)
        if (wl_display_dispatch(f->w.display) < 0) die("configure heartbeat");
}

static void commit(struct flip *f, uint32_t color) {
    struct pixels *p = NULL;
    for (int i = 0; i < BUFFER_COUNT; i++)
        if (f->pixels[i].available) { p = &f->pixels[i]; break; }
    if (!p) die("heartbeat ran out of buffers");
    p->available = 0;
    uint32_t *fill = p->memory;
    for (size_t i = 0; i < SIDE * SIDE; i++) fill[i] = color;
    f->frame_ready = 0;
    struct wl_callback *callback = wl_surface_frame(f->surface);
    wl_callback_add_listener(callback, &frames, f);
    wl_surface_attach(f->surface, p->buffer, 0, 0);
    wl_surface_damage_buffer(f->surface, 0, 0, SIDE, SIDE);
    wl_surface_commit(f->surface);
    flush_wayland(&f->w);
}

int main(void) {
    struct flip f = {0};
    connect_wayland(&f.w);
    if (!f.w.layers || !f.w.shm || !f.w.compositor || !f.w.output ||
            f.w.clock_id != CLOCK_MONOTONIC)
        die("heartbeat requires layer-shell, shm, output and CLOCK_MONOTONIC presentation");
    open_layer(&f);
    for (int i = 0; i < BUFFER_COUNT; i++)
        make_pixels(&f.w, &f.pixels[i], SIDE, SIDE, WL_SHM_FORMAT_XRGB8888);
    for (uint32_t i = 0;; i++) {
        commit(&f, UINT32_C(0xffa00000) | (i & 255));
        while (!f.frame_ready)
            if (wl_display_dispatch(f.w.display) < 0) die("wait for heartbeat callback");
    }
}
