use std::io::{ErrorKind, IoSliceMut};
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, BorrowedFd, IntoRawFd, OwnedFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::ptr;
use std::slice;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use lupa_core::ids::AgentId;
use lupa_core::proto::{InputOp, MediaDesc, capture, media, op};
use lupa_core::ring::{Consumer, Producer, Ring};
use lupa_hands::motion::Point;
use lupa_hands::{
    Batch, Button, CAPTURE_POOL_SLOTS, CAPTURE_SLOT_BYTES, ClientError, ConnectOpts, FLAG_PASTE,
    Feedback, HELLO_FLAG_CAPTURE, Hello, HelloAck, PluginClient, Preset, SOCK_MAGIC, SOCK_VERSION,
    fb,
};
use rustix::event::{PollFd, PollFlags, poll};
use rustix::fs::fstat;
use rustix::io::Errno;
use rustix::mm::{MapFlags, ProtFlags, mmap, munmap};
use rustix::net::{
    RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, SendFlags, recv, recvmsg, send,
};
use rustix::time::Timespec;

fn bind_socket() -> (PathBuf, UnixListener) {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let unique = NEXT.fetch_add(1, Ordering::Relaxed);
    let path =
        std::env::temp_dir().join(format!("lupa-hands-{}-{unique}.sock", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path).unwrap();
    (path, listener)
}

fn wait_readable(fd: BorrowedFd<'_>, events: PollFlags, deadline: Instant) {
    loop {
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .expect("poll timeout");
        let ts = Timespec {
            tv_sec: remaining.as_secs() as i64,
            tv_nsec: remaining.subsec_nanos() as i64,
        };
        let mut fds = [PollFd::new(&fd, events)];
        match poll(&mut fds, Some(&ts)) {
            Err(Errno::INTR) => continue,
            Err(error) => panic!("poll: {error}"),
            Ok(0) => panic!("poll timeout"),
            Ok(_) => return,
        }
    }
}

fn accept_with_timeout(listener: &UnixListener, deadline: Instant) -> UnixStream {
    listener.set_nonblocking(true).unwrap();
    loop {
        match listener.accept() {
            Ok((stream, _)) => return stream,
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                wait_readable(listener.as_fd(), PollFlags::IN, deadline)
            }
            Err(error) => panic!("accept: {error}"),
        }
    }
}

fn bytes_of<T>(value: &T) -> &[u8] {
    unsafe { slice::from_raw_parts((value as *const T).cast::<u8>(), std::mem::size_of::<T>()) }
}

fn send_ack(stream: &UnixStream, ack: &HelloAck) {
    let bytes = bytes_of(ack);
    let mut sent = 0;
    while sent < bytes.len() {
        match send(stream, &bytes[sent..], SendFlags::empty()) {
            Ok(count) => sent += count,
            Err(Errno::INTR) => {}
            Err(Errno::AGAIN) => wait_readable(
                stream.as_fd(),
                PollFlags::OUT,
                Instant::now() + Duration::from_secs(2),
            ),
            Err(error) => panic!("send ack: {error}"),
        }
    }
}

fn recv_hello(stream: &UnixStream, deadline: Instant) -> (Hello, Vec<OwnedFd>) {
    let mut bytes = [0u8; std::mem::size_of::<Hello>()];
    let mut fds = Vec::new();
    let mut received = 0;
    while received < bytes.len() {
        let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(7))];
        let mut control = RecvAncillaryBuffer::new(&mut space);
        let mut iov = [IoSliceMut::new(&mut bytes[received..])];
        match recvmsg(stream, &mut iov, &mut control, RecvFlags::empty()) {
            Ok(msg) => {
                assert!(msg.bytes > 0, "eof before hello");
                received += msg.bytes;
                for item in control.drain() {
                    match item {
                        RecvAncillaryMessage::ScmRights(iter) => fds.extend(iter),
                        _ => panic!("unexpected ancillary message"),
                    }
                }
            }
            Err(Errno::INTR) => {}
            Err(Errno::AGAIN) => wait_readable(stream.as_fd(), PollFlags::IN, deadline),
            Err(error) => panic!("recvmsg: {error}"),
        }
    }
    let hello = unsafe { ptr::read_unaligned(bytes.as_ptr().cast::<Hello>()) };
    (hello, fds)
}

fn map_rings(fds: Vec<OwnedFd>) -> (Consumer<InputOp>, Producer<Feedback>) {
    assert_eq!(fds.len(), 4, "expected 4 ring fds");
    let mut iter = fds.into_iter();
    let cmd_shm = iter.next().unwrap().into_raw_fd();
    let cmd_event = iter.next().unwrap().into_raw_fd();
    let feedback_shm = iter.next().unwrap().into_raw_fd();
    let feedback_event = iter.next().unwrap().into_raw_fd();
    let cmd_ring = unsafe { Ring::<InputOp>::from_raw_fds(cmd_shm, cmd_event) }.unwrap();
    let feedback_ring =
        unsafe { Ring::<Feedback>::from_raw_fds(feedback_shm, feedback_event) }.unwrap();
    (cmd_ring.into_consumer(), feedback_ring.into_producer())
}

fn map_capture_rings(
    fds: Vec<OwnedFd>,
) -> (
    Consumer<InputOp>,
    Producer<Feedback>,
    OwnedFd,
    Producer<MediaDesc>,
) {
    assert_eq!(fds.len(), 7, "expected 7 capture fds");
    let mut iter = fds.into_iter();
    let cmd_shm = iter.next().unwrap().into_raw_fd();
    let cmd_event = iter.next().unwrap().into_raw_fd();
    let feedback_shm = iter.next().unwrap().into_raw_fd();
    let feedback_event = iter.next().unwrap().into_raw_fd();
    let pool_fd = iter.next().unwrap();
    let media_shm = iter.next().unwrap().into_raw_fd();
    let media_event = iter.next().unwrap().into_raw_fd();
    let cmd_ring = unsafe { Ring::<InputOp>::from_raw_fds(cmd_shm, cmd_event) }.unwrap();
    let feedback_ring =
        unsafe { Ring::<Feedback>::from_raw_fds(feedback_shm, feedback_event) }.unwrap();
    let media_ring = unsafe { Ring::<MediaDesc>::from_raw_fds(media_shm, media_event) }.unwrap();
    (
        cmd_ring.into_consumer(),
        feedback_ring.into_producer(),
        pool_fd,
        media_ring.into_producer(),
    )
}

fn write_pool_slot(pool_fd: &OwnedFd, slot: u32, data: &[u8]) {
    let size = fstat(pool_fd).unwrap().st_size as usize;
    let raw = unsafe {
        mmap(
            ptr::null_mut(),
            size,
            ProtFlags::READ | ProtFlags::WRITE,
            MapFlags::SHARED,
            pool_fd,
            0,
        )
    }
    .unwrap();
    let offset = lupa_core::pool::DATA_OFFSET + slot as usize * CAPTURE_SLOT_BYTES as usize;
    unsafe {
        ptr::copy_nonoverlapping(data.as_ptr(), raw.cast::<u8>().add(offset), data.len());
        munmap(raw, size).unwrap();
    }
}

fn collect_ops(cmd: &mut Consumer<InputOp>, expected: usize, deadline: Instant) -> Vec<InputOp> {
    let mut ops = Vec::new();
    while ops.len() < expected {
        while let Some(op) = cmd.pop() {
            ops.push(op);
            if ops.len() == expected {
                return ops;
            }
        }
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .expect("ops timeout");
        if !cmd.wait(Some(remaining)).unwrap() {
            panic!("ops timeout");
        }
    }
    ops
}

#[test]
fn round_trip_submit_and_feedback() {
    let (path, listener) = bind_socket();
    let server = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(5);
        let stream = accept_with_timeout(&listener, deadline);
        stream.set_nonblocking(true).unwrap();
        let (hello, fds) = recv_hello(&stream, deadline);
        assert_eq!(hello, Hello::new(AgentId(7), 0x1234));
        let (mut cmd, mut feedback) = map_rings(fds);
        let ack = HelloAck {
            magic: SOCK_MAGIC,
            version: SOCK_VERSION,
            agent: 7,
            ok: 1,
        };
        send_ack(&stream, &ack);
        let ops = collect_ops(&mut cmd, 7, Instant::now() + Duration::from_secs(5));
        assert_eq!(ops[0].kind, op::MOVE);
        assert_eq!(ops[0].agent, AgentId(7));
        assert_eq!(ops[0].window, 0xBEEF);
        assert_eq!((ops[0].x, ops[0].y), (40.0, 25.0));
        assert_eq!(ops[1].kind, op::BUTTON_DOWN);
        assert_eq!(ops[1].code, u32::from(Button::Left.code()));
        assert_eq!(ops[2].kind, op::BUTTON_UP);
        assert_eq!(ops[3].kind, op::TEXT);
        assert_eq!(ops[3].flags, FLAG_PASTE);
        assert_eq!(ops[3].reserved, 2);
        assert_eq!(&ops[3].payload[..2], &[0xC3, 0xA9]);
        assert_eq!(ops[4].kind, op::BARRIER);
        assert_eq!(ops[5].kind, op::SCROLL);
        assert_eq!((ops[5].x, ops[5].y), (1.5, -2.5));
        assert_eq!(ops[6].kind, op::WAIT);
        assert_eq!(ops[6].code, 250);
        for (index, op) in ops.iter().enumerate() {
            let record = Feedback {
                kind: fb::ACK,
                agent: op.agent.0,
                flags: 0,
                window: op.window,
                timestamp_ns: index as u64 + 1,
                op_timestamp_ns: op.timestamp_ns,
                x: 0.0,
                y: 0.0,
                code: op.kind,
                reserved: 0,
                payload: [0; 16],
            };
            assert!(feedback.push(record));
        }
        let phys = Feedback {
            kind: fb::PHYS_MOVE,
            agent: 7,
            flags: 0,
            window: 0xBEEF,
            timestamp_ns: 99,
            op_timestamp_ns: 0,
            x: 3.0,
            y: 4.0,
            code: 0,
            reserved: 0,
            payload: [0; 16],
        };
        assert!(feedback.push(phys));
        feedback.notify();
    });

    let mut client =
        PluginClient::connect_to(&path, AgentId(7), 0x1234, Duration::from_secs(2)).unwrap();
    assert_eq!(client.agent(), AgentId(7));
    let batch = Batch::new()
        .move_to(Point::new(40.0, 25.0), Preset::Instant)
        .click(Button::Left)
        .type_text("\u{e9}")
        .scroll(1.5, -2.5)
        .wait_for_change(250);
    client.submit(&batch, 0xBEEF, Point::new(1.0, 2.0)).unwrap();
    let mut records = Vec::new();
    let first = client
        .wait_feedback(Duration::from_secs(2))
        .unwrap()
        .expect("first feedback");
    records.push(first);
    records.extend(client.feedback());
    assert_eq!(records.len(), 8);
    let expected_kinds = [
        op::MOVE,
        op::BUTTON_DOWN,
        op::BUTTON_UP,
        op::TEXT,
        op::BARRIER,
        op::SCROLL,
        op::WAIT,
    ];
    for (index, record) in records[..7].iter().enumerate() {
        assert_eq!(record.kind, fb::ACK);
        assert_eq!(record.code, expected_kinds[index]);
        assert_eq!(record.agent, 7);
        assert_eq!(record.window, 0xBEEF);
        assert_eq!(record.timestamp_ns, index as u64 + 1);
    }
    assert_eq!(records[7].kind, fb::PHYS_MOVE);
    assert_eq!((records[7].x, records[7].y), (3.0, 4.0));
    assert!(
        client
            .wait_feedback(Duration::from_millis(20))
            .unwrap()
            .is_none()
    );
    server.join().unwrap();
    let _ = std::fs::remove_file(&path);
}

#[test]
fn hello_rejected() {
    let (path, listener) = bind_socket();
    let server = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(5);
        let stream = accept_with_timeout(&listener, deadline);
        stream.set_nonblocking(true).unwrap();
        let (hello, fds) = recv_hello(&stream, deadline);
        assert_eq!(hello.agent, 3);
        drop(fds);
        let ack = HelloAck {
            magic: SOCK_MAGIC,
            version: SOCK_VERSION,
            agent: hello.agent,
            ok: 0,
        };
        send_ack(&stream, &ack);
    });
    let result = PluginClient::connect_to(&path, AgentId(3), 1, Duration::from_secs(2));
    let error = match result {
        Ok(_) => panic!("rejected hello accepted"),
        Err(error) => error,
    };
    assert!(matches!(error, ClientError::Rejected(0)));
    server.join().unwrap();
    let _ = std::fs::remove_file(&path);
}

#[test]
fn hello_ack_timeout() {
    let (path, listener) = bind_socket();
    let server = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(5);
        let stream = accept_with_timeout(&listener, deadline);
        stream.set_nonblocking(true).unwrap();
        let (_, fds) = recv_hello(&stream, deadline);
        drop(fds);
        loop {
            wait_readable(
                stream.as_fd(),
                PollFlags::IN,
                Instant::now() + Duration::from_secs(2),
            );
            let mut buffer = [0u8; 8];
            match recv(&stream, &mut buffer, RecvFlags::empty()) {
                Ok((_, 0)) => break,
                Ok(_) | Err(Errno::INTR) | Err(Errno::AGAIN) => {}
                Err(error) => panic!("server recv: {error}"),
            }
        }
    });
    let result = PluginClient::connect_to(&path, AgentId(4), 1, Duration::from_millis(50));
    let error = match result {
        Ok(_) => panic!("timeout ignored"),
        Err(error) => error,
    };
    assert!(matches!(error, ClientError::Timeout));
    server.join().unwrap();
    let _ = std::fs::remove_file(&path);
}

#[test]
fn missing_socket_errors() {
    let path = std::env::temp_dir().join(format!("lupa-hands-missing-{}.sock", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let result = PluginClient::connect_to(&path, AgentId(1), 1, Duration::from_millis(200));
    assert!(matches!(result, Err(ClientError::Io(_))));
}

#[test]
fn capture_round_trip_meta_and_tile() {
    let (path, listener) = bind_socket();
    let server = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(5);
        let stream = accept_with_timeout(&listener, deadline);
        stream.set_nonblocking(true).unwrap();
        let (hello, fds) = recv_hello(&stream, deadline);
        assert_eq!(
            hello,
            Hello {
                reserved: HELLO_FLAG_CAPTURE,
                ..Hello::new(AgentId(7), 2)
            }
        );
        let (mut cmd, mut feedback, pool_fd, mut media) = map_capture_rings(fds);
        let ack = HelloAck {
            magic: SOCK_MAGIC,
            version: SOCK_VERSION,
            agent: 7,
            ok: 1,
        };
        send_ack(&stream, &ack);
        let ops = collect_ops(&mut cmd, 1, Instant::now() + Duration::from_secs(5));
        assert_eq!(ops[0].kind, op::CAPTURE);
        assert_eq!(ops[0].agent, AgentId(7));
        assert_eq!(ops[0].window, 0xC0FFEE);
        assert_eq!(ops[0].code, capture::FULL | capture::THUMBNAIL);
        let mut payload = [0u8; 16];
        payload[0..4].copy_from_slice(&640u32.to_ne_bytes());
        payload[4..8].copy_from_slice(&360u32.to_ne_bytes());
        payload[8..12].copy_from_slice(&5u32.to_ne_bytes());
        payload[12..16].copy_from_slice(&3u32.to_ne_bytes());
        let meta = Feedback {
            kind: fb::CAPTURE_META,
            agent: 7,
            flags: 0,
            window: 0xC0FFEE,
            timestamp_ns: 111,
            op_timestamp_ns: ops[0].timestamp_ns,
            x: 0.5,
            y: 128.0,
            code: 9,
            reserved: 0,
            payload,
        };
        assert!(feedback.push(meta));
        feedback.notify();
        let tile = [0x5au8; 16];
        write_pool_slot(&pool_fd, 2, &tile);
        let mut desc = MediaDesc {
            kind: media::kind::SCREEN_TILE,
            stream_id: 9,
            pts_ns: 123_456,
            width: 2,
            height: 2,
            stride: 8,
            format: media::FORMAT_VIDEO_RGBA8,
            channels: 0,
            sample_rate: 0,
            slot: 2,
            byte_len: 16,
            frames: 1,
            flags: media::flags::FULL,
            seq: 7,
        };
        desc.set_tile(4, 6);
        assert!(media.push(desc));
        media.notify();
    });
    let mut client = PluginClient::connect_to_with(
        &path,
        AgentId(7),
        2,
        Duration::from_secs(2),
        ConnectOpts { capture: true },
    )
    .unwrap();
    assert!(client.media_event_fd().is_some());
    client.request_capture(0xC0FFEE, true, true).unwrap();
    let record = client
        .wait_feedback(Duration::from_secs(2))
        .unwrap()
        .expect("capture meta");
    assert_eq!(record.kind, fb::CAPTURE_META);
    assert_eq!(
        record.capture_meta(),
        Some(lupa_hands::CaptureMeta {
            window: 0xC0FFEE,
            stream_id: 9,
            scale: 0.5,
            tile_size: 128,
            cap_w: 640,
            cap_h: 360,
            cols: 5,
            rows: 3,
        })
    );
    let mut capture = client.capture().expect("capture");
    assert!(client.capture().is_none());
    assert!(capture.media.wait(Some(Duration::from_secs(2))).unwrap());
    let desc = capture.media.pop().expect("tile desc");
    assert_eq!(desc.kind, media::kind::SCREEN_TILE);
    assert_eq!(desc.stream_id, 9);
    assert_eq!(desc.pts_ns, 123_456);
    assert_eq!((desc.width, desc.height), (2, 2));
    assert_eq!((desc.tile_x(), desc.tile_y()), (4, 6));
    assert_eq!(desc.format, media::FORMAT_VIDEO_RGBA8);
    assert_eq!(desc.slot, 2);
    assert_eq!(desc.byte_len, 16);
    assert_eq!(desc.flags, media::flags::FULL);
    assert_eq!(desc.seq, 7);
    assert_eq!(capture.pool.slot_count(), CAPTURE_POOL_SLOTS);
    assert_eq!(
        capture.pool.data(desc.slot, desc.byte_len),
        Some(&[0x5au8; 16][..])
    );
    assert!(capture.pool.release(desc.slot, desc.seq));
    assert!(capture.media.pop().is_none());
    server.join().unwrap();
    let _ = std::fs::remove_file(&path);
}

#[test]
fn submit_ops_preserves_raw_records() {
    let (path, listener) = bind_socket();
    let expected = [
        InputOp {
            kind: op::MOVE,
            agent: AgentId(2),
            flags: 0x3,
            window: 0x1234,
            timestamp_ns: 55,
            x: 1.5,
            y: -2.25,
            code: 7,
            reserved: 8,
            payload: [9; 24],
        },
        InputOp {
            kind: op::WAIT,
            agent: AgentId(2),
            flags: 0,
            window: 0x5678,
            timestamp_ns: 99,
            x: 0.0,
            y: 0.0,
            code: 250,
            reserved: 0,
            payload: [0; 24],
        },
    ];
    let server = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(5);
        let stream = accept_with_timeout(&listener, deadline);
        stream.set_nonblocking(true).unwrap();
        let (_, fds) = recv_hello(&stream, deadline);
        let (mut cmd, _feedback) = map_rings(fds);
        let ack = HelloAck {
            magic: SOCK_MAGIC,
            version: SOCK_VERSION,
            agent: 2,
            ok: 1,
        };
        send_ack(&stream, &ack);
        let received = collect_ops(&mut cmd, 2, Instant::now() + Duration::from_secs(5));
        assert_eq!(received.as_slice(), &expected[..]);
    });
    let mut client =
        PluginClient::connect_to(&path, AgentId(2), 0, Duration::from_secs(2)).unwrap();
    client.submit_ops(&expected).unwrap();
    server.join().unwrap();
    let _ = std::fs::remove_file(&path);
}
