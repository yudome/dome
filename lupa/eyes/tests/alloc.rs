use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use lupa_eyes::{Detection, ElementIndex, ElementKind, Rect};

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
fn steady_state_update_does_not_allocate() {
    let mut ix = ElementIndex::new();
    let full = Rect::new(0, 0, 1920, 1080);
    let mut dets: Vec<Detection> = (0..64)
        .map(|i: i32| Detection {
            rect: Rect::new((i % 8) * 100 + 10, (i / 8) * 60 + 10, 64, 28),
            kind: ElementKind::Button,
            score: 0.9,
            text: Some("Action"),
            icon_label: None,
        })
        .collect();
    for _ in 0..3 {
        for det in &mut dets {
            det.rect.x += 1;
        }
        ix.update(1, &[full], &dets);
    }
    for det in &mut dets {
        det.rect.x += 1;
    }
    let before = ALLOCS.load(Ordering::Relaxed);
    ix.update(1, &[full], &dets);
    let after = ALLOCS.load(Ordering::Relaxed);
    assert_eq!(after - before, 0);
}
