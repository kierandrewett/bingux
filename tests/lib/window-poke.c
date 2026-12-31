/* window-poke: a Wayland client that opens one toplevel of a plain colour, destroys it a set time
 * after its first frame (or when the compositor asks it to close), and stays connected for a while
 * after that.
 *
 *   window-poke WIDTH HEIGHT CLOSE_AFTER_MS STAY_MS
 *
 * CLOSE_AFTER_MS counts from the frame callback of the first picture, which is when the compositor
 * presented the window: a test that wants a window closed a known part of the way through its open
 * motion has the client do it, with none of the delay of a key, a compositor request and a
 * toolkit's main loop. A negative CLOSE_AFTER_MS waits for the compositor's close request. The
 * window is destroyed and the connection kept for STAY_MS, so the window is gone while its client
 * is not: that is the case a compositor can keep a last picture for. The app id is `bx-poke`.
 */
#define _GNU_SOURCE
#include <errno.h>
#include <poll.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <time.h>
#include <unistd.h>
#include <wayland-client.h>

#include "xdg-shell-client-protocol.h"

static struct wl_compositor* compositor;
static struct wl_shm* shm;
static struct xdg_wm_base* wm_base;
static struct wl_surface* surface;
static struct xdg_surface* xdg_surface;
static struct xdg_toplevel* toplevel;
static struct wl_buffer* buffer;

static int width = 500, height = 320;
static long close_after_ms = -1, stay_ms = 1500;
static int painted, gone, frame_seen;
static double first_frame_ms, gone_ms;

static double now_ms(void) {
    struct timespec now;
    clock_gettime(CLOCK_MONOTONIC, &now);
    return now.tv_sec * 1000.0 + now.tv_nsec / 1e6;
}

static void make_buffer(void) {
    int stride = width * 4;
    size_t size = (size_t)stride * height;
    int fd = memfd_create("window-poke", MFD_CLOEXEC);
    if (fd < 0 || ftruncate(fd, size) < 0) {
        perror("memfd");
        exit(1);
    }
    uint32_t* pixels = mmap(NULL, size, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    if (pixels == MAP_FAILED) {
        perror("mmap");
        exit(1);
    }
    for (size_t at = 0; at < size / 4; at++)
        pixels[at] = 0xffe8e8e8;
    munmap(pixels, size);
    struct wl_shm_pool* pool = wl_shm_create_pool(shm, fd, size);
    buffer = wl_shm_pool_create_buffer(pool, 0, width, height, stride, WL_SHM_FORMAT_ARGB8888);
    wl_shm_pool_destroy(pool);
    close(fd);
}

static void frame_done(void* data, struct wl_callback* callback, uint32_t time) {
    (void)data;
    (void)time;
    wl_callback_destroy(callback);
    if (!frame_seen) {
        frame_seen = 1;
        first_frame_ms = now_ms();
    }
}

static const struct wl_callback_listener frame_listener = {.done = frame_done};

static void destroy_window(void) {
    if (gone)
        return;
    xdg_toplevel_destroy(toplevel);
    xdg_surface_destroy(xdg_surface);
    wl_surface_destroy(surface);
    wl_buffer_destroy(buffer);
    gone = 1;
    gone_ms = now_ms();
}

static void surface_configure(void* data, struct xdg_surface* surf, uint32_t serial) {
    (void)data;
    xdg_surface_ack_configure(surf, serial);
    if (painted)
        return;
    make_buffer();
    wl_surface_attach(surface, buffer, 0, 0);
    wl_surface_damage_buffer(surface, 0, 0, width, height);
    wl_callback_add_listener(wl_surface_frame(surface), &frame_listener, NULL);
    wl_surface_commit(surface);
    painted = 1;
}

static const struct xdg_surface_listener surface_listener = {.configure = surface_configure};

static void toplevel_configure(void* data, struct xdg_toplevel* top, int32_t w, int32_t h,
                               struct wl_array* states) {
    (void)data;
    (void)top;
    (void)states;
    if (!painted && w > 0 && h > 0) {
        width = w;
        height = h;
    }
}

static void toplevel_close(void* data, struct xdg_toplevel* top) {
    (void)data;
    (void)top;
    destroy_window();
}

static const struct xdg_toplevel_listener toplevel_listener = {
    .configure = toplevel_configure,
    .close = toplevel_close,
};

static void wm_ping(void* data, struct xdg_wm_base* base, uint32_t serial) {
    (void)data;
    xdg_wm_base_pong(base, serial);
}

static const struct xdg_wm_base_listener wm_listener = {.ping = wm_ping};

static void global(void* data, struct wl_registry* registry, uint32_t name, const char* interface,
                   uint32_t version) {
    (void)data;
    (void)version;
    if (!strcmp(interface, wl_compositor_interface.name))
        compositor = wl_registry_bind(registry, name, &wl_compositor_interface, 4);
    else if (!strcmp(interface, wl_shm_interface.name))
        shm = wl_registry_bind(registry, name, &wl_shm_interface, 1);
    else if (!strcmp(interface, xdg_wm_base_interface.name)) {
        wm_base = wl_registry_bind(registry, name, &xdg_wm_base_interface, 1);
        xdg_wm_base_add_listener(wm_base, &wm_listener, NULL);
    }
}

static void global_remove(void* data, struct wl_registry* registry, uint32_t name) {
    (void)data;
    (void)registry;
    (void)name;
}

static const struct wl_registry_listener registry_listener = {.global = global,
                                                              .global_remove = global_remove};

int main(int argc, char** argv) {
    if (argc != 5) {
        fprintf(stderr, "usage: window-poke WIDTH HEIGHT CLOSE_AFTER_MS STAY_MS\n");
        return 2;
    }
    width = atoi(argv[1]);
    height = atoi(argv[2]);
    close_after_ms = atol(argv[3]);
    stay_ms = atol(argv[4]);
    struct wl_display* display = wl_display_connect(NULL);
    if (!display) {
        fprintf(stderr, "window-poke: no display\n");
        return 1;
    }
    wl_registry_add_listener(wl_display_get_registry(display), &registry_listener, NULL);
    wl_display_roundtrip(display);
    if (!compositor || !shm || !wm_base) {
        fprintf(stderr, "window-poke: the compositor lacks wl_compositor, wl_shm or xdg_wm_base\n");
        return 1;
    }
    surface = wl_compositor_create_surface(compositor);
    xdg_surface = xdg_wm_base_get_xdg_surface(wm_base, surface);
    xdg_surface_add_listener(xdg_surface, &surface_listener, NULL);
    toplevel = xdg_surface_get_toplevel(xdg_surface);
    xdg_toplevel_add_listener(toplevel, &toplevel_listener, NULL);
    xdg_toplevel_set_app_id(toplevel, "bx-poke");
    xdg_toplevel_set_title(toplevel, "poke");
    wl_surface_commit(surface);

    for (;;) {
        while (wl_display_prepare_read(display) != 0)
            wl_display_dispatch_pending(display);
        wl_display_flush(display);
        double timeout = 1000.0;
        if (!gone && frame_seen && close_after_ms >= 0)
            timeout = first_frame_ms + close_after_ms - now_ms();
        else if (gone)
            timeout = gone_ms + stay_ms - now_ms();
        if (timeout < 0)
            timeout = 0;
        struct pollfd poller = {.fd = wl_display_get_fd(display), .events = POLLIN};
        int ready = poll(&poller, 1, (int)timeout + 1);
        if (ready > 0)
            wl_display_read_events(display);
        else
            wl_display_cancel_read(display);
        wl_display_dispatch_pending(display);
        if (!gone && frame_seen && close_after_ms >= 0 &&
            now_ms() >= first_frame_ms + close_after_ms)
            destroy_window();
        if (gone && now_ms() >= gone_ms + stay_ms)
            break;
    }
    wl_display_flush(display);
    return 0;
}
