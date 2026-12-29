// The stall canary of the desktop session tests: how often, and by how much, this machine charges a
// thread CPU time it did not use.
//
//   stall-canary [WORK_US [SLEEP_US [THREADS [SHORT_US]]]]      (2000, 100000, 6 and 500 by
//   default)
//
// On an oversubscribed virtual machine the host takes the virtual CPU away from a running thread
// for tens of milliseconds, and the guest charges that time to the thread's CPU clock
// (`CLOCK_THREAD_CPUTIME_ID`): a thread that does 2 ms of work is then charged about 65 to 70 ms,
// with no run-queue wait and no sleep to explain it (docs/desktop-testing.md, "The turn budget").
// The shell's turn budget is judged on that clock, so the session tests need the rate and the size
// of the stall on the same machine in the same minutes as the turns they judge
// (`bxdesktop.logs.judge_turns`).
//
// A burst is a few rounds of what a turn of the shell does most: map a megabyte of fresh memory,
// write a byte to each of its 256 pages, unmap it. Stalls hit that work three times as often as
// the same CPU time of arithmetic (0.43 ms of it: 4.4% of each millisecond against 1.4%, on the
// build machine at a load of 90), and they hit the turns of the shell at the same 4.4 to 6.9% of
// each millisecond: a canary that does arithmetic measures a rate that the shell's turns do not
// have (docs/desktop-testing.md, "What the canary does in a burst").
//
// Each of THREADS threads runs bursts of about WORK_US of CPU time (calibrated at the start, best
// of many runs, so the work is a whole number of rounds), sleeps SLEEP_US, and repeats. A third of
// the threads (2 of 6; none when SHORT_US is 0) run bursts of about SHORT_US instead: the rate at
// which stalls hit falls with the length of the burst, and the two lengths measure by how much
// (`bxdesktop.logs.measured_exponent`). The threads start a share of a sleep apart. The program
// writes with `write(2)` (one call a line, so lines of different threads do not mix):
//
//   canary start work_us=<work> sleep_us=<sleep> threads=<threads> [short_us=<short work>]     once
//   canary stall n=<burst> at_ms=<since start> cpu_us=<charged> wall_us=<elapsed> work_us=<the
//   burst's work> short=<short bursts so far>                 for each burst charged over STALL_US
//   (5 ms) canary bursts n=<bursts so far> at_ms=<since start> short=<short bursts so far>
//                                                              every HEARTBEAT bursts, so the rate
//                                                              is known without a stall
//
// `work_us` is the calibrated length of the burst, not the requested one. `n` counts the bursts of
// all threads together. Standard output is the log. The program never ends by itself: the harness
// starts it through `procguard.popen` (its own process group, `PR_SET_PDEATHSIG`), and it is a
// measurement, not load: 4 threads of 2 ms and 2 of 0.5 ms in each 102 ms are 8.8% of one CPU on an
// idle machine (1.1% of 8), and less on the build machine, where a thread that sleeps wakes 60 ms
// late at the median. A stall hits a burst whatever the sleep before it (6.3% of 2 ms bursts after
// a 5 ms sleep, 6.1% after a 100 ms one), so the rate does not need short sleeps. It needs many
// bursts: a 25 s session with 600 long ones reads its stall rate at an upper bound 1.4 times the
// rate, one with 100 (the old canary's) 2.4 times at a rate of 3% (docs/desktop-testing.md, "How
// many bursts").
#define _GNU_SOURCE
#include <pthread.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/mman.h>
#include <time.h>
#include <unistd.h>

// A burst charged more than the shell's turn budget is a stall
// (`bingux_shell_host::timing::BUDGET`).
#define STALL_US 5000
#define HEARTBEAT 8
#define CALIBRATION_RUNS 40
#define ROUND_BYTES (1u << 20)
#define PAGE_BYTES 4096u
#define MAX_THREADS 16

static inline uint64_t ns(clockid_t clock) {
    struct timespec t;
    clock_gettime(clock, &t);
    return (uint64_t)t.tv_sec * 1000000000ull + (uint64_t)t.tv_nsec;
}

static volatile char sink;

static void say(const char* format, ...) __attribute__((format(printf, 1, 2)));

static volatile int g_mmap_failed;

// One round of a burst: fresh memory is mapped, one byte of each page is written, and the memory
// is unmapped. The pages are new each time, so each write is a page fault. Where the memory cannot
// be mapped the burst is shorter than it should be and would be counted as no stall, so the canary
// says so, once, and the judge reads the session as unmeasured (`canary mmap failed`).
static void round_of_work(void) {
    char* memory =
        mmap(NULL, ROUND_BYTES, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    if (memory == MAP_FAILED) {
        if (!__sync_lock_test_and_set(&g_mmap_failed, 1)) {
            say("canary mmap failed\n");
        }
        return;
    }
    for (uint64_t at = 0; at < ROUND_BYTES; at += PAGE_BYTES) {
        memory[at] = 1;
    }
    sink = memory[0];
    munmap(memory, ROUND_BYTES);
}

static void say(const char* format, ...) {
    char line[200];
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

// The CPU time of one round in nanoseconds when nothing interferes: the least of many runs.
static uint64_t calibrate_round(void) {
    uint64_t best = UINT64_MAX;
    for (int run = 0; run < CALIBRATION_RUNS; run++) {
        uint64_t before = ns(CLOCK_THREAD_CPUTIME_ID);
        round_of_work();
        uint64_t spent = ns(CLOCK_THREAD_CPUTIME_ID) - before;
        if (spent > 0 && spent < best) {
            best = spent;
        }
    }
    return best == UINT64_MAX ? 0 : best;
}

struct burst_kind {
    uint64_t rounds;
    uint64_t work_us; // what `rounds` rounds cost when nothing interferes
    int is_short;
};

static uint64_t g_began;
static uint64_t g_sleep_us;
static uint64_t g_bursts; // all threads
static uint64_t g_short_bursts;

static void pause_for(uint64_t us) {
    struct timespec length = {.tv_sec = (time_t)(us / 1000000),
                              .tv_nsec = (long)(us % 1000000) * 1000};
    nanosleep(&length, NULL);
}

struct thread_plan {
    const struct burst_kind* kind;
    uint64_t
        first_sleep_us; // the thread's share of a sleep, so that the threads do not start together
};

static void* run(void* arg) {
    const struct thread_plan* plan = arg;
    const struct burst_kind* kind = plan->kind;
    pause_for(plan->first_sleep_us);
    for (;;) {
        uint64_t wall = ns(CLOCK_MONOTONIC);
        uint64_t cpu = ns(CLOCK_THREAD_CPUTIME_ID);
        for (uint64_t at = 0; at < kind->rounds; at++) {
            round_of_work();
        }
        uint64_t cpu_us = (ns(CLOCK_THREAD_CPUTIME_ID) - cpu) / 1000;
        uint64_t now = ns(CLOCK_MONOTONIC);
        uint64_t burst = __atomic_add_fetch(&g_bursts, 1, __ATOMIC_RELAXED);
        uint64_t shorts = kind->is_short ? __atomic_add_fetch(&g_short_bursts, 1, __ATOMIC_RELAXED)
                                         : __atomic_load_n(&g_short_bursts, __ATOMIC_RELAXED);
        if (cpu_us > STALL_US) {
            say("canary stall n=%llu at_ms=%llu cpu_us=%llu wall_us=%llu work_us=%llu short=%llu\n",
                (unsigned long long)burst, (unsigned long long)((now - g_began) / 1000000),
                (unsigned long long)cpu_us, (unsigned long long)((now - wall) / 1000),
                (unsigned long long)kind->work_us, (unsigned long long)shorts);
        } else if (burst % HEARTBEAT == 0) {
            say("canary bursts n=%llu at_ms=%llu short=%llu\n", (unsigned long long)burst,
                (unsigned long long)((now - g_began) / 1000000), (unsigned long long)shorts);
        }
        pause_for(g_sleep_us);
    }
    return NULL;
}

// The rounds that make a burst of about `work_us`, at least one.
static uint64_t rounds_for(uint64_t work_us, uint64_t round_ns) {
    uint64_t rounds = (work_us * 1000 + round_ns / 2) / round_ns;
    return rounds ? rounds : 1;
}

int main(int argc, char** argv) {
    uint64_t work_us = argc > 1 ? strtoull(argv[1], NULL, 10) : 2000;
    g_sleep_us = argc > 2 ? strtoull(argv[2], NULL, 10) : 100000;
    uint64_t threads = argc > 3 ? strtoull(argv[3], NULL, 10) : 6;
    uint64_t short_us = argc > 4 ? strtoull(argv[4], NULL, 10) : 500;
    if (work_us == 0 || g_sleep_us == 0 || threads == 0 || threads > MAX_THREADS ||
        short_us >= work_us) {
        return 2;
    }
    uint64_t round_ns = calibrate_round();
    if (round_ns == 0) {
        return 3;
    }
    struct burst_kind long_kind = {.rounds = rounds_for(work_us, round_ns), .is_short = 0};
    long_kind.work_us = long_kind.rounds * round_ns / 1000;
    struct burst_kind short_kind = {.rounds = short_us ? rounds_for(short_us, round_ns) : 0,
                                    .is_short = 1};
    short_kind.work_us = short_kind.rounds * round_ns / 1000;
    // Bursts that are not shorter than the long ones measure nothing: no short threads.
    uint64_t short_threads =
        short_kind.rounds && short_kind.rounds < long_kind.rounds ? threads / 3 : 0;
    g_began = ns(CLOCK_MONOTONIC);
    if (short_threads) {
        say("canary start work_us=%llu sleep_us=%llu threads=%llu short_us=%llu\n",
            (unsigned long long)long_kind.work_us, (unsigned long long)g_sleep_us,
            (unsigned long long)threads, (unsigned long long)short_kind.work_us);
    } else {
        say("canary start work_us=%llu sleep_us=%llu threads=%llu\n",
            (unsigned long long)long_kind.work_us, (unsigned long long)g_sleep_us,
            (unsigned long long)threads);
    }
    pthread_t ids[MAX_THREADS];
    struct thread_plan plans[MAX_THREADS];
    for (uint64_t i = 0; i < threads; i++) {
        plans[i].kind = i >= threads - short_threads ? &short_kind : &long_kind;
        plans[i].first_sleep_us = g_sleep_us / threads * (i + 1);
        if (pthread_create(&ids[i], NULL, run, &plans[i]) != 0) {
            return 4;
        }
    }
    for (uint64_t i = 0; i < threads; i++) {
        pthread_join(ids[i], NULL);
    }
    return 0;
}
