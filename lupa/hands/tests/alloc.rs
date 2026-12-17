use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use lupa_hands::{Curve, Point, Preset, Stepper};

struct Counting;

static ALLOCS: AtomicUsize = AtomicUsize::new(0);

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
fn stepper_is_allocation_free() {
    let from = Point::new(3.0, 7.0);
    let to = Point::new(1234.0, 789.0);
    let cases = [
        Preset::Deliberate,
        Preset::Balanced,
        Preset::Fast,
        Preset::Instant,
    ];
    let before = ALLOCS.load(Ordering::Relaxed);
    let mut checksum = 0.0f32;
    let mut total = 0usize;
    for _ in 0..8 {
        for preset in cases {
            for hz in [60.0, 120.0, 240.0] {
                let curve = Curve {
                    preset,
                    curvature: 0.0,
                    overshoot: 0.0,
                };
                let mut previous = f32::NEG_INFINITY;
                for sample in Stepper::new(from, to, 24.0, curve, hz) {
                    assert!(sample.at_ms >= previous);
                    previous = sample.at_ms;
                    checksum += sample.pos.x + sample.pos.y;
                    total += 1;
                }
            }
        }
    }
    let after = ALLOCS.load(Ordering::Relaxed);
    assert_eq!(after - before, 0, "stepper allocated");
    assert!(total > 1000);
    assert!(checksum.is_finite());
}
