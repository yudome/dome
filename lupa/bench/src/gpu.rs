use std::fs::{self, OpenOptions};
use std::os::fd::AsRawFd;
use std::path::PathBuf;
use std::sync::OnceLock;

static SHARED: OnceLock<Result<GpuLock, String>> = OnceLock::new();

pub struct GpuLock {
    _file: fs::File,
}

impl GpuLock {
    pub fn hold() -> Result<(), String> {
        match SHARED.get_or_init(Self::acquire) {
            Ok(_) => Ok(()),
            Err(error) => Err(error.clone()),
        }
    }

    fn acquire() -> Result<Self, String> {
        let path = std::env::var_os("LUPA_BENCH_GPU_LOCK")
            .map(PathBuf::from)
            .unwrap_or_else(|| lupa_core::paths::data().join("gpu.lock"));
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .map_err(|error| format!("open gpu lock {}: {error}", path.display()))?;
        loop {
            let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) };
            if rc == 0 {
                break;
            }
            let error = std::io::Error::last_os_error();
            if error.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return Err(format!("flock {}: {error}", path.display()));
        }
        Ok(Self { _file: file })
    }
}
