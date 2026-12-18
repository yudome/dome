pub mod a11y;
pub mod agent;
pub mod app;
pub mod capture;
pub mod core;
pub mod eyes;
pub mod hands;
pub mod idle;
pub mod input;
pub mod memory;
pub mod mind;
pub mod wake;

use crate::runner::Bench;

pub use a11y::A11ySnapshot;
pub use agent::{
    Agent2048, Agent2048Invalid, Agent2048Steps, Agent2048ValidMoves, AgentAim, AgentAimAccuracy,
    AgentAimReactionMean, AgentAimReactionP50, AgentBalloons, AgentBalloonsMisses, AgentTyping,
    AgentTypingAccuracy,
};
pub use app::{ActiveAllocPerFrame, ActiveTileCopies, ActiveVram, IdlePoll, IdleVram};
pub use capture::{EyesCaptureToIndex, EyesCaptureToIndexCpu};
pub use core::CoreRing;
pub use eyes::{
    EyesDetector, EyesFirstAfterIdle, EyesIconEmbed, EyesOcrDet, EyesOcrRec, EyesRescan, EyesTile,
};
pub use hands::{HandsClicksAccuracy, HandsClicksPerMin, HandsWpm, HandsWpmAccuracy};
pub use idle::EngineIdle;
pub use input::{InputOpToEvent, SANDBOX_ENV, sandbox_guard};
pub use memory::MemoryEmbedder;
pub use mind::{MindAction, MindFirstMotion, MindGrounding};
pub use wake::{
    ForewordStep, SmartTurnStep, VadStep, WakeFast, WakeFirstClick, WakeFirstMotion,
    WakeFirstMotionFast, WakeTriggerCoverage, WakeWordStep,
};

static A11Y_SNAPSHOT: A11ySnapshot = A11ySnapshot;
static IDLE_APP_VRAM: IdleVram = IdleVram;
static IDLE_APP_POLL: IdlePoll = IdlePoll;
static ACTIVE_APP_VRAM: ActiveVram = ActiveVram;
static ACTIVE_APP_ALLOC: ActiveAllocPerFrame = ActiveAllocPerFrame;
static ACTIVE_APP_COPIES: ActiveTileCopies = ActiveTileCopies;
static CORE_RING: CoreRing = CoreRing;
static EYES_CAPTURE_TO_INDEX: EyesCaptureToIndex = EyesCaptureToIndex;
static EYES_CAPTURE_TO_INDEX_CPU: EyesCaptureToIndexCpu = EyesCaptureToIndexCpu;
static EYES_TILE: EyesTile = EyesTile;
static EYES_RESCAN: EyesRescan = EyesRescan;
static EYES_FIRST_AFTER_IDLE: EyesFirstAfterIdle = EyesFirstAfterIdle;
static EYES_OCR_DET: EyesOcrDet = EyesOcrDet;
static EYES_OCR_REC: EyesOcrRec = EyesOcrRec;
static EYES_DETECTOR: EyesDetector = EyesDetector;
static EYES_ICON_EMBED: EyesIconEmbed = EyesIconEmbed;
static WAKE_FAST: WakeFast = WakeFast;
static WAKE_FIRST: WakeFirstMotion = WakeFirstMotion;
static WAKE_FIRST_FAST: WakeFirstMotionFast = WakeFirstMotionFast;
static WAKE_TRIGGER: WakeTriggerCoverage = WakeTriggerCoverage;
static WAKE_CLICK: WakeFirstClick = WakeFirstClick;
static WAKE_WORD: WakeWordStep = WakeWordStep;
static WAKE_VAD: VadStep = VadStep;
static WAKE_SMART_TURN: SmartTurnStep = SmartTurnStep;
static WAKE_FOREWORD: ForewordStep = ForewordStep;
static INPUT_OP: InputOpToEvent = InputOpToEvent;
static HANDS_WPM: HandsWpm = HandsWpm;
static HANDS_WPM_ACCURACY: HandsWpmAccuracy = HandsWpmAccuracy;
static HANDS_CLICKS: HandsClicksPerMin = HandsClicksPerMin;
static HANDS_CLICKS_ACCURACY: HandsClicksAccuracy = HandsClicksAccuracy;
static AGENT_AIM: AgentAim = AgentAim;
static AGENT_AIM_ACCURACY: AgentAimAccuracy = AgentAimAccuracy;
static AGENT_AIM_REACTION_P50: AgentAimReactionP50 = AgentAimReactionP50;
static AGENT_AIM_REACTION_MEAN: AgentAimReactionMean = AgentAimReactionMean;
static AGENT_BALLOONS: AgentBalloons = AgentBalloons;
static AGENT_BALLOONS_MISSES: AgentBalloonsMisses = AgentBalloonsMisses;
static AGENT_2048: Agent2048 = Agent2048;
static AGENT_2048_STEPS: Agent2048Steps = Agent2048Steps;
static AGENT_2048_INVALID: Agent2048Invalid = Agent2048Invalid;
static AGENT_2048_VALID: Agent2048ValidMoves = Agent2048ValidMoves;
static AGENT_TYPING: AgentTyping = AgentTyping;
static AGENT_TYPING_ACCURACY: AgentTypingAccuracy = AgentTypingAccuracy;
static MIND_FIRST: MindFirstMotion = MindFirstMotion;
static MIND_ACTION: MindAction = MindAction;
static MIND_GROUNDING: MindGrounding = MindGrounding;
static MEMORY_EMBEDDER: MemoryEmbedder = MemoryEmbedder;
static IDLE_RSS: EngineIdle = EngineIdle::Rss;
static IDLE_CPU: EngineIdle = EngineIdle::Cpu;

static REGISTRY: [&'static (dyn Bench + Sync); 48] = [
    &A11Y_SNAPSHOT,
    &IDLE_APP_VRAM,
    &IDLE_APP_POLL,
    &ACTIVE_APP_VRAM,
    &ACTIVE_APP_ALLOC,
    &ACTIVE_APP_COPIES,
    &AGENT_AIM,
    &AGENT_AIM_ACCURACY,
    &AGENT_AIM_REACTION_P50,
    &AGENT_AIM_REACTION_MEAN,
    &AGENT_BALLOONS,
    &AGENT_BALLOONS_MISSES,
    &AGENT_2048,
    &AGENT_2048_STEPS,
    &AGENT_2048_INVALID,
    &AGENT_2048_VALID,
    &AGENT_TYPING,
    &AGENT_TYPING_ACCURACY,
    &CORE_RING,
    &EYES_CAPTURE_TO_INDEX,
    &EYES_CAPTURE_TO_INDEX_CPU,
    &EYES_TILE,
    &EYES_RESCAN,
    &EYES_FIRST_AFTER_IDLE,
    &EYES_OCR_DET,
    &EYES_OCR_REC,
    &EYES_DETECTOR,
    &EYES_ICON_EMBED,
    &WAKE_FAST,
    &WAKE_FIRST,
    &WAKE_FIRST_FAST,
    &WAKE_TRIGGER,
    &WAKE_CLICK,
    &WAKE_WORD,
    &WAKE_VAD,
    &WAKE_SMART_TURN,
    &WAKE_FOREWORD,
    &INPUT_OP,
    &HANDS_WPM,
    &HANDS_WPM_ACCURACY,
    &HANDS_CLICKS,
    &HANDS_CLICKS_ACCURACY,
    &MIND_FIRST,
    &MIND_ACTION,
    &MIND_GROUNDING,
    &MEMORY_EMBEDDER,
    &IDLE_RSS,
    &IDLE_CPU,
];

pub fn registry() -> &'static [&'static (dyn Bench + Sync)] {
    &REGISTRY
}
