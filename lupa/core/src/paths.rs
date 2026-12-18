use std::ffi::OsString;
use std::path::PathBuf;

fn env_nonempty(name: &str) -> Option<OsString> {
    std::env::var_os(name).filter(|value| !value.is_empty())
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default()
}

pub fn data() -> PathBuf {
    env_nonempty("LUPA_DATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join("lupa-data"))
}

pub fn models() -> PathBuf {
    env_nonempty("LUPA_MODELS_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| data().join("models"))
}

pub fn cache() -> PathBuf {
    data().join("cache")
}

pub fn memory() -> PathBuf {
    data().join("memory").join("memory.redb")
}

pub fn eval() -> PathBuf {
    env_nonempty("LUPA_EVAL_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| data().join("eval"))
}

pub fn train() -> PathBuf {
    env_nonempty("LUPA_TRAIN_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| data().join("train"))
}

pub fn runtime() -> PathBuf {
    data().join("runtime")
}

pub fn llama_mtmd() -> PathBuf {
    env_nonempty("LUPA_LLAMA_MTMD_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| runtime().join("llama-mtmd"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    const VARS: &[&str] = &[
        "LUPA_DATA",
        "LUPA_MODELS_DIR",
        "LUPA_EVAL_DIR",
        "LUPA_TRAIN_DIR",
        "LUPA_LLAMA_MTMD_DIR",
        "HOME",
        "XDG_DATA_HOME",
    ];

    struct Restore(Vec<(&'static str, Option<OsString>)>);

    impl Drop for Restore {
        fn drop(&mut self) {
            for &(name, ref value) in &self.0 {
                unsafe {
                    match value {
                        Some(value) => std::env::set_var(name, value),
                        None => std::env::remove_var(name),
                    }
                }
            }
        }
    }

    fn set(name: &str, value: Option<&str>) {
        unsafe {
            match value {
                Some(value) => std::env::set_var(name, value),
                None => std::env::remove_var(name),
            }
        }
    }

    #[test]
    fn resolves_paths_with_env_precedence() {
        let _restore = Restore(
            VARS.iter()
                .map(|&name| (name, std::env::var_os(name)))
                .collect(),
        );
        for name in VARS {
            set(name, None);
        }
        set("HOME", Some("/home/user"));
        set("XDG_DATA_HOME", Some("/xdg"));
        assert_eq!(data(), Path::new("/home/user/lupa-data"));
        assert_eq!(models(), Path::new("/home/user/lupa-data/models"));
        assert_eq!(cache(), Path::new("/home/user/lupa-data/cache"));
        assert_eq!(memory(), Path::new("/home/user/lupa-data/memory/memory.redb"));
        assert_eq!(eval(), Path::new("/home/user/lupa-data/eval"));
        assert_eq!(train(), Path::new("/home/user/lupa-data/train"));
        assert_eq!(runtime(), Path::new("/home/user/lupa-data/runtime"));
        assert_eq!(llama_mtmd(), Path::new("/home/user/lupa-data/runtime/llama-mtmd"));

        for name in VARS {
            set(name, Some(""));
        }
        set("HOME", Some("/home/user"));
        set("XDG_DATA_HOME", Some("/xdg"));
        assert_eq!(data(), Path::new("/home/user/lupa-data"));
        assert_eq!(models(), Path::new("/home/user/lupa-data/models"));
        assert_eq!(eval(), Path::new("/home/user/lupa-data/eval"));
        assert_eq!(train(), Path::new("/home/user/lupa-data/train"));
        assert_eq!(llama_mtmd(), Path::new("/home/user/lupa-data/runtime/llama-mtmd"));

        set("LUPA_DATA", Some("/data"));
        set("LUPA_MODELS_DIR", Some("/models"));
        set("LUPA_EVAL_DIR", Some("/eval"));
        set("LUPA_TRAIN_DIR", Some("/train"));
        set("LUPA_LLAMA_MTMD_DIR", Some("/llama"));
        assert_eq!(data(), Path::new("/data"));
        assert_eq!(models(), Path::new("/models"));
        assert_eq!(cache(), Path::new("/data/cache"));
        assert_eq!(memory(), Path::new("/data/memory/memory.redb"));
        assert_eq!(eval(), Path::new("/eval"));
        assert_eq!(train(), Path::new("/train"));
        assert_eq!(runtime(), Path::new("/data/runtime"));
        assert_eq!(llama_mtmd(), Path::new("/llama"));

        set("HOME", None);
        set("XDG_DATA_HOME", None);
        set("LUPA_DATA", None);
        set("LUPA_MODELS_DIR", None);
        set("LUPA_EVAL_DIR", None);
        set("LUPA_TRAIN_DIR", None);
        set("LUPA_LLAMA_MTMD_DIR", None);
        assert_eq!(data(), Path::new("lupa-data"));
        assert_eq!(models(), Path::new("lupa-data/models"));
        assert_eq!(eval(), Path::new("lupa-data/eval"));
        assert_eq!(train(), Path::new("lupa-data/train"));
        assert_eq!(llama_mtmd(), Path::new("lupa-data/runtime/llama-mtmd"));
    }
}
