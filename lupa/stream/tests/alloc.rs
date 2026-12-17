use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use lupa_stream::{Event, FixedText, Text, Timeline, TranscriptFinal};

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
fn steady_state_push_does_not_allocate() {
    let mut timeline = Timeline::new(1024).unwrap();
    let mut producer = timeline.add_producer().unwrap();
    for i in 0..64u64 {
        let event = Event::TranscriptFinal(TranscriptFinal {
            t_ns: i,
            text: Text::from_str("warm"),
            confidence: 0.9,
        });
        assert!(producer.push(event));
    }
    let before = ALLOCS.load(Ordering::Relaxed);
    for i in 64..164u64 {
        let text: Text = FixedText::from_str("hello world");
        let event = Event::TranscriptFinal(TranscriptFinal {
            t_ns: i,
            text,
            confidence: 0.9,
        });
        assert!(producer.push(event));
    }
    let after = ALLOCS.load(Ordering::Relaxed);
    assert_eq!(after - before, 0);
}
