use std::sync::OnceLock;

use crate::agent::{AgentGameResults, Game, agent_skip_reason, measure_game};
use crate::recorder::Recorder;
use crate::runner::{Bench, DetailTable};

static AIM_RESULTS: OnceLock<AgentGameResults> = OnceLock::new();
static BALLOONS_RESULTS: OnceLock<AgentGameResults> = OnceLock::new();
static G2048_RESULTS: OnceLock<AgentGameResults> = OnceLock::new();
static TYPING_RESULTS: OnceLock<AgentGameResults> = OnceLock::new();

pub fn game_results(game: Game) -> &'static AgentGameResults {
    match game {
        Game::Aim => AIM_RESULTS.get_or_init(|| measure_game(Game::Aim)),
        Game::Balloons => BALLOONS_RESULTS.get_or_init(|| measure_game(Game::Balloons)),
        Game::G2048 => G2048_RESULTS.get_or_init(|| measure_game(Game::G2048)),
        Game::Typing => TYPING_RESULTS.get_or_init(|| measure_game(Game::Typing)),
    }
}

pub struct AgentAim;

impl Bench for AgentAim {
    fn id(&self) -> &'static str {
        "agent.aim"
    }

    fn skip_reason(&self) -> Option<String> {
        agent_skip_reason()
    }

    fn run(&self, recorder: &mut Recorder) {
        recorder.record(game_results(Game::Aim).primary());
    }

    fn details(&self) -> Option<DetailTable> {
        Some(game_results(Game::Aim).detail())
    }
}

pub struct AgentBalloons;

impl Bench for AgentBalloons {
    fn id(&self) -> &'static str {
        "agent.balloons"
    }

    fn skip_reason(&self) -> Option<String> {
        agent_skip_reason()
    }

    fn run(&self, recorder: &mut Recorder) {
        recorder.record(game_results(Game::Balloons).primary());
    }

    fn details(&self) -> Option<DetailTable> {
        Some(game_results(Game::Balloons).detail())
    }
}

pub struct Agent2048;

impl Bench for Agent2048 {
    fn id(&self) -> &'static str {
        "agent.2048"
    }

    fn skip_reason(&self) -> Option<String> {
        agent_skip_reason()
    }

    fn run(&self, recorder: &mut Recorder) {
        recorder.record(game_results(Game::G2048).primary());
    }

    fn details(&self) -> Option<DetailTable> {
        Some(game_results(Game::G2048).detail())
    }
}

pub struct AgentTyping;

impl Bench for AgentTyping {
    fn id(&self) -> &'static str {
        "agent.typing"
    }

    fn skip_reason(&self) -> Option<String> {
        agent_skip_reason()
    }

    fn run(&self, recorder: &mut Recorder) {
        recorder.record(game_results(Game::Typing).primary());
    }

    fn details(&self) -> Option<DetailTable> {
        Some(game_results(Game::Typing).detail())
    }
}

pub struct AgentAimAccuracy;

impl Bench for AgentAimAccuracy {
    fn id(&self) -> &'static str {
        "agent.aim.accuracy"
    }

    fn skip_reason(&self) -> Option<String> {
        agent_skip_reason()
    }

    fn run(&self, recorder: &mut Recorder) {
        recorder.record(game_results(Game::Aim).aim_accuracy());
    }
}

pub struct AgentAimReactionP50;

impl Bench for AgentAimReactionP50 {
    fn id(&self) -> &'static str {
        "agent.aim.reaction_p50"
    }

    fn skip_reason(&self) -> Option<String> {
        agent_skip_reason()
    }

    fn run(&self, recorder: &mut Recorder) {
        recorder.record(game_results(Game::Aim).aim_reaction_p50());
    }
}

pub struct AgentAimReactionMean;

impl Bench for AgentAimReactionMean {
    fn id(&self) -> &'static str {
        "agent.aim.reaction_mean"
    }

    fn skip_reason(&self) -> Option<String> {
        agent_skip_reason()
    }

    fn run(&self, recorder: &mut Recorder) {
        recorder.record(game_results(Game::Aim).aim_reaction_mean());
    }
}

pub struct AgentTypingAccuracy;

impl Bench for AgentTypingAccuracy {
    fn id(&self) -> &'static str {
        "agent.typing.accuracy"
    }

    fn skip_reason(&self) -> Option<String> {
        agent_skip_reason()
    }

    fn run(&self, recorder: &mut Recorder) {
        recorder.record(game_results(Game::Typing).typing_accuracy());
    }
}

pub struct AgentBalloonsMisses;

impl Bench for AgentBalloonsMisses {
    fn id(&self) -> &'static str {
        "agent.balloons.misses"
    }

    fn skip_reason(&self) -> Option<String> {
        agent_skip_reason()
    }

    fn run(&self, recorder: &mut Recorder) {
        recorder.record(game_results(Game::Balloons).balloons_miss_rate());
    }
}

pub struct Agent2048Steps;

impl Bench for Agent2048Steps {
    fn id(&self) -> &'static str {
        "agent.2048.steps"
    }

    fn skip_reason(&self) -> Option<String> {
        agent_skip_reason()
    }

    fn run(&self, recorder: &mut Recorder) {
        recorder.record(game_results(Game::G2048).retention_2048_steps());
    }
}

pub struct Agent2048Invalid;

impl Bench for Agent2048Invalid {
    fn id(&self) -> &'static str {
        "agent.2048.invalid"
    }

    fn skip_reason(&self) -> Option<String> {
        agent_skip_reason()
    }

    fn run(&self, recorder: &mut Recorder) {
        recorder.record(game_results(Game::G2048).retention_2048_invalid());
    }
}

pub struct Agent2048ValidMoves;

impl Bench for Agent2048ValidMoves {
    fn id(&self) -> &'static str {
        "agent.2048.valid_moves"
    }

    fn skip_reason(&self) -> Option<String> {
        agent_skip_reason()
    }

    fn run(&self, recorder: &mut Recorder) {
        recorder.record(game_results(Game::G2048).valid_2048());
    }
}
