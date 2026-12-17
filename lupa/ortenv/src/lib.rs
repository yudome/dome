use std::sync::OnceLock;

use ort::environment::Environment;

fn ensure_provider_libs() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let Some(dir) = exe.parent() else {
        return;
    };
    if dir.join("libonnxruntime_providers_shared.so").exists() {
        return;
    }
    let mut search = dir.to_path_buf();
    let mut found = None;
    for _ in 0..6 {
        if search.join("libonnxruntime_providers_shared.so").exists() {
            found = Some(search);
            break;
        }
        if !search.pop() {
            break;
        }
    }
    let Some(src) = found else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(&src) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str.starts_with("libonnxruntime_providers") && name_str.ends_with(".so") {
            let dst = dir.join(&name);
            if !dst.exists() {
                #[cfg(unix)]
                let _ = std::os::unix::fs::symlink(entry.path(), &dst);
            }
        }
    }
}

static ENV: OnceLock<Result<Environment, String>> = OnceLock::new();

pub fn env() -> Result<&'static Environment, String> {
    ENV.get_or_init(|| {
        ensure_provider_libs();
        ort::init()
            .with_name("lupa")
            .with_telemetry(false)
            .build()
            .map_err(|e| e.to_string())
    })
    .as_ref()
    .map_err(Clone::clone)
}
