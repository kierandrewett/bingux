// The stall canary of the desktop session tests: how often, and by how much, this machine charges a
// thread CPU time it did not use.
//
//   stall-canary [WORK_US [SLEEP_US]]      (2000 and 450000 by default)
//
// On an oversubscribed virtual machine the host takes the virtual CPU away from a running thread
// for tens of milliseconds, and the guest charges that time to the thread's CPU clock
// (`CLOCK_THREAD_CPUTIME_ID`): a thread that does 2 ms of work is then charged about 65 to 70 ms,
// with no run-queue wait and no sleep to explain it (docs/desktop-testing.md, "The turn budget").
// The shell's turn budget is judged on that clock, so the session tests need the rate and the size
// of the stall on the same machine in the same minutes as the turns they judge
// (`bxdesktop.logs.judge_turns`).
//
// The program does a fixed amount of arithmetic (WORK_US of CPU time when nothing interferes:
// calibrated at the start, best of many runs), sleeps SLEEP_US, and repeats. It uses the heap for
// nothing and writes with `write(2)`, one line each time:
//
//   canary start work_us=<calibrated work> sleep_us=<sleep>     once
//   canary stall n=<burst> at_ms=<since start> cpu_us=<charged> wall_us=<elapsed>   for each burst
//   charged over STALL_US (5 ms) canary bursts n=<bursts so far> at_ms=<since start>        every
//   HEARTBEAT bursts, so the rate is known without a stall
//
// Standard output is the log. The program never ends by itself: the harness starts it through
// `procguard.popen` (its own process group, `PR_SET_PDEATHSIG`), and it is a measurement, not load:
// 2 ms of work in each 452 ms is 0.44% of one CPU. A stall hits a burst whatever the sleep before
// it (measured: 6.3% of 2 ms bursts after a 5 ms sleep, 6.1% after a 100 ms one), so the rate does
// not need short sleeps; it does need the burst to be long (1 of 3470 bursts of 0.1 ms was hit).
#define _GNU_SOURCE
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>
#include <unistd.h>

// A burst charged more than the shell's turn budget is a stall
// (`bingux_shell_host::timing::BUDGET`).
#define STALL_US 5000
#define HEARTBEAT 8
#define CALIBRATION_RUNS 40
#define CALIBRATION_ITERATIONS 200000ull

static inline uint64_t ns(clockid_t clock) {
    struct timespec t;
    clock_gettime(clock, &t);
    return (uint64_t)t.tv_sec * 1000000000ull + (uint64_t)t.tv_nsec;
}

static volatile uint64_t sink;

// xorshift64 over `iterations` steps: the dependent chain keeps the compiler from shortening the
// loop and the work does not touch memory.
static void work(uint64_t iterations) {
    uint64_t x = 88172645463325252ull;
    for (uint64_t i = 0; i < iterations; i++) {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
    }
    sink = x;
}

static void say(const char* format, ...) __attribute__((format(printf, 1, 2)));
static void say(const char* format, ...) {
    char line[160];
    __builtin_va_list args;
    __builtin_va_start(args, format);
    int length = vsnprintf(line, sizeof line, format, args);
    __builtin_va_end(args);
    if (length > 0) {
        ssize_t written = write(STDOUT_FILENO, line,
                                (size_t)length < sizeof line ? (size_t)length : sizeof line - 1);
        (void)written;
    }
}

int main(int argc, char** argv) {
    uint64_t work_us = argc > 1 ? strtoull(argv[1], NULL, 10) : 2000;
    uint64_t sleep_us = argc > 2 ? strtoull(argv[2], NULL, 10) : 450000;
    if (work_us == 0 || sleep_us == 0) {
        return 2;
    }
    // The least CPU time of many short runs is the work with no stall in it.
    uint64_t best = UINT64_MAX;
    for (int run = 0; run < CALIBRATION_RUNS; run++) {
        uint64_t before = ns(CLOCK_THREAD_CPUTIME_ID);
        work(CALIBRATION_ITERATIONS);
        uint64_t spent = ns(CLOCK_THREAD_CPUTIME_ID) - before;
        if (spent > 0 && spent < best) {
            best = spent;
        }
    }
    if (best == UINT64_MAX) {
        return 3;
    }
    uint64_t iterations =
        (uint64_t)((double)CALIBRATION_ITERATIONS * (double)work_us * 1000.0 / (double)best);
    uint64_t began = ns(CLOCK_MONOTONIC);
    say("canary start work_us=%llu sleep_us=%llu\n", (unsigned long long)work_us,
        (unsigned long long)sleep_us);
    struct timespec rest = {.tv_sec = (time_t)(sleep_us / 1000000),
                            .tv_nsec = (long)(sleep_us % 1000000) * 1000};
    for (uint64_t burst = 1;; burst++) {
        uint64_t wall = ns(CLOCK_MONOTONIC);
        uint64_t cpu = ns(CLOCK_THREAD_CPUTIME_ID);
        work(iterations);
        uint64_t cpu_us = (ns(CLOCK_THREAD_CPUTIME_ID) - cpu) / 1000;
        uint64_t now = ns(CLOCK_MONOTONIC);
        if (cpu_us > STALL_US) {
            say("canary stall n=%llu at_ms=%llu cpu_us=%llu wall_us=%llu\n",
                (unsigned long long)burst, (unsigned long long)((now - began) / 1000000),
                (unsigned long long)cpu_us, (unsigned long long)((now - wall) / 1000));
        } else if (burst % HEARTBEAT == 0) {
            say("canary bursts n=%llu at_ms=%llu\n", (unsigned long long)burst,
                (unsigned long long)((now - began) / 1000000));
        }
        nanosleep(&rest, NULL);
    }
}
