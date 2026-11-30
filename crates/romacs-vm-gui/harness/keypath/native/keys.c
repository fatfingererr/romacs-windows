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

static uint32_t shift_mask(struct zwp_virtual_keyboard_v1 *keyboard) {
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
    if (shift >= 32) die("missing XKB Shift modifier");
    xkb_keymap_unref(map);
    xkb_context_unref(context);
    return UINT32_C(1) << shift;
}
int main(void) {
    struct wayland w={0};
    connect_wayland(&w);
    if (!w.keyboards || !w.seat) die("requires a Wayland seat and virtual keyboard");
    struct zwp_virtual_keyboard_v1 *keyboard=zwp_virtual_keyboard_manager_v1_create_virtual_keyboard(w.keyboards,w.seat);
    if (w.clock_id != CLOCK_MONOTONIC) die("requires CLOCK_MONOTONIC presentation");
    uint32_t shift = shift_mask(keyboard);
    if (wl_display_roundtrip(w.display)<0) die("create virtual keyboard");
    printf("{\"type\":\"ready\",\"clock_id\":%u}\n", w.clock_id);
    fflush(stdout);
    char line[128];
    while (fgets(line,sizeof line,stdin)) {
        uint64_t id, target, hold_ns;
        uint32_t code, shifted;
        if (sscanf(line, "%"SCNu64" %"SCNu64" %"SCNu32" %"SCNu32" %"SCNu64,
                   &id, &target, &code, &shifted, &hold_ns) != 5 || code > 767 ||
            shifted > 1 || hold_ns > UINT64_C(10000000000))
            die("key command: id monotonic_ns evdev_code shift hold_ns");
        dispatch_before(&w, target);
        zwp_virtual_keyboard_v1_modifiers(keyboard, shifted ? shift : 0, 0, 0, 0);
        uint64_t sent = now_ns();
        zwp_virtual_keyboard_v1_key(keyboard, (uint32_t)(sent / 1000000),
                                   code, WL_KEYBOARD_KEY_STATE_PRESSED);
        flush_wayland(&w);
        uint64_t flushed = now_ns();
        printf("{\"type\":\"down\",\"id\":%"PRIu64",\"code\":%u,\"shift\":%u,"
               "\"planned_ns\":%"PRIu64",\"sent_ns\":%"PRIu64",\"flushed_ns\":%"PRIu64"}\n",
               id, code, shifted, target, sent, flushed);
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
