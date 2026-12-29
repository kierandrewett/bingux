// A frame recorder for tests in a private Wayland session: it captures the first output over and
// over with ext-image-copy-capture-v1 and keeps every frame the compositor presents, with the time
// the compositor gave it.
//
//   frame-recorder MAX_FRAMES
//
// MAX_FRAMES is a ceiling: the frames are kept in at most MEMORY_LIMIT bytes, so an output of many
// pixels (a 2x scale) keeps fewer than MAX_FRAMES (a note on standard error says so), and they are
// shared with the compositor in pools of at most POOL_LIMIT bytes
// (`wl_shm.create_pool` takes its size as a signed 32-bit number, so one pool for all the frames
// fails on a large output with `invalid wl_shm_pool size`; the buffer's own size is the one the
// compositor asked for, in physical pixels).
//
// The frames are kept in memory while recording and go nowhere near a disk (a busy disk stalls the
// compositor's plugins). Commands come on standard input, one per line:
//
//   start   forget the frames kept so far and begin to record; answers "ok" at once
//   stop    stop recording; answers one "frame INDEX ID FROM_NS TO_NS" line for each frame kept,
//   then
//           "done WIDTH HEIGHT STRIDE FORMAT COUNT" (FORMAT is the wl_shm format code), then the
//           COUNT kept frames as bytes, one after another, each the output's rows (STRIDE bytes
//           each, in the buffer's pixel format)
//
// A frame is "kept" when it is not the one before: the compositor answers a request with its latest
// frame at once, and the `presentation_time` of that frame is the loop iteration it was presented
// in, not a time (Gnoblin sends its tick counter as milliseconds), so it only tells one frame from
// another and gives their order. ID is that value. When a frame was on the screen is bracketed by
// this program's own CLOCK_MONOTONIC readings: it was presented after the request before the one
// that returned it was sent (FROM_NS), else that request would have returned it, and before this
// program saw it ready (TO_NS). Both are within a few milliseconds of each other unless the machine
// is busy, and are never wrong. It talks to the compositor named by WAYLAND_DISPLAY only.
//
// Built by tests/desktop/bxdesktop/frames.py with the protocols of tests/protocols/.
#define _POSIX_C_SOURCE 200809L
#define _GNU_SOURCE

#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/resource.h>
#include <time.h>
#include <unistd.h>

#include <wayland-client.h>

#include "ext-image-capture-source-v1-client-protocol.h"
#include "ext-image-copy-capture-v1-client-protocol.h"

static struct wl_shm* shm;
static struct wl_output* output;
static struct ext_output_image_capture_source_manager_v1* source_manager;
static struct ext_image_copy_capture_manager_v1* copy_manager;
static struct ext_image_copy_capture_session_v1* session;

static uint32_t width, height, format;
static bool have_format, session_done, session_stopped;

static int max_frames;
// Both limits are bytes. A pool's size is an int32 for the compositor, and a buffer's offset in it
// too.
#define POOL_LIMIT ((size_t)1 << 30)
#define MEMORY_LIMIT ((size_t)2 << 30)
static uint8_t** chunks;
static size_t frames_per_chunk, frame_bytes;
static struct wl_buffer** buffers;
static struct frame {
    uint64_t id;
    uint64_t from_ns;
    uint64_t to_ns;
}* kept;
static int count;
static bool recording;
static uint64_t last_id = UINT64_MAX;
static struct wl_display* display;
static uint64_t request_ns, previous_request_ns;

static struct ext_image_copy_capture_frame_v1* frame;
static uint64_t pending_id;

static uint64_t now_ns(void) {
    struct timespec time;
    clock_gettime(CLOCK_MONOTONIC, &time);
    return (uint64_t)time.tv_sec * 1000000000ull + (uint64_t)time.tv_nsec;
}

static void die(const char* message) {
    fprintf(stderr, "frame-recorder: %s\n", message);
    exit(1);
}

static void global(void* data, struct wl_registry* registry, uint32_t name, const char* interface,
                   uint32_t version) {
    (void)data;
    (void)version;
    if (strcmp(interface, wl_shm_interface.name) == 0)
        shm = wl_registry_bind(registry, name, &wl_shm_interface, 1);
    else if (strcmp(interface, wl_output_interface.name) == 0 && !output)
        output = wl_registry_bind(registry, name, &wl_output_interface, 1);
    else if (strcmp(interface, ext_output_image_capture_source_manager_v1_interface.name) == 0)
        source_manager = wl_registry_bind(registry, name,
                                          &ext_output_image_capture_source_manager_v1_interface, 1);
    else if (strcmp(interface, ext_image_copy_capture_manager_v1_interface.name) == 0)
        copy_manager =
            wl_registry_bind(registry, name, &ext_image_copy_capture_manager_v1_interface, 1);
}

static void global_remove(void* data, struct wl_registry* registry, uint32_t name) {
    (void)data;
    (void)registry;
    (void)name;
}

static const struct wl_registry_listener registry_listener = {global, global_remove};

static void buffer_size(void* data, struct ext_image_copy_capture_session_v1* s, uint32_t w,
                        uint32_t h) {
    (void)data;
    (void)s;
    width = w;
    height = h;
}

static void shm_format(void* data, struct ext_image_copy_capture_session_v1* s, uint32_t f) {
    (void)data;
    (void)s;
    if (!have_format) {
        format = f;
        have_format = true;
    }
}

static void dmabuf_device(void* data, struct ext_image_copy_capture_session_v1* s,
                          struct wl_array* device) {
    (void)data;
    (void)s;
    (void)device;
}

static void dmabuf_format(void* data, struct ext_image_copy_capture_session_v1* s, uint32_t f,
                          struct wl_array* modifiers) {
    (void)data;
    (void)s;
    (void)f;
    (void)modifiers;
}

static void session_done_event(void* data, struct ext_image_copy_capture_session_v1* s) {
    (void)data;
    (void)s;
    session_done = true;
}

static void stopped(void* data, struct ext_image_copy_capture_session_v1* s) {
    (void)data;
    (void)s;
    session_stopped = true;
}

static const struct ext_image_copy_capture_session_v1_listener session_listener = {
    buffer_size, shm_format, dmabuf_device, dmabuf_format, session_done_event, stopped};

static void request_frame(void) {
    frame = ext_image_copy_capture_session_v1_create_frame(session);
    extern const struct ext_image_copy_capture_frame_v1_listener frame_listener;
    ext_image_copy_capture_frame_v1_add_listener(frame, &frame_listener, NULL);
    ext_image_copy_capture_frame_v1_attach_buffer(frame, buffers[count]);
    ext_image_copy_capture_frame_v1_damage_buffer(frame, 0, 0, (int32_t)width, (int32_t)height);
    ext_image_copy_capture_frame_v1_capture(frame);
    pending_id = UINT64_MAX;
    wl_display_flush(display);
    previous_request_ns = request_ns ? request_ns : now_ns();
    request_ns = now_ns();
}

static void drop_frame(void) {
    if (frame) {
        ext_image_copy_capture_frame_v1_destroy(frame);
        frame = NULL;
    }
}

static void frame_transform(void* data, struct ext_image_copy_capture_frame_v1* f, uint32_t t) {
    (void)data;
    (void)f;
    (void)t;
}

static void frame_damage(void* data, struct ext_image_copy_capture_frame_v1* f, int32_t x,
                         int32_t y, int32_t w, int32_t h) {
    (void)data;
    (void)f;
    (void)x;
    (void)y;
    (void)w;
    (void)h;
}

static void frame_presentation_time(void* data, struct ext_image_copy_capture_frame_v1* f,
                                    uint32_t sec_hi, uint32_t sec_lo, uint32_t nsec) {
    (void)data;
    (void)f;
    uint64_t sec = ((uint64_t)sec_hi << 32) | sec_lo;
    pending_id = sec * 1000 + nsec / 1000000;
}

static void frame_ready(void* data, struct ext_image_copy_capture_frame_v1* f) {
    (void)data;
    (void)f;
    uint64_t arrived = now_ns();
    drop_frame();
    if (!recording)
        return;
    // The compositor answers a request with its latest frame at once, so a frame is asked for again
    // a little before the next one is due (the output is drawn at most every 16 ms) and not in a
    // loop that copies the same picture a thousand times a second.
    long pause_ns = 10000000;
    if (pending_id != last_id) {
        kept[count].id = pending_id;
        kept[count].from_ns = previous_request_ns;
        kept[count].to_ns = arrived;
        last_id = pending_id;
        count++;
        pause_ns = 15000000;
    }
    struct timespec pause = {0, pause_ns};
    nanosleep(&pause, NULL);
    if (count < max_frames)
        request_frame();
}

static void frame_failed(void* data, struct ext_image_copy_capture_frame_v1* f, uint32_t reason) {
    (void)data;
    (void)f;
    drop_frame();
    if (reason == EXT_IMAGE_COPY_CAPTURE_FRAME_V1_FAILURE_REASON_STOPPED || session_stopped)
        die("the capture session was stopped by the compositor");
    if (reason == EXT_IMAGE_COPY_CAPTURE_FRAME_V1_FAILURE_REASON_BUFFER_CONSTRAINTS)
        die("the output's size or format changed while recording");
    if (recording && count < max_frames) {
        struct timespec pause = {0, 5000000};
        nanosleep(&pause, NULL);
        request_frame();
    }
}

const struct ext_image_copy_capture_frame_v1_listener frame_listener = {
    frame_transform, frame_damage, frame_presentation_time, frame_ready, frame_failed};

static void start(void) {
    drop_frame();
    count = 0;
    last_id = UINT64_MAX;
    request_ns = 0;
    recording = true;
    request_frame();
    printf("ok\n");
}

int main(int argc, char** argv) {
    if (argc != 2)
        die("usage: frame-recorder MAX_FRAMES");
    max_frames = atoi(argv[1]);
    if (max_frames <= 0)
        die("MAX_FRAMES must be positive");

    // A recorder that takes the machine's time from the compositor makes the motions it records
    // slower.
    setpriority(PRIO_PROCESS, 0, 10);

    display = wl_display_connect(NULL);
    if (!display)
        die("cannot connect to the compositor");
    struct wl_registry* registry = wl_display_get_registry(display);
    wl_registry_add_listener(registry, &registry_listener, NULL);
    wl_display_roundtrip(display);
    if (!shm || !output)
        die("the compositor has no wl_shm or no output");
    if (!source_manager || !copy_manager)
        die("the compositor serves no ext-image-copy-capture-v1");

    struct ext_image_capture_source_v1* source =
        ext_output_image_capture_source_manager_v1_create_source(source_manager, output);
    session = ext_image_copy_capture_manager_v1_create_session(copy_manager, source, 0);
    ext_image_copy_capture_session_v1_add_listener(session, &session_listener, NULL);
    while (!session_done && !session_stopped)
        if (wl_display_roundtrip(display) < 0)
            die("the connection to the compositor broke");
    if (session_stopped || !have_format || !width || !height)
        die("the compositor offers no shared-memory buffer for the output");
    if (format != WL_SHM_FORMAT_ARGB8888 && format != WL_SHM_FORMAT_XRGB8888)
        die("the output's buffer format is not 32-bit RGB");

    uint32_t stride = width * 4;
    frame_bytes = (size_t)stride * height;
    frames_per_chunk = POOL_LIMIT / frame_bytes;
    if (frames_per_chunk == 0)
        die("one frame of the output is larger than a shared-memory pool can be");
    size_t most = MEMORY_LIMIT / frame_bytes;
    if (most == 0)
        most = 1;
    if ((size_t)max_frames > most) {
        fprintf(stderr,
                "frame-recorder: the output's frames are %zu bytes each: keeping at most %zu of "
                "the %d asked for\n",
                frame_bytes, most, max_frames);
        max_frames = (int)most;
    }
    buffers = calloc((size_t)max_frames, sizeof *buffers);
    kept = calloc((size_t)max_frames, sizeof *kept);
    size_t chunk_count = ((size_t)max_frames + frames_per_chunk - 1) / frames_per_chunk;
    chunks = calloc(chunk_count, sizeof *chunks);
    for (size_t chunk = 0; chunk < chunk_count; chunk++) {
        size_t first = chunk * frames_per_chunk;
        size_t here = (size_t)max_frames - first;
        if (here > frames_per_chunk)
            here = frames_per_chunk;
        size_t bytes = frame_bytes * here;
        int fd = memfd_create("frames", 0);
        if (fd < 0 || ftruncate(fd, (off_t)bytes) != 0)
            die("cannot make memory for the frames");
        chunks[chunk] = mmap(NULL, bytes, PROT_READ, MAP_SHARED, fd, 0);
        if (chunks[chunk] == MAP_FAILED)
            die("cannot map the frames");
        struct wl_shm_pool* pool = wl_shm_create_pool(shm, fd, (int32_t)bytes);
        for (size_t i = 0; i < here; i++)
            buffers[first + i] =
                wl_shm_pool_create_buffer(pool, (int32_t)(frame_bytes * i), (int32_t)width,
                                          (int32_t)height, (int32_t)stride, format);
        // The buffers keep the pool alive; the descriptor is not needed again.
        wl_shm_pool_destroy(pool);
        close(fd);
    }
    wl_display_roundtrip(display);

    char line[64];
    size_t used = 0;
    for (;;) {
        // Frames and commands both wake this loop.
        while (wl_display_prepare_read(display) != 0)
            wl_display_dispatch_pending(display);
        wl_display_flush(display);
        struct pollfd fds[2] = {{wl_display_get_fd(display), POLLIN, 0}, {0, POLLIN, 0}};
        int ready = poll(fds, 2, -1);
        if (ready < 0 && errno != EINTR) {
            wl_display_cancel_read(display);
            die("poll failed");
        }
        if (ready > 0 && (fds[0].revents & POLLIN)) {
            if (wl_display_read_events(display) < 0)
                die("the connection to the compositor broke");
        } else {
            wl_display_cancel_read(display);
        }
        wl_display_dispatch_pending(display);
        if (ready > 0 && (fds[1].revents & (POLLIN | POLLHUP))) {
            ssize_t got = read(0, line + used, sizeof line - used - 1);
            if (got <= 0)
                return 0;
            used += (size_t)got;
            char* newline;
            line[used] = 0;
            while ((newline = memchr(line, '\n', used)) != NULL) {
                *newline = 0;
                if (strcmp(line, "stop") == 0) {
                    recording = false;
                    drop_frame();
                    wl_display_roundtrip(display);
                    for (int i = 0; i < count; i++)
                        printf("frame %d %llu %llu %llu\n", i, (unsigned long long)kept[i].id,
                               (unsigned long long)kept[i].from_ns,
                               (unsigned long long)kept[i].to_ns);
                    printf("done %u %u %u %u %d\n", width, height, stride, format, count);
                    for (int i = 0; i < count; i++) {
                        const uint8_t* frame_memory = chunks[(size_t)i / frames_per_chunk] +
                                                      frame_bytes * ((size_t)i % frames_per_chunk);
                        if (fwrite(frame_memory, frame_bytes, 1, stdout) != 1)
                            die("cannot write the frames");
                    }
                    fflush(stdout);
                } else {
                    if (strcmp(line, "start") != 0) {
                        fprintf(stderr, "frame-recorder: unknown command '%s'\n", line);
                        return 2;
                    }
                    start();
                    fflush(stdout);
                }
                size_t rest = used - (size_t)(newline - line) - 1;
                memmove(line, newline + 1, rest);
                used = rest;
                line[used] = 0;
            }
        }
    }
}
