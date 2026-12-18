use std::collections::HashMap;
use std::sync::Arc;

use lupa_omni::{Config as OmniConfig, VramEstimate};

use crate::protocol::{Placement, Placements, VramStatus};

pub const DEFAULT_VRAM_BUDGET_MB: u64 = 5632;
pub const OMNI_FULL_LAYERS: i32 = 999;
pub const OMNI_PARTIAL_MIN_LAYERS: i32 = 5;

pub type PlacementOverrides = HashMap<Model, Placement>;
pub type OmniVramEstimator = Arc<dyn Fn(i32) -> Result<VramEstimate, String> + Send + Sync>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Model {
    Wake,
    Vad,
    Stt,
    Eot,
    Ocr,
    Embed,
    Detector,
    Omni,
}

impl Model {
    pub const ALL: [Self; 8] = [
        Self::Wake,
        Self::Vad,
        Self::Stt,
        Self::Eot,
        Self::Ocr,
        Self::Embed,
        Self::Detector,
        Self::Omni,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Wake => "wake",
            Self::Vad => "vad",
            Self::Stt => "stt",
            Self::Eot => "eot",
            Self::Ocr => "ocr",
            Self::Embed => "embed",
            Self::Detector => "detector",
            Self::Omni => "omni",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "wake" => Some(Self::Wake),
            "vad" => Some(Self::Vad),
            "stt" | "foreword" => Some(Self::Stt),
            "eot" | "smartturn" | "smart_turn" => Some(Self::Eot),
            "ocr" => Some(Self::Ocr),
            "embed" | "embedder" => Some(Self::Embed),
            "detector" => Some(Self::Detector),
            "omni" => Some(Self::Omni),
            _ => None,
        }
    }

    pub fn priority(self) -> u8 {
        match self {
            Self::Wake | Self::Vad | Self::Stt | Self::Eot => 0,
            Self::Ocr | Self::Embed | Self::Detector => 1,
            Self::Omni => 2,
        }
    }

    pub fn preferred(self) -> Placement {
        match self {
            Self::Wake | Self::Vad => Placement::Cpu,
            Self::Stt | Self::Eot | Self::Ocr | Self::Embed | Self::Detector | Self::Omni => {
                Placement::Gpu
            }
        }
    }

    pub fn vram_mb(self) -> u64 {
        match self {
            Self::Wake => 190,
            Self::Vad => 190,
            Self::Stt => 512,
            Self::Eot => 128,
            Self::Ocr => 450,
            Self::Embed => 774,
            Self::Detector => 242,
            Self::Omni => 2731,
        }
    }
}

pub fn parse_override(value: &str) -> Option<Placement> {
    let value = value.trim().to_ascii_lowercase();
    match value.as_str() {
        "gpu" | "cuda" => Some(Placement::Gpu),
        "cpu" => Some(Placement::Cpu),
        _ => value
            .strip_prefix("partial:")
            .and_then(|text| text.parse::<u32>().ok())
            .filter(|&layers| layers > 0 && layers <= i32::MAX as u32)
            .map(Placement::Partial),
    }
}

pub fn omni_config_estimator(config: OmniConfig) -> OmniVramEstimator {
    Arc::new(move |layers| {
        let mut config = config.clone();
        config.n_gpu_layers = layers;
        lupa_omni::estimate_vram(&config).map_err(|error| error.to_string())
    })
}

fn default_omni_estimator() -> OmniVramEstimator {
    Arc::new(|layers| {
        if layers <= 0 {
            return Ok(VramEstimate::default());
        }
        let margin = lupa_omni::VRAM_MARGIN_BYTES;
        let full_mb = Model::Omni.vram_mb();
        let layer_count = u64::try_from(layers)
            .unwrap_or(1)
            .min(OMNI_FULL_LAYERS as u64);
        let needed_mb = 1000 + full_mb.saturating_sub(1000) * layer_count / OMNI_FULL_LAYERS as u64;
        Ok(VramEstimate {
            required_bytes: needed_mb
                .saturating_sub(margin.div_ceil(1 << 20))
                .saturating_mul(1 << 20),
            free_bytes: u64::MAX,
            margin_bytes: margin,
            devices: 1,
            n_gpu_layers: layers,
            ..VramEstimate::default()
        })
    })
}

pub fn overrides_from_env() -> PlacementOverrides {
    overrides_from_lookup(|name| std::env::var(name).ok())
}

fn overrides_from_lookup(lookup: impl Fn(&str) -> Option<String>) -> PlacementOverrides {
    let mut overrides = PlacementOverrides::new();
    for model in Model::ALL {
        let key = format!("LUPA_PLACEMENT_{}", model.name().to_ascii_uppercase());
        if let Some(value) = lookup(&key)
            && let Some(placement) = parse_override(&value)
        {
            overrides.insert(model, placement);
        }
    }
    overrides
}

impl Placements {
    pub fn get(&self, model: Model) -> Placement {
        match model {
            Model::Wake => self.wake,
            Model::Vad => self.vad,
            Model::Stt => self.stt,
            Model::Eot => self.eot,
            Model::Ocr => self.ocr,
            Model::Embed => self.embed,
            Model::Detector => self.detector,
            Model::Omni => self.omni,
        }
    }

    pub fn set(&mut self, model: Model, placement: Placement) {
        match model {
            Model::Wake => self.wake = placement,
            Model::Vad => self.vad = placement,
            Model::Stt => self.stt = placement,
            Model::Eot => self.eot = placement,
            Model::Ocr => self.ocr = placement,
            Model::Embed => self.embed = placement,
            Model::Detector => self.detector = placement,
            Model::Omni => self.omni = placement,
        }
    }

    pub fn any_gpu(&self) -> bool {
        Model::ALL.iter().any(|&model| self.get(model).is_gpu())
    }

    pub fn cpu_fallback(&self) -> Self {
        let mut placements = *self;
        for model in Model::ALL {
            if placements.get(model).is_gpu() {
                placements.set(model, Placement::Cpu);
            }
        }
        placements
    }
}

pub trait GpuProbe: Send + Sync {
    fn free_mb(&self) -> Option<u64>;
}

pub struct NvidiaProbe;

impl GpuProbe for NvidiaProbe {
    fn free_mb(&self) -> Option<u64> {
        let output = std::process::Command::new("nvidia-smi")
            .args(["--query-gpu=memory.free", "--format=csv,noheader,nounits"])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&output.stdout);
        text.lines()
            .find_map(|line| line.trim().parse::<u64>().ok())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Admission {
    pub placement: Placement,
    pub demote: Vec<Model>,
}

pub(crate) fn largest_fitting_omni_layers(
    max_layers: i32,
    budget_free_mb: u64,
    probe_free_mb: u64,
    mut estimate: impl FnMut(i32) -> Result<VramEstimate, String>,
) -> Option<(i32, VramEstimate)> {
    if max_layers <= 0 {
        return None;
    }
    let fits = |estimate: &VramEstimate| {
        if estimate.devices == 0 {
            return false;
        }
        let needed = estimate.needed_mb();
        needed <= budget_free_mb && needed <= estimate.free_mb().min(probe_free_mb)
    };
    let full = estimate(max_layers).ok()?;
    if full.devices == 0 {
        return None;
    }
    if fits(&full) {
        return Some((max_layers, full));
    }
    if max_layers <= 1 {
        return None;
    }
    let first = estimate(1).ok()?;
    if first.devices == 0 || !fits(&first) {
        return None;
    }
    let mut best = (1, first);
    let mut low = 2;
    let mut high = max_layers - 1;
    while low <= high {
        let middle = low + (high - low) / 2;
        match estimate(middle) {
            Ok(found) if found.devices > 0 => {
                if fits(&found) {
                    best = (middle, found);
                    low = middle + 1;
                } else {
                    high = middle - 1;
                }
            }
            Ok(_) => return None,
            Err(_) => high = middle - 1,
        }
    }
    Some(best)
}

pub struct Planner {
    budget_mb: u64,
    enabled: bool,
    probe: Arc<dyn GpuProbe>,
    overrides: PlacementOverrides,
    placements: Placements,
    omni_estimator: OmniVramEstimator,
    omni_estimates: HashMap<i32, VramEstimate>,
    omni_mb: u64,
}

impl Planner {
    pub fn new(budget_mb: u64, enabled: bool, probe: Arc<dyn GpuProbe>) -> Self {
        Self::with_overrides(budget_mb, enabled, probe, PlacementOverrides::new())
    }

    pub fn with_overrides(
        budget_mb: u64,
        enabled: bool,
        probe: Arc<dyn GpuProbe>,
        overrides: PlacementOverrides,
    ) -> Self {
        Self {
            budget_mb,
            enabled,
            probe,
            overrides,
            placements: Placements::default(),
            omni_estimator: default_omni_estimator(),
            omni_estimates: HashMap::new(),
            omni_mb: 0,
        }
    }

    pub fn with_estimator(mut self, omni_estimator: OmniVramEstimator) -> Self {
        self.omni_estimator = omni_estimator;
        self.omni_estimates.clear();
        self.omni_mb = 0;
        self
    }

    pub fn budget_mb(&self) -> u64 {
        self.budget_mb
    }

    pub fn placements(&self) -> Placements {
        self.placements
    }

    fn estimate_omni(&mut self, layers: i32) -> Result<VramEstimate, String> {
        if let Some(&estimate) = self.omni_estimates.get(&layers) {
            return Ok(estimate);
        }
        let estimate = (self.omni_estimator)(layers)?;
        self.omni_estimates.insert(layers, estimate);
        Ok(estimate)
    }

    fn omni_mb_for(&mut self, placement: Placement) -> u64 {
        match placement {
            Placement::Off | Placement::Cpu => 0,
            Placement::Gpu => self
                .estimate_omni(OMNI_FULL_LAYERS)
                .ok()
                .filter(|estimate| estimate.devices > 0)
                .map(|estimate| estimate.needed_mb())
                .unwrap_or(0),
            Placement::Partial(layers) => i32::try_from(layers)
                .ok()
                .and_then(|layers| self.estimate_omni(layers).ok())
                .filter(|estimate| estimate.devices > 0)
                .map(|estimate| estimate.needed_mb())
                .unwrap_or(0),
        }
    }

    pub fn set(&mut self, model: Model, placement: Placement) {
        self.placements.set(model, placement);
        if model == Model::Omni {
            self.omni_mb = self.omni_mb_for(placement);
        }
    }

    pub fn clear(&mut self, models: &[Model]) {
        for &model in models {
            self.set(model, Placement::Off);
        }
    }

    fn placed_mb(&self, model: Model) -> u64 {
        if model == Model::Omni {
            self.omni_mb
        } else {
            model.vram_mb()
        }
    }

    pub fn used_mb(&self) -> u64 {
        Model::ALL
            .iter()
            .filter(|&&model| self.placements.get(model).is_gpu())
            .map(|&model| self.placed_mb(model))
            .sum()
    }

    pub fn admit(&mut self, model: Model) -> Admission {
        let preferred = self
            .overrides
            .get(&model)
            .copied()
            .unwrap_or_else(|| model.preferred());
        if !preferred.is_gpu() {
            self.set(model, Placement::Cpu);
            return Admission {
                placement: Placement::Cpu,
                demote: Vec::new(),
            };
        }
        if !self.enabled {
            self.set(model, Placement::Cpu);
            return Admission {
                placement: Placement::Cpu,
                demote: Vec::new(),
            };
        }
        if model == Model::Omni {
            return self.admit_omni(preferred);
        }
        let Some(free_mb) = self.probe.free_mb() else {
            self.set(model, Placement::Cpu);
            return Admission {
                placement: Placement::Cpu,
                demote: Vec::new(),
            };
        };
        if self.placements.get(model).is_gpu() {
            return Admission {
                placement: self.placements.get(model),
                demote: Vec::new(),
            };
        }
        let need_mb = model.vram_mb();
        let mut remaining_used = self.used_mb();
        let mut candidates: Vec<Model> = Model::ALL
            .iter()
            .copied()
            .filter(|&candidate| {
                candidate != model
                    && candidate.priority() > model.priority()
                    && self.placements.get(candidate).is_gpu()
            })
            .collect();
        candidates.sort_by_key(|&candidate| {
            (
                std::cmp::Reverse(candidate.priority()),
                std::cmp::Reverse(self.placed_mb(candidate)),
            )
        });
        let mut freed_mb = 0u64;
        let mut demote = Vec::new();
        let fits = |used: u64, freed: u64| {
            used.saturating_add(need_mb) <= self.budget_mb
                && free_mb.saturating_add(freed) >= need_mb
        };
        let mut admitted = fits(remaining_used, freed_mb);
        if !admitted {
            for candidate in candidates {
                let candidate_mb = self.placed_mb(candidate);
                remaining_used = remaining_used.saturating_sub(candidate_mb);
                freed_mb = freed_mb.saturating_add(candidate_mb);
                demote.push(candidate);
                if fits(remaining_used, freed_mb) {
                    admitted = true;
                    break;
                }
            }
        }
        if admitted {
            for &candidate in &demote {
                self.set(candidate, Placement::Off);
            }
            self.set(model, Placement::Gpu);
            Admission {
                placement: Placement::Gpu,
                demote,
            }
        } else {
            self.set(model, Placement::Cpu);
            Admission {
                placement: Placement::Cpu,
                demote: Vec::new(),
            }
        }
    }

    fn admit_omni(&mut self, preferred: Placement) -> Admission {
        let current = self.placements.get(Model::Omni);
        if current.is_gpu() {
            return Admission {
                placement: current,
                demote: Vec::new(),
            };
        }
        let Some(probe_free_mb) = self.probe.free_mb() else {
            self.set(Model::Omni, Placement::Cpu);
            return Admission {
                placement: Placement::Cpu,
                demote: Vec::new(),
            };
        };
        let max_layers = match preferred {
            Placement::Partial(layers) => i32::try_from(layers)
                .unwrap_or(OMNI_FULL_LAYERS)
                .min(OMNI_FULL_LAYERS),
            _ => OMNI_FULL_LAYERS,
        };
        let budget_free_mb = self.budget_mb.saturating_sub(self.used_mb());
        let found = {
            let estimator = &self.omni_estimator;
            let cache = &mut self.omni_estimates;
            largest_fitting_omni_layers(max_layers, budget_free_mb, probe_free_mb, |layers| {
                if let Some(&estimate) = cache.get(&layers) {
                    return Ok(estimate);
                }
                let estimate = estimator(layers)?;
                cache.insert(layers, estimate);
                Ok(estimate)
            })
        };
        let Some((layers, estimate)) = found else {
            self.set(Model::Omni, Placement::Cpu);
            return Admission {
                placement: Placement::Cpu,
                demote: Vec::new(),
            };
        };
        if layers < OMNI_PARTIAL_MIN_LAYERS {
            self.set(Model::Omni, Placement::Cpu);
            return Admission {
                placement: Placement::Cpu,
                demote: Vec::new(),
            };
        }
        let placement = if layers >= OMNI_FULL_LAYERS {
            Placement::Gpu
        } else {
            Placement::Partial(layers as u32)
        };
        self.omni_estimates.insert(layers, estimate);
        self.set(Model::Omni, placement);
        Admission {
            placement,
            demote: Vec::new(),
        }
    }

    pub fn status(&self) -> VramStatus {
        let used_mb = self.used_mb();
        let free_mb = self.budget_mb.saturating_sub(used_mb);
        let device_free_mb = if self.enabled {
            self.probe.free_mb()
        } else {
            None
        };
        let available_mb = device_free_mb.map_or(0, |free| free.min(free_mb));
        VramStatus {
            budget_mb: self.budget_mb,
            used_mb,
            free_mb,
            available_mb,
            device_free_mb,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    const OMNI_MEASURED_MS: [(i32, f64, f64); 7] = [
        (0, 1069.3, 3299.5),
        (5, 683.1, 620.1),
        (10, 628.3, 572.0),
        (15, 425.6, 584.3),
        (20, 626.9, 366.4),
        (25, 377.7, 505.4),
        (OMNI_FULL_LAYERS, 241.0, 236.3),
    ];

    struct FakeProbe {
        free: Mutex<Option<u64>>,
    }

    impl FakeProbe {
        fn new(free: Option<u64>) -> Arc<Self> {
            Arc::new(Self {
                free: Mutex::new(free),
            })
        }

        fn set(&self, free: Option<u64>) {
            *self.free.lock().unwrap() = free;
        }
    }

    impl GpuProbe for FakeProbe {
        fn free_mb(&self) -> Option<u64> {
            *self.free.lock().unwrap()
        }
    }

    fn estimator(
        devices: u32,
        free_mb: u64,
        needed: impl Fn(i32) -> u64 + Send + Sync + 'static,
    ) -> OmniVramEstimator {
        let free_bytes = free_mb.saturating_mul(1 << 20);
        let margin = lupa_omni::VRAM_MARGIN_BYTES;
        let margin_mb = margin.div_ceil(1 << 20);
        Arc::new(move |layers| {
            let needed_mb = needed(layers);
            Ok(VramEstimate {
                required_bytes: needed_mb.saturating_sub(margin_mb).saturating_mul(1 << 20),
                free_bytes,
                margin_bytes: margin,
                devices,
                n_gpu_layers: layers,
                ..VramEstimate::default()
            })
        })
    }

    #[test]
    fn preferred_devices_follow_measured_speedups() {
        assert_eq!(
            Model::Wake.preferred(),
            Placement::Cpu,
            "wake p50 0.001 ms on both; p99 CPU 6.1 ms vs CUDA 9.5 ms"
        );
        assert_eq!(
            Model::Vad.preferred(),
            Placement::Cpu,
            "Silero VAD 0.19 ms CPU vs 0.50 ms CUDA, plus 170-190 MiB VRAM each"
        );
        assert_eq!(
            Model::Stt.preferred(),
            Placement::Gpu,
            "Foreword 72 ms CPU vs 29 ms CUDA per step"
        );
        assert_eq!(
            Model::Eot.preferred(),
            Placement::Gpu,
            "SmartTurn 188 ms CPU vs 5 ms CUDA per step"
        );
        for model in [Model::Ocr, Model::Embed, Model::Detector, Model::Omni] {
            assert_eq!(
                model.preferred(),
                Placement::Gpu,
                "eyes and omni are much faster on GPU"
            );
        }
    }

    #[test]
    fn cpu_preferred_models_never_take_vram_or_demote_gpu_models() {
        let probe = FakeProbe::new(Some(8192));
        let mut planner = Planner::new(5632, true, probe);
        assert_eq!(planner.admit(Model::Omni).placement, Placement::Gpu);
        let used = planner.used_mb();
        let wake = planner.admit(Model::Wake);
        assert_eq!(wake.placement, Placement::Cpu);
        assert!(wake.demote.is_empty());
        let vad = planner.admit(Model::Vad);
        assert_eq!(vad.placement, Placement::Cpu);
        assert!(vad.demote.is_empty());
        assert_eq!(planner.placements().wake, Placement::Cpu);
        assert_eq!(planner.placements().vad, Placement::Cpu);
        assert_eq!(planner.placements().omni, Placement::Gpu);
        assert_eq!(planner.used_mb(), used);
    }

    #[test]
    fn overrides_choose_per_model_device() {
        let probe = FakeProbe::new(Some(8192));
        let mut overrides = PlacementOverrides::new();
        overrides.insert(Model::Wake, Placement::Gpu);
        overrides.insert(Model::Stt, Placement::Cpu);
        overrides.insert(Model::Eot, Placement::Cpu);
        let mut planner = Planner::with_overrides(5632, true, probe, overrides);
        assert_eq!(planner.admit(Model::Wake).placement, Placement::Gpu);
        assert_eq!(planner.used_mb(), Model::Wake.vram_mb());
        assert_eq!(planner.admit(Model::Stt).placement, Placement::Cpu);
        assert_eq!(planner.admit(Model::Eot).placement, Placement::Cpu);
        assert_eq!(planner.used_mb(), Model::Wake.vram_mb());
        assert_eq!(parse_override("gpu"), Some(Placement::Gpu));
        assert_eq!(parse_override("CPU"), Some(Placement::Cpu));
        assert_eq!(parse_override("partial:12"), Some(Placement::Partial(12)));
        assert_eq!(parse_override("partial:0"), None);
        assert_eq!(parse_override("bogus"), None);
    }

    #[test]
    fn omni_partial_crossover_matches_measured_latencies() {
        let (_, cpu_answer, cpu_tick) = OMNI_MEASURED_MS[0];
        let crossover = OMNI_MEASURED_MS
            .iter()
            .skip(1)
            .find(|(_, answer, tick)| *answer < cpu_answer && *tick < cpu_tick)
            .map(|(layers, _, _)| *layers)
            .unwrap();
        assert_eq!(
            OMNI_PARTIAL_MIN_LAYERS, crossover,
            "measured (n, answer_ms, tick_ms): {OMNI_MEASURED_MS:?}; CPU n=0; n=0 with GPU mmproj unavailable"
        );
        assert_eq!(OMNI_PARTIAL_MIN_LAYERS, 5);
        let probe = FakeProbe::new(Some(8192));
        let mut below =
            Planner::new(808, true, probe).with_estimator(estimator(1, 8192, |layers| {
                800 + u64::try_from(layers).unwrap() * 2
            }));
        assert_eq!(below.admit(Model::Omni).placement, Placement::Cpu);
        assert_eq!(below.used_mb(), 0);

        let probe = FakeProbe::new(Some(8192));
        let mut at = Planner::new(810, true, probe).with_estimator(estimator(1, 8192, |layers| {
            800 + u64::try_from(layers).unwrap() * 2
        }));
        assert_eq!(at.admit(Model::Omni).placement, Placement::Partial(5));
        assert_eq!(at.used_mb(), 810);
    }

    #[test]
    fn omni_partial_picks_largest_that_fits_budget() {
        let probe = FakeProbe::new(Some(8192));
        let mut planner =
            Planner::new(1200, true, probe).with_estimator(estimator(1, 8192, |layers| {
                800 + u64::try_from(layers).unwrap() * 2
            }));
        let admission = planner.admit(Model::Omni);
        assert_eq!(admission.placement, Placement::Partial(200));
        assert!(admission.demote.is_empty());
        assert_eq!(planner.used_mb(), 1200);
        assert_eq!(planner.status().free_mb, 0);
    }

    #[test]
    fn omni_partial_respects_device_free_and_demotes_for_reflex() {
        let probe = FakeProbe::new(Some(8192));
        let mut planner =
            Planner::new(1200, true, probe).with_estimator(estimator(1, 8192, |layers| {
                800 + u64::try_from(layers).unwrap() * 2
            }));
        assert_eq!(
            planner.admit(Model::Omni).placement,
            Placement::Partial(200)
        );
        let stt = planner.admit(Model::Stt);
        assert_eq!(stt.placement, Placement::Gpu);
        assert_eq!(stt.demote, vec![Model::Omni]);
        assert_eq!(planner.placements().omni, Placement::Off);
        assert_eq!(planner.used_mb(), Model::Stt.vram_mb());

        let probe = FakeProbe::new(Some(8192));
        let mut planner =
            Planner::new(5632, true, probe).with_estimator(estimator(1, 1000, |layers| {
                800 + u64::try_from(layers).unwrap() * 2
            }));
        assert_eq!(
            planner.admit(Model::Omni).placement,
            Placement::Partial(100)
        );
        assert_eq!(planner.used_mb(), 1000);
    }

    #[test]
    fn omni_partial_falls_back_to_cpu_without_gpu_or_fit() {
        let probe = FakeProbe::new(Some(8192));
        let mut planner =
            Planner::new(5632, true, probe).with_estimator(estimator(0, 8192, |_| 800));
        assert_eq!(planner.admit(Model::Omni).placement, Placement::Cpu);
        assert_eq!(planner.used_mb(), 0);

        let probe = FakeProbe::new(Some(8192));
        let mut planner =
            Planner::new(5632, true, probe).with_estimator(estimator(1, 801, |layers| {
                800 + u64::try_from(layers).unwrap() * 2
            }));
        assert_eq!(planner.admit(Model::Omni).placement, Placement::Cpu);
        assert_eq!(planner.used_mb(), 0);
    }

    #[test]
    fn env_overrides_are_per_model() {
        let overrides = overrides_from_lookup(|name| match name {
            "LUPA_PLACEMENT_WAKE" => Some("gpu".to_string()),
            "LUPA_PLACEMENT_STT" => Some("cpu".to_string()),
            "LUPA_PLACEMENT_OMNI" => Some("invalid".to_string()),
            "LUPA_PLACEMENT_OCR" => Some("partial:12".to_string()),
            _ => None,
        });
        assert_eq!(overrides.get(&Model::Wake), Some(&Placement::Gpu));
        assert_eq!(overrides.get(&Model::Stt), Some(&Placement::Cpu));
        assert_eq!(overrides.get(&Model::Omni), None);
        assert_eq!(overrides.get(&Model::Ocr), Some(&Placement::Partial(12)));
        assert_eq!(overrides.len(), 3);
    }

    #[test]
    fn priority_admission_demotes_lower_priority_models() {
        let probe = FakeProbe::new(Some(8192));
        let budget = Model::Omni.vram_mb() + Model::Ocr.vram_mb() + 100;
        let mut planner = Planner::new(budget, true, probe.clone());
        assert_eq!(planner.admit(Model::Omni).placement, Placement::Gpu);
        assert_eq!(planner.used_mb(), Model::Omni.vram_mb());
        let admission = planner.admit(Model::Ocr);
        assert_eq!(admission.placement, Placement::Gpu);
        assert!(admission.demote.is_empty());
        let admission = planner.admit(Model::Embed);
        assert_eq!(admission.placement, Placement::Gpu);
        assert_eq!(admission.demote, vec![Model::Omni]);
        assert_eq!(planner.placements().omni, Placement::Off);
        assert_eq!(planner.placements().ocr, Placement::Gpu);
        assert_eq!(planner.placements().embed, Placement::Gpu);
        assert_eq!(
            planner.used_mb(),
            Model::Ocr.vram_mb() + Model::Embed.vram_mb()
        );
    }

    #[test]
    fn reflex_admission_demotes_omni_and_never_waits() {
        let probe = FakeProbe::new(Some(8192));
        let budget = Model::Omni.vram_mb() + 100;
        let mut planner = Planner::new(budget, true, probe);
        assert_eq!(planner.admit(Model::Omni).placement, Placement::Gpu);
        let stt = planner.admit(Model::Stt);
        assert_eq!(stt.placement, Placement::Gpu);
        assert_eq!(stt.demote, vec![Model::Omni]);
        let eot = planner.admit(Model::Eot);
        assert_eq!(eot.placement, Placement::Gpu);
        assert!(eot.demote.is_empty());
        assert_eq!(
            planner.used_mb(),
            Model::Stt.vram_mb() + Model::Eot.vram_mb()
        );
    }

    #[test]
    fn no_cuda_or_low_device_free_falls_back_to_cpu() {
        let probe = FakeProbe::new(None);
        let mut planner = Planner::new(5632, true, probe.clone());
        assert_eq!(planner.admit(Model::Omni).placement, Placement::Cpu);
        assert_eq!(planner.status().available_mb, 0);
        probe.set(Some(64));
        let mut planner = Planner::new(5632, true, probe.clone());
        assert_eq!(planner.admit(Model::Omni).placement, Placement::Cpu);
        let status = planner.status();
        assert_eq!(status.used_mb, 0);
        assert_eq!(status.free_mb, 5632);
        assert_eq!(status.available_mb, 64);
        assert_eq!(status.device_free_mb, Some(64));
    }

    #[test]
    fn disabled_planner_never_uses_gpu() {
        let probe = FakeProbe::new(Some(8192));
        let mut planner = Planner::new(5632, false, probe);
        for model in Model::ALL {
            assert_eq!(planner.admit(model).placement, Placement::Cpu);
        }
        assert_eq!(planner.used_mb(), 0);
        assert_eq!(planner.status().available_mb, 0);
    }
}
