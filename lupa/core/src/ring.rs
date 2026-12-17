use std::io::{self, ErrorKind};
use std::marker::PhantomData;
use std::mem::{align_of, size_of};
use std::os::fd::{AsFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};
use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use rustix::event::{EventfdFlags, PollFd, PollFlags, eventfd, poll};
use rustix::fs::{MemfdFlags, fstat, ftruncate, memfd_create};
use rustix::io::{Errno, read, write};
use rustix::mm::{MapFlags, ProtFlags, mmap, munmap};
use rustix::time::Timespec;

const MAGIC: u64 = 0x6c7570612d72696e;
const VERSION: u32 = 1;

#[repr(align(64))]
struct CachePadded<T>(T);

#[repr(C, align(64))]
struct Header {
    magic: u64,
    version: u32,
    elem_size: u32,
    capacity: u32,
    reserved: u32,
    head: CachePadded<AtomicU64>,
    tail: CachePadded<AtomicU64>,
}

fn align_up(value: usize, align: usize) -> usize {
    (value + align - 1) & !(align - 1)
}

fn layout<T>(capacity: usize) -> io::Result<(usize, usize)> {
    if size_of::<T>() == 0 || !capacity.is_power_of_two() || capacity > u32::MAX as usize {
        return Err(io::Error::new(ErrorKind::InvalidInput, "invalid ring geometry"));
    }
    let data = align_up(size_of::<Header>(), align_of::<T>());
    let len = capacity
        .checked_mul(size_of::<T>())
        .and_then(|bytes| data.checked_add(bytes))
        .ok_or_else(|| io::Error::new(ErrorKind::InvalidInput, "ring too large"))?;
    Ok((data, len))
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, message)
}

pub struct Ring<T> {
    ptr: NonNull<Header>,
    len: usize,
    capacity: u32,
    shm: OwnedFd,
    event: OwnedFd,
    _record: PhantomData<T>,
}

unsafe impl<T: Send> Send for Ring<T> {}

impl<T> Drop for Ring<T> {
    fn drop(&mut self) {
        let _ = unsafe { munmap(self.ptr.as_ptr().cast(), self.len) };
    }
}

impl<T: Copy> Ring<T> {
    pub fn create(capacity: usize) -> io::Result<Self> {
        let (_, len) = layout::<T>(capacity)?;
        let event = eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?;
        let shm = memfd_create("lupa-ring", MemfdFlags::CLOEXEC)?;
        ftruncate(&shm, len as u64)?;
        let raw = unsafe {
            mmap(
                ptr::null_mut(),
                len,
                ProtFlags::READ | ProtFlags::WRITE,
                MapFlags::SHARED,
                &shm,
                0,
            )?
        };
        let header = raw.cast::<Header>();
        unsafe {
            header.write(Header {
                magic: MAGIC,
                version: VERSION,
                elem_size: size_of::<T>() as u32,
                capacity: capacity as u32,
                reserved: 0,
                head: CachePadded(AtomicU64::new(0)),
                tail: CachePadded(AtomicU64::new(0)),
            });
        }
        let Some(ptr) = NonNull::new(header) else {
            let _ = unsafe { munmap(raw, len) };
            return Err(invalid("ring mapping"));
        };
        Ok(Self {
            ptr,
            len,
            capacity: capacity as u32,
            shm,
            event,
            _record: PhantomData,
        })
    }

    #[allow(clippy::missing_safety_doc)]
    pub unsafe fn from_raw_fds(shm_fd: RawFd, event_fd: RawFd) -> io::Result<Self> {
        let shm = unsafe { OwnedFd::from_raw_fd(shm_fd) };
        let event = unsafe { OwnedFd::from_raw_fd(event_fd) };
        let size = fstat(&shm)?.st_size;
        let Ok(len) = usize::try_from(size) else {
            return Err(invalid("ring size"));
        };
        if len < size_of::<Header>() {
            return Err(invalid("ring size"));
        }
        let raw = unsafe {
            mmap(
                ptr::null_mut(),
                len,
                ProtFlags::READ | ProtFlags::WRITE,
                MapFlags::SHARED,
                &shm,
                0,
            )?
        };
        let header = raw.cast::<Header>();
        let valid = unsafe {
            let magic = (*header).magic;
            let version = (*header).version;
            let elem_size = (*header).elem_size;
            let capacity = (*header).capacity;
            magic == MAGIC
                && version == VERSION
                && elem_size == size_of::<T>() as u32
                && capacity > 0
                && (capacity as usize).is_power_of_two()
                && layout::<T>(capacity as usize).is_ok_and(|(_, expected)| expected == len)
        };
        if !valid {
            let _ = unsafe { munmap(raw, len) };
            return Err(invalid("ring header"));
        }
        let Some(ptr) = NonNull::new(header) else {
            let _ = unsafe { munmap(raw, len) };
            return Err(invalid("ring mapping"));
        };
        let capacity = unsafe { (*header).capacity };
        Ok(Self {
            ptr,
            len,
            capacity,
            shm,
            event,
            _record: PhantomData,
        })
    }

    pub fn shm_fd(&self) -> BorrowedFd<'_> {
        self.shm.as_fd()
    }

    pub fn event_fd(&self) -> BorrowedFd<'_> {
        self.event.as_fd()
    }

    pub fn into_producer(self) -> Producer<T> {
        let head = unsafe { self.ptr.as_ref().head.0.load(Ordering::Acquire) };
        Producer { ring: self, head }
    }

    pub fn into_consumer(self) -> Consumer<T> {
        let tail = unsafe { self.ptr.as_ref().tail.0.load(Ordering::Acquire) };
        Consumer { ring: self, tail }
    }

    fn slot(&self, index: usize) -> *mut T {
        let offset = align_up(size_of::<Header>(), align_of::<T>()) + index * size_of::<T>();
        unsafe { self.ptr.as_ptr().cast::<u8>().add(offset).cast::<T>() }
    }

    pub fn notify(&self) {
        let _ = write(&self.event, &1u64.to_ne_bytes());
    }

    pub fn wait(&self, timeout: Option<Duration>) -> io::Result<bool> {
        let ts = timeout.map(|d| Timespec {
            tv_sec: d.as_secs() as i64,
            tv_nsec: d.subsec_nanos() as i64,
        });
        let mut fds = [PollFd::new(&self.event, PollFlags::IN)];
        loop {
            match poll(&mut fds, ts.as_ref()) {
                Err(Errno::INTR) => continue,
                Err(e) => return Err(e.into()),
                Ok(0) => return Ok(false),
                Ok(_) => break,
            }
        }
        let mut buf = [0u8; 8];
        loop {
            match read(&self.event, &mut buf) {
                Err(Errno::INTR) => continue,
                Err(e) if e == Errno::AGAIN => return Ok(false),
                Err(e) => return Err(e.into()),
                Ok(_) => return Ok(true),
            }
        }
    }
}

pub struct Producer<T> {
    ring: Ring<T>,
    head: u64,
}

impl<T: Copy> Producer<T> {
    pub fn push(&mut self, record: T) -> bool {
        let header = self.ring.ptr.as_ptr();
        let tail = unsafe { (*header).tail.0.load(Ordering::Acquire) };
        let capacity = self.ring.capacity as u64;
        if self.head.wrapping_sub(tail) >= capacity {
            return false;
        }
        let index = (self.head & (capacity - 1)) as usize;
        unsafe {
            self.ring.slot(index).write(record);
            (*header).head.0.store(self.head.wrapping_add(1), Ordering::Release);
        }
        self.head = self.head.wrapping_add(1);
        true
    }

    pub fn notify(&self) {
        self.ring.notify();
    }
}

pub struct Consumer<T> {
    ring: Ring<T>,
    tail: u64,
}

impl<T: Copy> Consumer<T> {
    pub fn pop(&mut self) -> Option<T> {
        let header = self.ring.ptr.as_ptr();
        let head = unsafe { (*header).head.0.load(Ordering::Acquire) };
        if head == self.tail {
            return None;
        }
        let index = (self.tail & (self.ring.capacity as u64 - 1)) as usize;
        let record = unsafe { self.ring.slot(index).read() };
        unsafe {
            (*header).tail.0.store(self.tail.wrapping_add(1), Ordering::Release);
        }
        self.tail = self.tail.wrapping_add(1);
        Some(record)
    }

    pub fn wait(&self, timeout: Option<Duration>) -> io::Result<bool> {
        self.ring.wait(timeout)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::InputOp;
    use rustix::io::dup;
    use std::os::fd::IntoRawFd;
    use std::thread;
    use std::time::Instant;

    fn pair<T: Copy>(capacity: usize) -> (Producer<T>, Consumer<T>) {
        let ring = Ring::<T>::create(capacity).unwrap();
        let shm = dup(ring.shm_fd()).unwrap().into_raw_fd();
        let event = dup(ring.event_fd()).unwrap().into_raw_fd();
        let other = unsafe { Ring::<T>::from_raw_fds(shm, event).unwrap() };
        (ring.into_producer(), other.into_consumer())
    }

    #[test]
    fn rejects_bad_capacity() {
        assert!(Ring::<u64>::create(0).is_err());
        assert!(Ring::<u64>::create(3).is_err());
        assert!(Ring::<u64>::create(1).is_ok());
    }

    #[test]
    fn push_pop_wraps() {
        let (mut producer, mut consumer) = pair::<u64>(4);
        for value in 0..4u64 {
            assert!(producer.push(value));
        }
        assert!(!producer.push(99));
        for value in 0..4u64 {
            assert_eq!(consumer.pop(), Some(value));
        }
        assert_eq!(consumer.pop(), None);
        for value in 4..10u64 {
            assert!(producer.push(value));
            assert_eq!(consumer.pop(), Some(value));
        }
    }

    #[test]
    fn rejects_mismatched_record_type() {
        let ring = Ring::<u64>::create(4).unwrap();
        let shm = dup(ring.shm_fd()).unwrap().into_raw_fd();
        let event = dup(ring.event_fd()).unwrap().into_raw_fd();
        let other = unsafe { Ring::<InputOp>::from_raw_fds(shm, event) };
        assert!(other.is_err());
    }

    #[test]
    fn wait_times_out_and_wakes() {
        let (producer, mut consumer) = pair::<u64>(4);
        assert!(consumer.pop().is_none());
        let start = Instant::now();
        assert!(!consumer.wait(Some(Duration::from_millis(10))).unwrap());
        assert!(start.elapsed() >= Duration::from_millis(5));
        producer.notify();
        assert!(consumer.wait(Some(Duration::from_millis(1000))).unwrap());
        assert!(!consumer.wait(Some(Duration::from_millis(10))).unwrap());
        producer.notify();
        producer.notify();
        assert!(consumer.wait(Some(Duration::from_millis(1000))).unwrap());
    }

    #[test]
    fn input_op_round_trip() {
        let (mut producer, mut consumer) = pair::<InputOp>(8);
        let op = InputOp {
            kind: crate::proto::op::MOVE,
            agent: crate::ids::AgentId(3),
            flags: 0,
            window: 0x1234_5678_9abc_def0,
            timestamp_ns: 42,
            x: 1.5,
            y: -2.25,
            code: 0,
            reserved: 0,
            payload: [7; 24],
        };
        assert!(producer.push(op));
        assert_eq!(consumer.pop(), Some(op));
        assert_eq!(consumer.pop(), None);
    }

    #[test]
    fn media_desc_round_trip() {
        let (mut producer, mut consumer) = pair::<crate::proto::MediaDesc>(4);
        let desc = crate::proto::MediaDesc {
            kind: crate::proto::media::KIND_VIDEO,
            stream_id: 1,
            pts_ns: 123_456_789,
            width: 640,
            height: 360,
            stride: 2560,
            format: crate::proto::media::FORMAT_VIDEO_RGBA8,
            channels: 0,
            sample_rate: 0,
            slot: 3,
            byte_len: 921_600,
            frames: 0,
            flags: 0,
            seq: 9,
        };
        assert!(producer.push(desc));
        assert_eq!(consumer.pop(), Some(desc));
        assert_eq!(consumer.pop(), None);
    }

    #[test]
    fn stress_two_threads() {
        const COUNT: u64 = 1_000_000;
        let (mut producer, mut consumer) = pair::<u64>(1024);
        let handle = thread::spawn(move || {
            for value in 0..COUNT {
                while !producer.push(value) {
                    std::hint::spin_loop();
                }
                if value % 64 == 0 {
                    producer.notify();
                }
            }
        });
        let mut expected = 0u64;
        while expected < COUNT {
            match consumer.pop() {
                Some(value) => {
                    assert_eq!(value, expected);
                    expected += 1;
                }
                None => {
                    consumer.wait(Some(Duration::from_millis(1))).unwrap();
                }
            }
        }
        assert_eq!(consumer.pop(), None);
        handle.join().unwrap();
    }
}
