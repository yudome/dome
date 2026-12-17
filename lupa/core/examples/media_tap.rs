use std::io;
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, IntoRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

use lupa_core::clock::now_ns;
use lupa_core::pool::PoolView;
use lupa_core::proto::media;
use lupa_core::proto::MediaDesc;
use lupa_core::ring::Ring;
use rustix::net::{
    RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, recvmsg,
};
use std::io::IoSliceMut;

fn receive(stream: &UnixStream) -> io::Result<(Ring<MediaDesc>, PoolView)> {
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(3))];
    let mut control = RecvAncillaryBuffer::new(&mut space);
    let mut byte = [0u8; 1];
    let mut iov = [IoSliceMut::new(&mut byte)];
    let msg = recvmsg(stream.as_fd(), &mut iov, &mut control, RecvFlags::empty())?;
    if msg.bytes == 0 {
        return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "no fd message"));
    }
    let mut fds: Vec<OwnedFd> = Vec::new();
    for message in control.drain() {
        if let RecvAncillaryMessage::ScmRights(iter) = message {
            for fd in iter {
                fds.push(fd);
            }
        }
    }
    if fds.len() != 3 {
        for fd in &fds {
            let _ = fd.as_fd();
        }
        return Err(io::Error::new(io::ErrorKind::InvalidData, "expected 3 fds"));
    }
    let mut fds = fds.into_iter().map(OwnedFd::into_raw_fd).collect::<Vec<_>>();
    let pool_fd = fds.pop().unwrap();
    let event_fd = fds.pop().unwrap();
    let ring_fd = fds.pop().unwrap();
    let ring = unsafe { Ring::<MediaDesc>::from_raw_fds(ring_fd, event_fd)? };
    let pool = unsafe { PoolView::from_raw_fd(pool_fd)? };
    Ok((ring, pool))
}

fn main() -> io::Result<()> {
    let path = std::env::args().nth(1).unwrap_or_else(|| {
        let dir = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".into());
        format!("{dir}/oculus-tap.sock")
    });
    let seconds: u64 = std::env::args()
        .nth(2)
        .and_then(|s| s.parse().ok())
        .unwrap_or(5);
    let stream = UnixStream::connect(&path)?;
    let (ring, pool) = receive(&stream)?;
    let mut consumer = ring.into_consumer();
    let deadline = Instant::now() + Duration::from_secs(seconds);
    let start = Instant::now();
    let mut video = 0u64;
    let mut audio = 0u64;
    let mut last_seq = 0u64;
    let mut last_pts = [0u64; 2];
    let mut deltas = [Vec::new(), Vec::new()];
    let mut latencies: [Vec<i64>; 2] = [Vec::new(), Vec::new()];
    let mut bad = 0u64;
    let verbose = std::env::var_os("MEDIA_TAP_VERBOSE").is_some();
    while Instant::now() < deadline {
        let Some(desc) = consumer.pop() else {
            let _ = consumer.wait(Some(Duration::from_millis(20)));
            continue;
        };
        let received = now_ns();
        let idx = if desc.kind == media::KIND_VIDEO { 0 } else { 1 };
        let valid_kind = desc.kind == media::KIND_VIDEO || desc.kind == media::KIND_AUDIO;
        if !valid_kind || desc.seq <= last_seq || desc.pts_ns == 0 || desc.slot >= pool.slot_count() {
            bad += 1;
        }
        last_seq = last_seq.max(desc.seq);
        if desc.pts_ns > last_pts[idx] {
            if last_pts[idx] != 0 {
                deltas[idx].push(desc.pts_ns - last_pts[idx]);
            }
        } else if last_pts[idx] != 0 {
            bad += 1;
        }
        last_pts[idx] = desc.pts_ns;
        if let Some(bytes) = pool.data(desc.slot, desc.byte_len) {
            if desc.kind == media::KIND_VIDEO {
                let ok = desc.format == media::FORMAT_VIDEO_RGBA8
                    && desc.width > 0
                    && desc.height > 0
                    && desc.stride == desc.width * 4
                    && desc.byte_len == desc.stride * desc.height;
                if !ok {
                    bad += 1;
                }
                video += 1;
            } else if desc.kind == media::KIND_AUDIO {
                let ok = desc.format == media::FORMAT_AUDIO_F32
                    && desc.channels > 0
                    && desc.sample_rate > 0
                    && desc.frames > 0
                    && desc.byte_len == desc.frames * desc.channels * 4;
                if !ok {
                    bad += 1;
                }
                audio += 1;
            } else {
                bad += 1;
            }
            let _ = bytes;
        } else {
            bad += 1;
        }
        if !pool.release(desc.slot, desc.seq) {
            bad += 1;
        }
        let diff = received as i128 - desc.pts_ns as i128;
        latencies[idx].push(diff.clamp(i64::MIN as i128, i64::MAX as i128) as i64);
        if verbose {
            println!(
                "{} seq={} pts_ms={:.2} latency_ms={:.2} bytes={} frames={} {}x{} ch={} rate={}",
                if desc.kind == media::KIND_VIDEO { "video" } else { "audio" },
                desc.seq,
                desc.pts_ns as f64 / 1e6,
                received.saturating_sub(desc.pts_ns) as f64 / 1e6,
                desc.byte_len,
                desc.frames,
                desc.width,
                desc.height,
                desc.channels,
                desc.sample_rate
            );
        }
        if video >= 30 && audio >= 30 {
            break;
        }
    }
    println!(
        "frames={video} audio={audio} drops={} bad={bad} elapsed_ms={}",
        pool.drops(),
        start.elapsed().as_millis()
    );
    for (name, i) in [("video", 0usize), ("audio", 1usize)] {
        let d = &deltas[i];
        let l = &latencies[i];
        if !d.is_empty() || !l.is_empty() {
            let min_d = d.iter().copied().min().unwrap_or(0);
            let max_d = d.iter().copied().max().unwrap_or(0);
            let avg_d = if d.is_empty() { 0 } else { d.iter().sum::<u64>() / d.len() as u64 };
            let min_l = l.iter().copied().min().unwrap_or(0);
            let max_l = l.iter().copied().max().unwrap_or(0);
            let sum_l: i128 = l.iter().map(|&v| v as i128).sum();
            let avg_l = if l.is_empty() { 0i128 } else { sum_l / l.len() as i128 };
            println!(
                "{name}: pts_delta_ms min={:.2} avg={:.2} max={:.2} latency_ms min={:.2} avg={:.2} max={:.2} samples={}",
                min_d as f64 / 1e6,
                avg_d as f64 / 1e6,
                max_d as f64 / 1e6,
                min_l as f64 / 1e6,
                avg_l as f64 / 1e6,
                max_l as f64 / 1e6,
                l.len()
            );
        }
    }
    if bad > 0 || video == 0 || audio == 0 {
        std::process::exit(1);
    }
    Ok(())
}
