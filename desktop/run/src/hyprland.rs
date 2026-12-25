use kit::{Calls, Remote};
use std::{env::var, io::{BufRead, BufReader, Read, Write}, os::unix::net::UnixStream, thread, time::Duration};

fn reach(socket: &str) -> Option<UnixStream> { UnixStream::connect(format!("{}/hypr/{}/{socket}", var("XDG_RUNTIME_DIR").ok()?, var("HYPRLAND_INSTANCE_SIGNATURE").ok()?)).ok() }

fn ask(what: &str) -> Option<String> {
    let mut socket = reach(".socket.sock")?;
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

fn called<'a>(shell: &str, line: &'a str) -> Option<&'a str> { line.strip_prefix("custom>>")?.strip_prefix(shell)?.strip_prefix(' ').map(str::trim) }

pub fn keys<S: 'static>(shell: &'static str, calls: Calls<S>, remote: Remote<S>) {
    let Some(events) = reach(".socket2.sock") else { return };
    thread::spawn(move || for line in BufReader::new(events).split(b'\n').map_while(Result::ok) {
        let line = String::from_utf8_lossy(&line);
        let Some(name) = called(shell, &line) else { continue };
        let (calls, name) = (calls.clone(), name.to_string());
        remote.change(move |s, act| if let Err(why) = calls.run(&name, s, act) { eprintln!("{why}") });
    });
}

pub fn focused_screen() -> Option<String> { named(&ask("monitors")?) }

#[cfg(test)]
mod tests {
    #[test]
    fn hears_only_its_own_keys() {
        assert_eq!(super::called("dome", "custom>>dome panel"), Some("panel"));
        for other in ["custom>>domes panel", "custom>>other panel", "workspace>>dome panel", "custom>>dome"] { assert_eq!(super::called("dome", other), None, "{other}") }
    }

    #[test]
    fn finds_the_focused_monitor() {
        let text = "Monitor DP-1 (ID 0):\n\tscale: 1.60\n\tfocused: no\n\nMonitor HEADLESS-2 (ID 1):\n\tfocused: yes\n";
        assert_eq!(super::named(text).as_deref(), Some("HEADLESS-2"));
        assert_eq!(super::named("Monitor DP-1 (ID 0):\n\tfocused: no\n"), None);
    }
}
