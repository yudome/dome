use std::{path::Path, process::{Command, Stdio}};

pub fn env_name(provider: &str) -> &'static str {
    match provider { "openai" => "OPENAI_API_KEY", "anthropic" => "ANTHROPIC_API_KEY", "gemini" => "GEMINI_API_KEY", "openrouter" => "OPENROUTER_API_KEY", _ => "" }
}

pub fn find(name: &str, env: &str) -> Result<String, String> {
    let clean = |s: String| Some(s.trim().to_string()).filter(|s| !s.is_empty());
    let plain = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) && !name.starts_with('.');
    let (given, kept) = (std::env::var_os("CREDENTIALS_DIRECTORY"), dome_core::data_dir().join("credentials"));
    let file = |dir: &Path| std::fs::read_to_string(dir.join(name)).ok().filter(|_| plain).and_then(clean);
    let ring = || Command::new("secret-tool").args(["lookup", "service", "lupa", "key", name]).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()
        .filter(|o| o.status.success()).and_then(|o| String::from_utf8(o.stdout).ok());
    given.as_deref().and_then(|d| file(Path::new(d))).or_else(|| file(&kept)).or_else(|| if plain { ring().and_then(clean) } else { None })
        .or_else(|| if env.is_empty() { None } else { std::env::var(env).ok().and_then(clean) })
        .ok_or_else(|| missing(name, env, &kept, given.is_some()))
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
}
