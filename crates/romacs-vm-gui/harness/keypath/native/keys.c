#define _GNU_SOURCE
#include "wayland.h"
#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <time.h>
#include <unistd.h>
#include <xkbcommon/xkbcommon.h>

struct modifier_masks {
    uint32_t shift, control;
};

static struct modifier_masks modifier_masks(struct zwp_virtual_keyboard_v1 *keyboard) {
    struct xkb_context *context=xkb_context_new(XKB_CONTEXT_NO_FLAGS);
    if (!context) die("create xkb context");
    struct xkb_rule_names names={.layout="us"};
    struct xkb_keymap *map=xkb_keymap_new_from_names(context,&names,XKB_KEYMAP_COMPILE_NO_FLAGS);
    if (!map) die("create US keymap");
    char *text=xkb_keymap_get_as_string(map,XKB_KEYMAP_FORMAT_TEXT_V1);
    if (!text) die("serialize US keymap");
    size_t bytes=strlen(text)+1;
    int fd=memfd_create("rig-us-keymap",MFD_CLOEXEC);
    if (fd<0 || write(fd,text,bytes)!=(ssize_t)bytes) die("write US keymap");
    zwp_virtual_keyboard_v1_keymap(keyboard,WL_KEYBOARD_KEYMAP_FORMAT_XKB_V1,fd,(uint32_t)bytes);
    close(fd);
    free(text);
    xkb_mod_index_t shift = xkb_keymap_mod_get_index(map, XKB_MOD_NAME_SHIFT);
    xkb_mod_index_t control = xkb_keymap_mod_get_index(map, XKB_MOD_NAME_CTRL);
    if (shift >= 32 || control >= 32) die("missing XKB Shift or Control modifier");
    xkb_keymap_unref(map);
    xkb_context_unref(context);
    return (struct modifier_masks){UINT32_C(1) << shift, UINT32_C(1) << control};
}
struct repeat_settings {
    int32_t rate, delay;
};

static void client_keymap(void *data, struct wl_keyboard *keyboard, uint32_t format,
                          int32_t fd, uint32_t size) {
    (void)data; (void)keyboard; (void)format; (void)size;
    close(fd);
}

static void client_enter(void *data, struct wl_keyboard *keyboard, uint32_t serial,
                         struct wl_surface *surface, struct wl_array *keys) {
    (void)data; (void)keyboard; (void)serial; (void)surface; (void)keys;
}

static void client_leave(void *data, struct wl_keyboard *keyboard, uint32_t serial,
                         struct wl_surface *surface) {
    (void)data; (void)keyboard; (void)serial; (void)surface;
}

static void client_key(void *data, struct wl_keyboard *keyboard, uint32_t serial,
                       uint32_t stamp, uint32_t key, uint32_t state) {
    (void)data; (void)keyboard; (void)serial; (void)stamp; (void)key; (void)state;
}

static void client_modifiers(void *data, struct wl_keyboard *keyboard, uint32_t serial,
                             uint32_t depressed, uint32_t latched, uint32_t locked, uint32_t group) {
    (void)data; (void)keyboard; (void)serial; (void)depressed; (void)latched; (void)locked; (void)group;
}

static void client_repeat(void *data, struct wl_keyboard *keyboard, int32_t rate, int32_t delay) {
    (void)keyboard;
    *(struct repeat_settings *)data = (struct repeat_settings){rate, delay};
}

static const struct wl_keyboard_listener keyboard_events = {
    .keymap = client_keymap, .enter = client_enter, .leave = client_leave,
    .key = client_key, .modifiers = client_modifiers, .repeat_info = client_repeat,
};

int main(void) {
    struct wayland w={0};
    connect_wayland(&w);
    if (!w.keyboards || !w.seat) die("requires a Wayland seat and virtual keyboard");
    struct zwp_virtual_keyboard_v1 *keyboard=zwp_virtual_keyboard_manager_v1_create_virtual_keyboard(w.keyboards,w.seat);
    if (w.clock_id != CLOCK_MONOTONIC) die("requires CLOCK_MONOTONIC presentation");
    struct modifier_masks masks = modifier_masks(keyboard);
    if (wl_display_roundtrip(w.display)<0) die("create virtual keyboard");
    struct repeat_settings repeat = {-1, -1};
    struct wl_keyboard *client = wl_seat_get_keyboard(w.seat);
    wl_keyboard_add_listener(client, &keyboard_events, &repeat);
    if (wl_display_roundtrip(w.display)<0 || repeat.rate < 0 || repeat.delay < 0)
        die("read the seat's wl_keyboard.repeat_info");
    printf("{\"type\":\"ready\",\"clock_id\":%u,\"repeat_rate\":%d,\"repeat_delay_ms\":%d,\"modifiers\":3}\n",
           w.clock_id, repeat.rate, repeat.delay);
    wl_keyboard_release(client);
    fflush(stdout);
    char line[128];
    uint64_t previous_sent = 0;
    while (fgets(line,sizeof line,stdin)) {
        uint64_t id, target, hold_ns, spacing;
        uint32_t code, mods;
        if (sscanf(line, "%"SCNu64" %"SCNu64" %"SCNu32" %"SCNu32" %"SCNu64" %"SCNu64,
                   &id, &target, &code, &mods, &hold_ns, &spacing) != 6 || code > 767 ||
            mods > 3 || hold_ns > UINT64_C(10000000000) || spacing > UINT64_C(10000000000))
            die("key command: id monotonic_ns evdev_code modifiers(1 Shift, 2 Control) hold_ns minimum_spacing_ns");
        uint32_t depressed = (mods & 1 ? masks.shift : 0) | (mods & 2 ? masks.control : 0);
        uint64_t earliest = previous_sent + spacing;
        dispatch_before(&w, earliest > target ? earliest : target);
        zwp_virtual_keyboard_v1_modifiers(keyboard, depressed, 0, 0, 0);
        uint64_t sent = now_ns();
        previous_sent = sent;
        zwp_virtual_keyboard_v1_key(keyboard, (uint32_t)(sent / 1000000),
                                   code, WL_KEYBOARD_KEY_STATE_PRESSED);
        flush_wayland(&w);
        uint64_t flushed = now_ns();
        printf("{\"type\":\"down\",\"id\":%"PRIu64",\"code\":%u,\"mods\":%u,"
               "\"planned_ns\":%"PRIu64",\"sent_ns\":%"PRIu64",\"flushed_ns\":%"PRIu64"}\n",
               id, code, mods, target, sent, flushed);
        fflush(stdout);
        dispatch_before(&w, sent + hold_ns);
        uint64_t released = now_ns();
        zwp_virtual_keyboard_v1_key(keyboard, (uint32_t)(released / 1000000),
                                   code, WL_KEYBOARD_KEY_STATE_RELEASED);
        zwp_virtual_keyboard_v1_modifiers(keyboard, 0, 0, 0, 0);
        flush_wayland(&w);
        printf("{\"type\":\"up\",\"id\":%"PRIu64",\"sent_ns\":%"PRIu64"}\n", id, released);
        fflush(stdout);
    }
    zwp_virtual_keyboard_v1_destroy(keyboard);
    wl_display_disconnect(w.display);
    return 0;
}
