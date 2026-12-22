use std::{path::Path, process::{Command, Stdio}};

pub fn env_name(provider: &str) -> &'static str {
    match provider { "openai" => "OPENAI_API_KEY", "anthropic" => "ANTHROPIC_API_KEY", "gemini" => "GEMINI_API_KEY", "openrouter" => "OPENROUTER_API_KEY", _ => "" }
}

pub fn find(name: &str, env: &str) -> Option<String> {
    let clean = |s: String| Some(s.trim().to_string()).filter(|s| !s.is_empty());
    let plain = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) && !name.starts_with('.');
    let file = || std::env::var_os("CREDENTIALS_DIRECTORY").filter(|_| plain).and_then(|d| std::fs::read_to_string(Path::new(&d).join(name)).ok());
    let ring = || Command::new("secret-tool").args(["lookup", "service", "lupa", "key", name]).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()
        .filter(|o| o.status.success()).and_then(|o| String::from_utf8(o.stdout).ok());
    file().and_then(clean).or_else(|| if plain { ring().and_then(clean) } else { None })
        .or_else(|| if env.is_empty() { None } else { std::env::var(env).ok().and_then(clean) })
}
