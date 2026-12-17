pub mod core;
pub mod eyes;
pub mod idle;
pub mod input;
pub mod voice;
pub mod wake;

use crate::runner::Bench;

pub use core::CoreRing;
pub use eyes::{EyesRescan, EyesTile};
pub use idle::EngineIdle;
pub use input::{InputOpToEvent, SANDBOX_ENV, sandbox_guard};
pub use voice::{VoiceCut, VoiceTtfb};
pub use wake::{WakeFast, WakeFirstClick, WakeFirstMotion};

static CORE_RING: CoreRing = CoreRing;
static EYES_TILE: EyesTile = EyesTile;
static EYES_RESCAN: EyesRescan = EyesRescan;
static VOICE_CUT: VoiceCut = VoiceCut;
static VOICE_TTFB: VoiceTtfb = VoiceTtfb;
static WAKE_FAST: WakeFast = WakeFast;
static WAKE_FIRST: WakeFirstMotion = WakeFirstMotion;
static WAKE_CLICK: WakeFirstClick = WakeFirstClick;
static INPUT_OP: InputOpToEvent = InputOpToEvent;
static IDLE_RSS: EngineIdle = EngineIdle::Rss;
static IDLE_CPU: EngineIdle = EngineIdle::Cpu;

static REGISTRY: [&'static (dyn Bench + Sync); 11] = [
    &CORE_RING,
    &EYES_TILE,
    &EYES_RESCAN,
    &VOICE_CUT,
    &VOICE_TTFB,
    &WAKE_FAST,
    &WAKE_FIRST,
    &WAKE_CLICK,
    &INPUT_OP,
    &IDLE_RSS,
    &IDLE_CPU,
];

pub fn registry() -> &'static [&'static (dyn Bench + Sync)] {
    &REGISTRY
}
