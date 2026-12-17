use std::sync::Arc;

use crate::protocol::{Placement, Placements, VramStatus};

pub const DEFAULT_VRAM_BUDGET_MB: u64 = 5632;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Model {
    Wake,
    Stt,
    Tts,
    Ocr,
    Embed,
    Detector,
    Omni,
}

impl Model {
    pub const ALL: [Self; 7] = [
        Self::Wake,
        Self::Stt,
        Self::Tts,
        Self::Ocr,
        Self::Embed,
        Self::Detector,
        Self::Omni,
    ];

    pub fn priority(self) -> u8 {
        match self {
            Self::Wake | Self::Stt | Self::Tts => 0,
            Self::Ocr | Self::Embed | Self::Detector => 1,
            Self::Omni => 2,
        }
    }

    pub fn vram_mb(self) -> u64 {
        match self {
            Self::Wake => 128,
            Self::Stt => 512,
            Self::Tts => 256,
            Self::Ocr => 256,
            Self::Embed => 640,
            Self::Detector => 256,
            Self::Omni => 3584,
        }
    }
}

impl Placements {
    pub fn get(&self, model: Model) -> Placement {
        match model {
            Model::Wake => self.wake,
            Model::Stt => self.stt,
            Model::Tts => self.tts,
            Model::Ocr => self.ocr,
            Model::Embed => self.embed,
            Model::Detector => self.detector,
            Model::Omni => self.omni,
        }
    }

    pub fn set(&mut self, model: Model, placement: Placement) {
        match model {
            Model::Wake => self.wake = placement,
            Model::Stt => self.stt = placement,
            Model::Tts => self.tts = placement,
            Model::Ocr => self.ocr = placement,
            Model::Embed => self.embed = placement,
            Model::Detector => self.detector = placement,
            Model::Omni => self.omni = placement,
        }
    }

    pub fn any_gpu(&self) -> bool {
        Model::ALL
            .iter()
            .any(|&model| self.get(model) == Placement::Gpu)
    }

    pub fn cpu_fallback(&self) -> Self {
        let mut placements = *self;
        for model in Model::ALL {
            if placements.get(model) == Placement::Gpu {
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
            .args([
                "--query-gpu=memory.free",
                "--format=csv,noheader,nounits",
            ])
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

pub struct Planner {
    budget_mb: u64,
    enabled: bool,
    probe: Arc<dyn GpuProbe>,
    placements: Placements,
}

impl Planner {
    pub fn new(budget_mb: u64, enabled: bool, probe: Arc<dyn GpuProbe>) -> Self {
        Self {
            budget_mb,
            enabled,
            probe,
            placements: Placements::default(),
        }
    }

    pub fn budget_mb(&self) -> u64 {
        self.budget_mb
    }

    pub fn placements(&self) -> Placements {
        self.placements
    }

    pub fn set(&mut self, model: Model, placement: Placement) {
        self.placements.set(model, placement);
    }

    pub fn clear(&mut self, models: &[Model]) {
        for &model in models {
            self.placements.set(model, Placement::Off);
        }
    }

    pub fn used_mb(&self) -> u64 {
        Model::ALL
            .iter()
            .filter(|&&model| self.placements.get(model) == Placement::Gpu)
            .map(|&model| model.vram_mb())
            .sum()
    }

    pub fn admit(&mut self, model: Model) -> Admission {
        if !self.enabled {
            self.placements.set(model, Placement::Cpu);
            return Admission {
                placement: Placement::Cpu,
                demote: Vec::new(),
            };
        }
        let Some(free_mb) = self.probe.free_mb() else {
            self.placements.set(model, Placement::Cpu);
            return Admission {
                placement: Placement::Cpu,
                demote: Vec::new(),
            };
        };
        if self.placements.get(model) == Placement::Gpu {
            return Admission {
                placement: Placement::Gpu,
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
                    && self.placements.get(candidate) == Placement::Gpu
            })
            .collect();
        candidates.sort_by_key(|&candidate| {
            (
                std::cmp::Reverse(candidate.priority()),
                std::cmp::Reverse(candidate.vram_mb()),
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
                remaining_used = remaining_used.saturating_sub(candidate.vram_mb());
                freed_mb = freed_mb.saturating_add(candidate.vram_mb());
                demote.push(candidate);
                if fits(remaining_used, freed_mb) {
                    admitted = true;
                    break;
                }
            }
        }
        if admitted {
            for &candidate in &demote {
                self.placements.set(candidate, Placement::Off);
            }
            self.placements.set(model, Placement::Gpu);
            Admission {
                placement: Placement::Gpu,
                demote,
            }
        } else {
            self.placements.set(model, Placement::Cpu);
            Admission {
                placement: Placement::Cpu,
                demote: Vec::new(),
            }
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

    #[test]
    fn priority_admission_demotes_lower_priority_models() {
        let probe = FakeProbe::new(Some(8192));
        let mut planner = Planner::new(4000, true, probe.clone());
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
        let mut planner = Planner::new(4000, true, probe);
        assert_eq!(planner.admit(Model::Omni).placement, Placement::Gpu);
        let wake = planner.admit(Model::Wake);
        assert_eq!(wake.placement, Placement::Gpu);
        assert!(wake.demote.is_empty());
        let stt = planner.admit(Model::Stt);
        assert_eq!(stt.placement, Placement::Gpu);
        assert_eq!(stt.demote, vec![Model::Omni]);
        assert_eq!(
            planner.used_mb(),
            Model::Wake.vram_mb() + Model::Stt.vram_mb()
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
