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
