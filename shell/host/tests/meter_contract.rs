//! The contract of the turn meter (`bingux_shell_host::timing::Meter`): the work every turn of every plugin does in production is two
//! system calls and no allocation after the first turn of a thread.
//!
//! The allocation is counted here, by a global allocator that counts the calling thread's allocations, so a later change that reads a file
//! by name, formats a `String` or boxes a value at a turn's start fails the normal suite. The system calls cannot be counted from inside
//! the process; they are checked by running this binary under `strace`:
//!
//! ```text
//! strace -f -c -e trace=getrusage,pread64,openat -o /tmp/meter.txt \
//!     cargo test -p bingux-shell-host --test meter_contract -- --test-threads=1 the_start_of_a_turn
//! ```
//!
//! which shows `getrusage` and `pread64` once each for each `Meter::start`, and one `openat` of `/proc/thread-self/schedstat` for the
//! thread. A number of nanoseconds on a shared machine is a report and not a verdict, so the cost itself is not asserted.
// A global allocator is an `unsafe impl`; this file is the only place that needs one.
#![allow(unsafe_code)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::hint::black_box;

use bingux_shell_host::timing::Meter;

thread_local! {
    // `const` and without a destructor: the allocator may touch it at any point of a thread's life.
    static ALLOCATIONS: Cell<u64> = const { Cell::new(0) };
}

struct Counting;

fn count() {
    ALLOCATIONS.with(|allocations| allocations.set(allocations.get() + 1));
}

// SAFETY: every method forwards to the system allocator unchanged and only counts the call on the side.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count();
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count();
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        count();
        unsafe { System.realloc(pointer, layout, size) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

fn allocations() -> u64 {
    ALLOCATIONS.with(Cell::get)
}

/// The first turn of a thread opens its `schedstat` descriptor, which allocates; every later turn must not.
#[test]
fn the_start_of_a_turn_allocates_nothing_after_the_first_of_its_thread() {
    black_box(Meter::start());
    let before = allocations();
    for _ in 0..1_000 {
        black_box(Meter::start());
    }
    assert_eq!(
        allocations() - before,
        0,
        "a turn's start allocated: it must read the scheduler with the open descriptor and a stack buffer"
    );
}

/// What a turn that is not logged pays at its end: the two clocks and no scheduler figures, and still no allocation.
#[test]
fn the_end_of_a_turn_that_is_not_logged_allocates_nothing() {
    let meter = Meter::start();
    let before = allocations();
    for _ in 0..1_000 {
        black_box((meter.wall(), meter.cpu()));
    }
    assert_eq!(allocations() - before, 0);
}

/// Another thread opens its own descriptor on its first turn and then allocates nothing, like the first.
#[test]
fn every_thread_pays_its_first_turn_once() {
    std::thread::spawn(|| {
        black_box(Meter::start());
        let before = allocations();
        for _ in 0..100 {
            black_box(Meter::start());
        }
        assert_eq!(allocations() - before, 0);
    })
    .join()
    .expect("the thread ran");
}
