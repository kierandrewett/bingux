/* Preloaded into the compositor by `shell-memory-all.py --trim`: SIGUSR2 runs glibc's
 * `malloc_trim(0)`, which gives every arena's free pages back to the kernel. What a reading of
 * /proc/PID/smaps loses by it is memory the allocator held without a use. */
#define _GNU_SOURCE
#include <malloc.h>
#include <signal.h>
#include <stdio.h>

static void trim(int signal_number) {
    (void)signal_number;
    malloc_trim(0);
}

__attribute__((constructor)) static void install(void) {
    signal(SIGUSR2, trim);
}
