use dome_core::Result as Done;
use std::{io::Write, os::unix::fs::OpenOptionsExt, path::{Path, PathBuf}, process::{Command, Stdio}};

pub fn env_name(provider: &str) -> &'static str {
    match provider { "openai" => "OPENAI_API_KEY", "anthropic" => "ANTHROPIC_API_KEY", "gemini" => "GEMINI_API_KEY", "openrouter" => "OPENROUTER_API_KEY", _ => "" }
}

pub fn find(name: &str, env: &str) -> Result<String, String> {
    let clean = |s: String| Some(s.trim().to_string()).filter(|s| !s.is_empty());
    let plain = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) && !name.starts_with('.');
    let (given, kept) = (std::env::var_os("CREDENTIALS_DIRECTORY"), folder());
    let file = |dir: &Path| std::fs::read_to_string(dir.join(name)).ok().filter(|_| plain).and_then(clean);
    let ring = || Command::new("secret-tool").args(["lookup", "service", "lupa", "key", name]).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()
        .filter(|o| o.status.success()).and_then(|o| String::from_utf8(o.stdout).ok());
    given.as_deref().and_then(|d| file(Path::new(d))).or_else(|| file(&kept)).or_else(|| if plain { ring().and_then(clean) } else { None })
        .or_else(|| if env.is_empty() { None } else { std::env::var(env).ok().and_then(clean) })
        .ok_or_else(|| missing(name, env, &kept, given.is_some()))
}

fn folder() -> PathBuf { dome_core::data_dir().join("credentials") }

fn filled(p: &Path) -> bool { std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() > 0) }

pub fn mine(name: &str) -> bool { filled(&folder().join(name)) }

pub fn seen(name: &str, env: &[String]) -> bool {
    mine(name) || std::env::var_os("CREDENTIALS_DIRECTORY").is_some_and(|d| filled(&Path::new(&d).join(name))) || env.first().is_some_and(|e| std::env::var_os(e).is_some_and(|v| !v.is_empty()))
}

pub fn write(file: &Path, text: &[u8]) -> Done<()> {
    std::fs::create_dir_all(file.parent().unwrap_or(Path::new("/")))?;
    let new = file.with_extension("new");
    let _ = std::fs::remove_file(&new);
    std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&new)?.write_all(text)?;
    Ok(std::fs::rename(new, file)?)
}

pub fn keep(name: &str, key: Option<&str>) -> Done<()> { keep_in(&folder(), name, key) }

fn keep_in(dir: &Path, name: &str, key: Option<&str>) -> Done<()> {
    anyhow::ensure!(!name.is_empty() && !name.starts_with('.') && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)), "that provider name cannot be used");
    let Some(key) = key.map(str::trim) else { return match std::fs::remove_file(dir.join(name)) { Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()), _ => Ok(()) } };
    anyhow::ensure!((8..=4096).contains(&key.len()) && key.chars().all(|c| c.is_ascii_graphic()), "that does not look like an API key");
    write(&dir.join(name), key.as_bytes())
}

fn missing(name: &str, env: &str, kept: &Path, service: bool) -> String {
    let var = if env.is_empty() { String::new() } else { format!(" or ${env}") };
    let unseen = if service { "" } else { " A key that only agentd.service gets is not visible here." };
    format!("no key called {name} in {}, the keyring{var}.{unseen} To add it: secret-tool store --label=Lupa service lupa key {name}", kept.display())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_key_says_where_it_was_looked_for() {
        let said = missing("work", "WORK_KEY", Path::new("/data/credentials"), false);
        for part in ["called work in /data/credentials", "$WORK_KEY", "agentd.service", "service lupa key work"] { assert!(said.contains(part), "{said}") }
        let said = missing("work", "", Path::new("/data/credentials"), true);
        assert!(!said.contains('$') && !said.contains("agentd.service"), "{said}");
    }

    #[test]
    fn a_key_is_kept_for_the_user_only() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        keep_in(d.path(), "some.ai", Some(" test-key-1 \n")).unwrap();
        let f = d.path().join("some.ai");
        assert_eq!((std::fs::read_to_string(&f).unwrap().as_str(), std::fs::metadata(&f).unwrap().permissions().mode() & 0o777), ("test-key-1", 0o600));
        for (name, key) in [("../x", "test-key-1"), ("", "test-key-1"), ("a", "short"), ("a", "two words here")] { assert!(keep_in(d.path(), name, Some(key)).is_err()) }
        keep_in(d.path(), "some.ai", None).unwrap();
        keep_in(d.path(), "some.ai", None).unwrap();
        assert!(!f.exists());
    }
}
