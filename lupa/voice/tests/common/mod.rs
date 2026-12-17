use lupa_voice::{Backend, Device, Linnet, ModelKind, Phonon};

pub fn build(spec: &str) -> Box<dyn Backend> {
    match spec {
        "phonon" => Box::new(Phonon::new(Phonon::default_dir())),
        "phonon-1" => Box::new(Phonon::new(Phonon::default_dir()).with_threads(1)),
        "phonon-4" => Box::new(Phonon::new(Phonon::default_dir()).with_threads(4)),
        "phonon-8" => Box::new(Phonon::new(Phonon::default_dir()).with_threads(8)),
        "phonon-cuda" => Box::new(Phonon::with_device(Phonon::default_dir(), Device::Cuda)),
        "linnet" => Box::new(Linnet::new(Linnet::default_dir())),
        "linnet-1" => Box::new(Linnet::with_threads(Linnet::default_dir(), 1)),
        "linnet-4" => Box::new(Linnet::with_threads(Linnet::default_dir(), 4)),
        other => ModelKind::parse(other)
            .unwrap_or_else(|| panic!("unknown backend {other}"))
            .backend(),
    }
}
