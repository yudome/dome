use std::io::{self, ErrorKind};
use std::mem::size_of;
use std::os::fd::{AsFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};
use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicU64, Ordering};

use rustix::fs::{MemfdFlags, fstat, ftruncate, memfd_create};
use rustix::mm::{MapFlags, ProtFlags, mmap, munmap};

pub const MAGIC: u64 = 0x6c75_7061_2d70_6f6f;
pub const VERSION: u32 = 1;
pub const MAX_SLOTS: u32 = 64;
pub const HEADER_SIZE: usize = 64;
pub const RELEASED_OFFSET: usize = 64;
pub const DATA_OFFSET: usize = 4096;

#[repr(C, align(64))]
struct PoolHeader {
    magic: u64,
    version: u32,
    slot_count: u32,
    slot_bytes: u32,
    data_offset: u32,
    drops: AtomicU64,
    reserved: [u32; 8],
}

const _: () = assert!(size_of::<PoolHeader>() == HEADER_SIZE);
const _: () = assert!(std::mem::offset_of!(PoolHeader, drops) == 24);
const _: () = assert!(std::mem::offset_of!(PoolHeader, reserved) == 32);

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, message)
}

fn pool_len(slot_count: u32, slot_bytes: u32) -> io::Result<usize> {
    if slot_count == 0 || slot_count > MAX_SLOTS || slot_bytes == 0 {
        return Err(io::Error::new(ErrorKind::InvalidInput, "invalid pool geometry"));
    }
    let data = DATA_OFFSET;
    let slots = (slot_count as usize)
        .checked_mul(slot_bytes as usize)
        .ok_or_else(|| io::Error::new(ErrorKind::InvalidInput, "pool too large"))?;
    data.checked_add(slots)
        .ok_or_else(|| io::Error::new(ErrorKind::InvalidInput, "pool too large"))
}

fn validate_header(ptr: *const PoolHeader, len: usize) -> io::Result<(u32, u32, usize)> {
    let header = unsafe { &*ptr };
    let slot_count = header.slot_count;
    let slot_bytes = header.slot_bytes;
    let data_offset = header.data_offset as usize;
    let released_end = RELEASED_OFFSET.saturating_add(slot_count as usize * size_of::<AtomicU64>());
    if header.magic != MAGIC
        || header.version != VERSION
        || slot_count == 0
        || slot_count > MAX_SLOTS
        || slot_bytes == 0
        || data_offset != DATA_OFFSET
        || released_end > data_offset
        || pool_len(slot_count, slot_bytes).is_err_and(|_| true)
    {
        return Err(invalid("pool header"));
    }
    let expected = pool_len(slot_count, slot_bytes)?;
    if len != expected {
        return Err(invalid("pool size"));
    }
    Ok((slot_count, slot_bytes, data_offset))
}

fn map_fd(fd: &OwnedFd) -> io::Result<(NonNull<u8>, usize)> {
    let size = fstat(fd)?.st_size;
    let Ok(len) = usize::try_from(size) else {
        return Err(invalid("pool size"));
    };
    if len < DATA_OFFSET {
        return Err(invalid("pool size"));
    }
    let raw = unsafe {
        mmap(
            ptr::null_mut(),
            len,
            ProtFlags::READ | ProtFlags::WRITE,
            MapFlags::SHARED,
            fd,
            0,
        )?
    };
    match NonNull::new(raw.cast::<u8>()) {
        Some(ptr) => Ok((ptr, len)),
        None => {
            let _ = unsafe { munmap(raw, len) };
            Err(invalid("pool mapping"))
        }
    }
}

fn released_ptr(ptr: *mut u8, slot: u32) -> *mut AtomicU64 {
    unsafe { ptr.add(RELEASED_OFFSET + slot as usize * size_of::<AtomicU64>()).cast::<AtomicU64>() }
}

pub struct SlotPool {
    ptr: NonNull<u8>,
    len: usize,
    slot_count: u32,
    slot_bytes: u32,
    shm: OwnedFd,
    used: [u64; MAX_SLOTS as usize],
    next: u32,
}

unsafe impl Send for SlotPool {}

impl Drop for SlotPool {
    fn drop(&mut self) {
        let _ = unsafe { munmap(self.ptr.as_ptr().cast(), self.len) };
    }
}

impl SlotPool {
    pub fn create(slot_count: u32, slot_bytes: u32) -> io::Result<Self> {
        let len = pool_len(slot_count, slot_bytes)?;
        let shm = memfd_create("lupa-media-pool", MemfdFlags::CLOEXEC)?;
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
        let Some(ptr) = NonNull::new(raw.cast::<u8>()) else {
            let _ = unsafe { munmap(raw, len) };
            return Err(invalid("pool mapping"));
        };
        let header = ptr.as_ptr().cast::<PoolHeader>();
        unsafe {
            header.write(PoolHeader {
                magic: MAGIC,
                version: VERSION,
                slot_count,
                slot_bytes,
                data_offset: DATA_OFFSET as u32,
                drops: AtomicU64::new(0),
                reserved: [0; 8],
            });
        }
        Ok(Self {
            ptr,
            len,
            slot_count,
            slot_bytes,
            shm,
            used: [0; MAX_SLOTS as usize],
            next: 0,
        })
    }

    pub fn fd(&self) -> BorrowedFd<'_> {
        self.shm.as_fd()
    }

    pub fn slot_count(&self) -> u32 {
        self.slot_count
    }

    pub fn slot_bytes(&self) -> u32 {
        self.slot_bytes
    }

    pub fn write(&mut self, seq: u64, data: &[u8]) -> Option<u32> {
        if seq == 0 || data.len() > self.slot_bytes as usize {
            return None;
        }
        let mut found = None;
        for offset in 0..self.slot_count {
            let slot = (self.next + offset) % self.slot_count;
            let released = unsafe { &*released_ptr(self.ptr.as_ptr(), slot) };
            if released.load(Ordering::Acquire) == self.used[slot as usize] {
                found = Some(slot);
                break;
            }
        }
        let Some(slot) = found else {
            self.record_drop();
            return None;
        };
        let dst = unsafe {
            self.ptr
                .as_ptr()
                .add(DATA_OFFSET + slot as usize * self.slot_bytes as usize)
        };
        unsafe { ptr::copy_nonoverlapping(data.as_ptr(), dst, data.len()) };
        self.used[slot as usize] = seq;
        self.next = (slot + 1) % self.slot_count;
        Some(slot)
    }

    pub fn cancel(&mut self, slot: u32) {
        if slot >= self.slot_count {
            return;
        }
        let released = unsafe { &*released_ptr(self.ptr.as_ptr(), slot) };
        self.used[slot as usize] = released.load(Ordering::Acquire);
    }

    pub fn record_drop(&self) {
        let header = self.ptr.as_ptr().cast::<PoolHeader>();
        unsafe { (*header).drops.fetch_add(1, Ordering::Relaxed) };
    }

    pub fn drops(&self) -> u64 {
        let header = self.ptr.as_ptr().cast::<PoolHeader>();
        unsafe { (*header).drops.load(Ordering::Relaxed) }
    }
}

pub struct PoolView {
    ptr: NonNull<u8>,
    len: usize,
    slot_count: u32,
    slot_bytes: u32,
    _shm: OwnedFd,
}

unsafe impl Send for PoolView {}

impl Drop for PoolView {
    fn drop(&mut self) {
        let _ = unsafe { munmap(self.ptr.as_ptr().cast(), self.len) };
    }
}

impl PoolView {
    #[allow(clippy::missing_safety_doc)]
    pub unsafe fn from_raw_fd(fd: RawFd) -> io::Result<Self> {
        let shm = unsafe { OwnedFd::from_raw_fd(fd) };
        let (ptr, len) = map_fd(&shm)?;
        let validated = validate_header(ptr.as_ptr().cast::<PoolHeader>(), len);
        let Ok((slot_count, slot_bytes, _)) = validated else {
            let _ = unsafe { munmap(ptr.as_ptr().cast(), len) };
            return Err(validated.err().unwrap());
        };
        Ok(Self {
            ptr,
            len,
            slot_count,
            slot_bytes,
            _shm: shm,
        })
    }

    pub fn fd(&self) -> BorrowedFd<'_> {
        self._shm.as_fd()
    }

    pub fn slot_count(&self) -> u32 {
        self.slot_count
    }

    pub fn slot_bytes(&self) -> u32 {
        self.slot_bytes
    }

    pub fn data(&self, slot: u32, len: u32) -> Option<&[u8]> {
        if slot >= self.slot_count || len > self.slot_bytes {
            return None;
        }
        let start = DATA_OFFSET + slot as usize * self.slot_bytes as usize;
        unsafe {
            let base = self.ptr.as_ptr().add(start);
            Some(std::slice::from_raw_parts(base, len as usize))
        }
    }

    pub fn release(&self, slot: u32, seq: u64) -> bool {
        if slot >= self.slot_count || seq == 0 {
            return false;
        }
        let released = unsafe { &*released_ptr(self.ptr.as_ptr(), slot) };
        released.store(seq, Ordering::Release);
        true
    }

    pub fn drops(&self) -> u64 {
        let header = self.ptr.as_ptr().cast::<PoolHeader>();
        unsafe { (*header).drops.load(Ordering::Relaxed) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustix::io::dup;
    use std::os::fd::IntoRawFd;

    fn pair(slot_count: u32, slot_bytes: u32) -> io::Result<(SlotPool, PoolView)> {
        let pool = SlotPool::create(slot_count, slot_bytes)?;
        let fd = dup(pool.fd())?.into_raw_fd();
        let view = unsafe { PoolView::from_raw_fd(fd)? };
        Ok((pool, view))
    }

    #[test]
    fn header_layout() {
        assert_eq!(size_of::<PoolHeader>(), 64);
        assert_eq!(std::mem::align_of::<PoolHeader>(), 64);
        assert_eq!(HEADER_SIZE, 64);
        assert_eq!(RELEASED_OFFSET, 64);
        assert_eq!(DATA_OFFSET, 4096);
        assert!(RELEASED_OFFSET + MAX_SLOTS as usize * 8 <= DATA_OFFSET);
    }

    #[test]
    fn write_read_release() {
        let (mut pool, view) = pair(4, 64).unwrap();
        assert_eq!(pool.slot_count(), 4);
        assert_eq!(pool.slot_bytes(), 64);
        let slot = pool.write(1, b"hello").unwrap();
        assert_eq!(view.data(slot, 5), Some(&b"hello"[..]));
        assert!(view.release(slot, 1));
        assert!(!view.release(4, 1));
        assert!(!view.release(slot, 0));
        assert_eq!(view.data(4, 1), None);
        assert_eq!(view.data(slot, 65), None);
    }

    #[test]
    fn full_pool_drops_and_reuses() {
        let (mut pool, view) = pair(2, 8).unwrap();
        let a = pool.write(1, b"aaaaaaaa").unwrap();
        let b = pool.write(2, b"bbbbbbbb").unwrap();
        assert_ne!(a, b);
        assert_eq!(pool.write(3, b"cccccccc"), None);
        assert_eq!(pool.drops(), 1);
        assert_eq!(view.drops(), 1);
        assert!(view.release(a, 1));
        let c = pool.write(4, b"dddddddd").unwrap();
        assert_eq!(c, a);
        assert_eq!(view.data(c, 8), Some(&b"dddddddd"[..]));
        assert_eq!(pool.write(5, b"cccccccc"), None);
        assert_eq!(pool.drops(), 2);
        assert_eq!(pool.write(0, b"x"), None);
    }

    #[test]
    fn cancel_frees_unpublished_slot() {
        let (mut pool, view) = pair(1, 8).unwrap();
        let slot = pool.write(1, b"12345678").unwrap();
        pool.cancel(slot);
        let slot2 = pool.write(2, b"abcdefgh").unwrap();
        assert_eq!(slot, slot2);
        assert_eq!(view.data(slot2, 8), Some(&b"abcdefgh"[..]));
        assert_eq!(pool.drops(), 0);
    }

    #[test]
    fn rejects_bad_geometry_and_fd() {
        assert!(SlotPool::create(0, 64).is_err());
        assert!(SlotPool::create(65, 64).is_err());
        assert!(SlotPool::create(4, 0).is_err());
        let pool = SlotPool::create(4, 64).unwrap();
        let fd = dup(pool.fd()).unwrap().into_raw_fd();
        let view = unsafe { PoolView::from_raw_fd(fd).unwrap() };
        let ptr = view.ptr.as_ptr().cast::<PoolHeader>();
        unsafe { (*ptr).magic = 0 };
        let fd = dup(view.fd()).unwrap().into_raw_fd();
        let bad = unsafe { PoolView::from_raw_fd(fd) };
        assert!(bad.is_err());
    }
}
