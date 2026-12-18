use std::path::Path;
use std::sync::Mutex;

use ort::session::builder::GraphOptimizationLevel;
use ort::session::{Session, SessionInputValue, SessionOutputs};
use ort::value::Tensor;

use crate::ep::{self, Ep};
use crate::error::EarsError;

const WINDOW: usize = 512;
const CONTEXT: usize = 64;
const STATE_LEN: usize = 2 * 128;
const THRESHOLD: f32 = 0.5;
const MIN_SPEECH_FRAMES: usize = 8;
const MIN_SILENCE_FRAMES: usize = 8;
const MAX_SPEECH_FRAMES: usize = 625;

struct Inner {
    session: Session,
    state: [f32; STATE_LEN],
    context: [f32; CONTEXT],
    buffer: Vec<f32>,
    detected: bool,
    speech_frames: usize,
    silence_frames: usize,
    speech_total: usize,
}

impl Inner {
    fn accept(&mut self, chunk: &[f32]) {
        self.buffer.extend_from_slice(chunk);
        let mut offset = 0usize;
        while self.buffer.len() - offset >= WINDOW {
            let window: Vec<f32> = self.buffer[offset..offset + WINDOW].to_vec();
            offset += WINDOW;
            let prob = self.run(&window).unwrap_or(0.0);
            self.update(prob);
        }
        if offset > 0 {
            self.buffer.drain(..offset);
        }
    }

    fn run(&mut self, window: &[f32]) -> Result<f32, EarsError> {
        let mut input = [0.0f32; WINDOW + CONTEXT];
        input[..CONTEXT].copy_from_slice(&self.context);
        input[CONTEXT..].copy_from_slice(window);
        let outputs = {
            let sr = [16_000i64];
            let input_value = Tensor::from_array((vec![1usize, WINDOW + CONTEXT], input.to_vec()))
                .map_err(|e| EarsError::Model(format!("vad input: {e}")))?;
            let state_value = Tensor::from_array((vec![2usize, 1, 128], self.state.to_vec()))
                .map_err(|e| EarsError::Model(format!("vad state: {e}")))?;
            let sr_value = Tensor::from_array((vec![1usize], sr.to_vec()))
                .map_err(|e| EarsError::Model(format!("vad sr: {e}")))?;
            let inputs: Vec<(String, SessionInputValue)> = vec![
                ("input".into(), input_value.into()),
                ("state".into(), state_value.into()),
                ("sr".into(), sr_value.into()),
            ];
            self.session
                .run(inputs)
                .map_err(|e| EarsError::Model(format!("vad run: {e}")))?
        };
        let mut outputs = outputs;
        let prob = take_f32(&mut outputs, "output")?;
        let next_state = take_f32(&mut outputs, "stateN")?;
        if next_state.len() == STATE_LEN {
            self.state.copy_from_slice(&next_state);
        }
        self.context
            .copy_from_slice(&window[WINDOW - CONTEXT..WINDOW]);
        Ok(prob.first().copied().unwrap_or(0.0))
    }

    fn update(&mut self, prob: f32) {
        if prob >= THRESHOLD {
            self.silence_frames = 0;
            if self.detected {
                self.speech_total += 1;
                if self.speech_total >= MAX_SPEECH_FRAMES {
                    self.detected = false;
                    self.speech_total = 0;
                    self.speech_frames = 0;
                }
            } else {
                self.speech_frames += 1;
                if self.speech_frames >= MIN_SPEECH_FRAMES {
                    self.detected = true;
                    self.speech_frames = 0;
                    self.speech_total = 1;
                }
            }
        } else if self.detected {
            self.silence_frames += 1;
            if self.silence_frames >= MIN_SILENCE_FRAMES {
                self.detected = false;
                self.silence_frames = 0;
                self.speech_frames = 0;
                self.speech_total = 0;
            }
        } else {
            self.speech_frames = 0;
        }
    }

    fn reset(&mut self) {
        self.state.fill(0.0);
        self.context.fill(0.0);
        self.buffer.clear();
        self.detected = false;
        self.speech_frames = 0;
        self.silence_frames = 0;
        self.speech_total = 0;
    }
}

fn take_f32(outputs: &mut SessionOutputs<'_>, name: &str) -> Result<Vec<f32>, EarsError> {
    let value = outputs
        .remove(name)
        .ok_or_else(|| EarsError::Model(format!("vad missing output {name}")))?;
    let (_, data) = value
        .try_extract_tensor::<f32>()
        .map_err(|e| EarsError::Model(format!("vad output {name}: {e}")))?;
    Ok(data.to_vec())
}

pub struct Vad {
    inner: Mutex<Inner>,
    ep: Ep,
}

impl Vad {
    pub fn new(model_path: &Path) -> Result<Self, EarsError> {
        Self::new_with_ep(model_path, crate::ep::from_env())
    }

    pub fn new_with_ep(model_path: &Path, requested: Ep) -> Result<Self, EarsError> {
        let options = lupa_ortenv::LoadOptions {
            threads: Some(1),
            optimization: GraphOptimizationLevel::Level3,
            prefix: "",
            profiles: &[],
            tensorrt: false,
            parallel_execution: None,
            config_entries: &[],
        };
        let (session, actual_ep) = ep::load_session(requested, options, |mut builder| {
            builder
                .commit_from_file(model_path)
                .map_err(|error| format!("vad session: {error}"))
        })?;
        Ok(Self {
            inner: Mutex::new(Inner {
                session,
                state: [0.0; STATE_LEN],
                context: [0.0; CONTEXT],
                buffer: Vec::new(),
                detected: false,
                speech_frames: 0,
                silence_frames: 0,
                speech_total: 0,
            }),
            ep: actual_ep,
        })
    }

    pub fn ep(&self) -> Ep {
        self.ep
    }

    pub fn accept(&self, chunk: &[f32]) -> bool {
        let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        inner.accept(chunk);
        inner.detected
    }

    pub fn reset(&self) {
        let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        inner.reset();
    }
}
