pub mod batch;
pub mod client;
pub mod dictation;
pub mod keys;
pub mod motion;

pub use batch::{Batch, Button, DEFAULT_REFRESH_HZ, DEFAULT_TARGET_WIDTH, FLAG_PASTE, Op, OpSink};
pub use client::{
    CAPTURE_AGENT, CAPTURE_POOL_SLOTS, CAPTURE_SLOT_BYTES, CAPTURE_TILE_SIZE, CMD_RING_CAPACITY,
    Capture, CaptureMeta, ClientError, ConnectOpts, FEEDBACK_RING_CAPACITY, Feedback,
    HELLO_FLAG_CAPTURE, Hello, HelloAck, MEDIA_RING_CAPACITY, PluginClient, SOCK_MAGIC,
    SOCK_VERSION, ctrl, err, fallback, fb, resolve_socket_path,
};
pub use dictation::{Delta, Dictation};
pub use keys::{
    Chord, KeyError, KeyStroke, Mods, PASTE_THRESHOLD, TextPlan, parse_chord, parse_key, plan_text,
    stroke,
};
pub use motion::{Curve, Point, Preset, Sample, Stepper, fitts_ms, min_jerk};
