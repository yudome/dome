use std::{env::var, io::{Read, Write}, os::unix::net::UnixStream, time::Duration};

fn ask(what: &str) -> Option<String> {
    let path = format!("{}/hypr/{}/.socket.sock", var("XDG_RUNTIME_DIR").ok()?, var("HYPRLAND_INSTANCE_SIGNATURE").ok()?);
    let mut socket = UnixStream::connect(path).ok()?;
    socket.set_read_timeout(Some(Duration::from_millis(200))).ok()?;
    socket.write_all(what.as_bytes()).ok()?;
    let mut answer = String::new();
    socket.read_to_string(&mut answer).ok()?;
    Some(answer)
}

fn named(monitors: &str) -> Option<String> {
    let mut name = None;
    for line in monitors.lines() {
        if let Some(rest) = line.strip_prefix("Monitor ") { name = rest.split(" (ID").next() }
        if line.trim() == "focused: yes" { return name.map(Into::into) }
    }
    None
}

pub fn focused_screen() -> Option<String> { named(&ask("monitors")?) }

#[cfg(test)]
mod tests {
    #[test]
    fn finds_the_focused_monitor() {
        let text = "Monitor DP-1 (ID 0):\n\tscale: 1.60\n\tfocused: no\n\nMonitor HEADLESS-2 (ID 1):\n\tfocused: yes\n";
        assert_eq!(super::named(text).as_deref(), Some("HEADLESS-2"));
        assert_eq!(super::named("Monitor DP-1 (ID 0):\n\tfocused: no\n"), None);
    }
}
