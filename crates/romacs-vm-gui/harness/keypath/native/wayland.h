#ifndef RIG_WAYLAND_H
#define RIG_WAYLAND_H
#include <wayland-client.h>
#include <stdint.h>
#include <stddef.h>
#include "presentation-time.h"
#include "virtual-keyboard-unstable-v1.h"
#include "wlr-layer-shell-unstable-v1.h"

struct wayland {
    struct wl_display *display;
    struct wl_registry *registry;
    struct wl_output *output;
    struct wl_compositor *compositor;
    struct wl_shm *shm;
    struct wl_seat *seat;
    struct wp_presentation *presentation;
    struct zwlr_layer_shell_v1 *layers;
    struct zwp_virtual_keyboard_manager_v1 *keyboards;
    uint32_t clock_id;
};
struct pixels {
    struct wl_buffer *buffer;
    void *memory;
    size_t bytes;
    uint32_t width, height;
    int available;
};
uint64_t now_ns(void);
void die(const char *reason);
void connect_wayland(struct wayland *w);
void flush_wayland(struct wayland *w);
void dispatch_before(struct wayland *w, uint64_t deadline);
void make_pixels(struct wayland *w, struct pixels *p, uint32_t width, uint32_t height, uint32_t format);
void free_pixels(struct pixels *p);
#endif
