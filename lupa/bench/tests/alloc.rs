use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use lupa_bench::Recorder;

static ALLOCS: AtomicUsize = AtomicUsize::new(0);

struct Counting;

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

#[test]
fn recording_does_not_allocate() {
    let mut recorder = Recorder::with_capacity(1024);
    let before = ALLOCS.load(Ordering::Relaxed);
    for value in 0..1024 {
        recorder.record(value as f64);
    }
    let after = ALLOCS.load(Ordering::Relaxed);
    assert_eq!(after - before, 0);
    assert_eq!(recorder.len(), 1024);
    assert_eq!(recorder.dropped(), 0);
}
