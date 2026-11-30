#define _GNU_SOURCE
#include "wayland.h"
#include <errno.h>
#include <limits.h>
#include <poll.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <time.h>
#include <unistd.h>

uint64_t now_ns(void) {
    struct timespec ts;
    if (clock_gettime(CLOCK_MONOTONIC, &ts) < 0) die("clock_gettime");
    return (uint64_t)ts.tv_sec * 1000000000 + (uint64_t)ts.tv_nsec;
}
void die(const char *reason) {
    fprintf(stderr, "%s\n", reason);
    exit(1);
}
static void on_clock(void *data, struct wp_presentation *object, uint32_t clock_id) {
    (void)object;
    ((struct wayland *)data)->clock_id = clock_id;
}
static const struct wp_presentation_listener presentation_events = { .clock_id = on_clock };
static void on_global(void *data, struct wl_registry *r, uint32_t id, const char *name, uint32_t version) {
    struct wayland *w = data;
#define BIND(member, type, ver) if (!strcmp(name, #type)) w->member = wl_registry_bind(r,id,&type##_interface,ver)
    BIND(output, wl_output, 1);
    else BIND(compositor, wl_compositor, 4);
    else BIND(shm, wl_shm, 1);
    else BIND(seat, wl_seat, version >= 4 ? 4 : version);
    else BIND(presentation, wp_presentation, 1);
    else BIND(layers, zwlr_layer_shell_v1, 1);
    else BIND(keyboards, zwp_virtual_keyboard_manager_v1, 1);
#undef BIND
}
static void on_removed(void *data, struct wl_registry *r, uint32_t id) {
    (void)data; (void)r; (void)id;
}
static const struct wl_registry_listener registry_events = {on_global, on_removed};
void connect_wayland(struct wayland *w) {
    w->clock_id = UINT32_MAX;
    w->display = wl_display_connect(NULL);
    if (!w->display) die("connect Wayland");
    w->registry = wl_display_get_registry(w->display);
    wl_registry_add_listener(w->registry, &registry_events, w);
    if (wl_display_roundtrip(w->display) < 0) die("get Wayland globals");
    if (w->presentation) wp_presentation_add_listener(w->presentation, &presentation_events, w);
    if (wl_display_roundtrip(w->display) < 0) die("get Wayland properties");
}
void flush_wayland(struct wayland *w) {
    if (wl_display_flush(w->display) < 0 && errno != EAGAIN) die("flush Wayland");
}
void dispatch_before(struct wayland *w, uint64_t deadline) {
    while (now_ns() < deadline) {
        while (wl_display_prepare_read(w->display) != 0)
            if (wl_display_dispatch_pending(w->display) < 0) die("dispatch Wayland");
        flush_wayland(w);
        uint64_t now = now_ns();
        uint64_t remaining = deadline > now ? deadline-now : 0;
        struct pollfd fd = {.fd=wl_display_get_fd(w->display), .events=POLLIN};
        int ready = poll(&fd,1,(int)((remaining + 999999) / 1000000));
        if (ready > 0 && (fd.revents & POLLIN)) {
            if (wl_display_read_events(w->display) < 0) die("read Wayland");
        } else {
            wl_display_cancel_read(w->display);
            if (ready < 0 && errno != EINTR) die("poll Wayland");
            if (ready > 0) die("Wayland disconnected");
        }
    }
    if (wl_display_dispatch_pending(w->display) < 0) die("dispatch pending Wayland");
}
static void on_release(void *data, struct wl_buffer *buffer) {
    (void)buffer;
    ((struct pixels *)data)->available = 1;
}
static const struct wl_buffer_listener buffer_events = {on_release};
void make_pixels(struct wayland *w, struct pixels *p, uint32_t width, uint32_t height, uint32_t format) {
    if (!width || !height || width>16384 || height>16384) die("invalid buffer dimensions");
    size_t bytes = (size_t)width * height * 4;
    if (bytes > INT_MAX) die("buffer too large");
    int fd = memfd_create("rig-pixels", MFD_CLOEXEC);
    if (fd < 0 || ftruncate(fd, (off_t)bytes) < 0) die("allocate shm");
    void *memory = mmap(NULL, bytes, PROT_READ|PROT_WRITE, MAP_SHARED, fd, 0);
    if (memory == MAP_FAILED) die("map shm");
    struct wl_shm_pool *pool = wl_shm_create_pool(w->shm, fd, (int32_t)bytes);
    struct wl_buffer *buffer = wl_shm_pool_create_buffer(pool, 0, (int32_t)width, (int32_t)height, (int32_t)(width*4), format);
    wl_shm_pool_destroy(pool);
    close(fd);
    *p = (struct pixels){buffer,memory,bytes,width,height,1};
    wl_buffer_add_listener(buffer, &buffer_events, p);
}
void free_pixels(struct pixels *p) {
    if (p->buffer) wl_buffer_destroy(p->buffer);
    if (p->memory) munmap(p->memory, p->bytes);
    *p = (struct pixels){0};
}
