use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use lupa_bench::hands::*;
use lupa_bench::report::print_detail_table;
use lupa_hands::{Batch, Button, Point, Preset};

fn lupa_latency(target: &Target, win: &Win, trials: usize, lupa: &mut Lupa) {
    let _ = win;
    let a = (220.0f32, 160.0f32);
    let b = (760.0f32, 420.0f32);
    let mut vals = Vec::new();
    let mut walls = Vec::new();
    let mut cpus = Vec::new();
    let mut errors = 0usize;
    for i in 0..trials {
        let (x, y) = if i % 2 == 0 { a } else { b };
        target.drain();
        let batch = Batch::new().move_to(Point::new(x, y), Preset::Instant);
        let result = lupa.submit_wait(
            win.address,
            &batch,
            Point::new(x, y),
            Duration::from_secs(2),
        );
        if std::env::var_os("LUPA_HB_DEBUG").is_some() {
            eprintln!("debug lupa move {i} submit_wait={:?}", result.as_ref().map(|r| r.0));
        }
        let Ok((started, wall, cpu)) = result else {
            errors += 1;
            continue;
        };
        let seat = "lupa-1";
        let ev = target.recv_until(Duration::from_secs(2), |ev| match ev {
            Ev::Motion { seat: s, x: ex, y: ey, .. } if s == seat => {
                (*ex - x as f64).abs() < 1.0 && (*ey - y as f64).abs() < 1.0
            }
            _ => false,
        });
        match ev {
            Some(ev) => {
                let ns = match ev { Ev::Motion { ns, .. } => ns, _ => 0 };
                vals.push((ns as i128 - started as i128) as f64 / 1e6);
                walls.push(wall);
                cpus.push(cpu);
            }
            None => {
                if std::env::var_os("LUPA_HB_DEBUG").is_some() {
                    eprintln!("debug lupa move {i} timeout");
                }
                errors += 1;
            }
        }
    }
    report_latency("lupa", "move", &vals, &walls, &cpus, errors);

    let mut vals = Vec::new();
    let mut walls = Vec::new();
    let mut cpus = Vec::new();
    let mut errors = 0usize;
    for i in 0..trials {
        let (x, y) = if i % 2 == 0 { a } else { b };
        target.drain();
        let batch = Batch::new().click(Button::Left);
        let result = lupa.submit_wait(
            win.address,
            &batch,
            Point::new(x, y),
            Duration::from_secs(2),
        );
        if std::env::var_os("LUPA_HB_DEBUG").is_some() {
            eprintln!("debug lupa click {i} submit_wait={:?}", result.as_ref().map(|r| r.0));
        }
        let Ok((started, wall, cpu)) = result else {
            errors += 1;
            continue;
        };
        let ev = target.recv_until(Duration::from_secs(2), |ev| {
            matches!(
                ev,
                Ev::Button { seat, button, state, .. }
                    if seat == "lupa-1" && *button == POINTER_BUTTON_LEFT && *state == 1
            )
        });
        match ev {
            Some(Ev::Button { ns, .. }) => {
                vals.push((ns as i128 - started as i128) as f64 / 1e6);
                walls.push(wall);
                cpus.push(cpu);
            }
            other => {
                if std::env::var_os("LUPA_HB_DEBUG").is_some() {
                    eprintln!("debug lupa click other={other:?}");
                }
                errors += 1;
            }
        }
    }
    report_latency("lupa", "click", &vals, &walls, &cpus, errors);

    let mut vals = Vec::new();
    let mut walls = Vec::new();
    let mut cpus = Vec::new();
    let mut errors = 0usize;
    for _ in 0..trials {
        target.drain();
        let batch = Batch::new().key("a").unwrap();
        let Ok((started, wall, cpu)) = lupa.submit_wait(
            win.address,
            &batch,
            Point::new(a.0, a.1),
            Duration::from_secs(2),
        ) else {
            errors += 1;
            continue;
        };
        let ev = target.recv_until(Duration::from_secs(2), |ev| {
            matches!(ev, Ev::Key { seat, state: 1, text, .. } if seat == "lupa-1" && text == "a")
        });
        match ev {
            Some(Ev::Key { ns, .. }) => {
                vals.push((ns as i128 - started as i128) as f64 / 1e6);
                walls.push(wall);
                cpus.push(cpu);
            }
            _ => errors += 1,
        }
    }
    report_latency("lupa", "key", &vals, &walls, &cpus, errors);

    let text = ascii100();
    let mut vals = Vec::new();
    let mut walls = Vec::new();
    let mut cpus = Vec::new();
    let mut errors = 0usize;
    for _ in 0..trials {
        target.drain();
        let batch = Batch::new().type_text(&text);
        let Ok((started, wall, cpu)) = lupa.submit_wait(
            win.address,
            &batch,
            Point::new(a.0, a.1),
            Duration::from_secs(5),
        ) else {
            errors += 1;
            continue;
        };
        let mut got = String::new();
        let mut last_ns = 0u64;
        let deadline = Instant::now() + Duration::from_secs(5);
        while got.len() < text.len() && Instant::now() < deadline {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                break;
            };
            match target.rx.recv_timeout(remaining) {
                Ok(Ev::Key { ns, seat, state: 1, text: piece, .. })
                    if seat == "lupa-1" =>
                {
                    got.push_str(&piece);
                    last_ns = ns;
                    if got == text {
                        break;
                    }
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
        if got == text && last_ns > 0 {
            vals.push((last_ns as i128 - started as i128) as f64 / 1e6);
            walls.push(wall);
            cpus.push(cpu);
        } else {
            errors += 1;
        }
    }
    report_latency("lupa", "text", &vals, &walls, &cpus, errors);
}

fn wtype_args_key(key: &str) -> Vec<String> {
    vec!["-k".to_string(), key.to_string()]
}

fn wtype_latency(target: &Target, trials: usize) {
    if !tool_available("wtype") {
        report_na("wtype", "key", "not installed");
        report_na("wtype", "text", "not installed");
        report_na("wtype", "move", "no pointer");
        report_na("wtype", "click", "no pointer");
        return;
    }
    let mut vals = Vec::new();
    let mut walls = Vec::new();
    let mut cpus = Vec::new();
    let mut errors = 0usize;
    for _ in 0..trials {
        target.drain();
        let Ok(running) = Running::spawn("wtype", &wtype_args_key("a")) else {
            errors += 1;
            continue;
        };
        let started = running.start_ns();
        let ev = target.recv_until(Duration::from_secs(2), |ev| {
            matches!(ev, Ev::Key { seat, state: 1, text, .. } if seat == "Hyprland" && text == "a")
        });
        let (ok, cpu, wall) = running.reap();
        if let (Some(Ev::Key { ns, .. }), true) = (ev, ok) {
            vals.push((ns as i128 - started as i128) as f64 / 1e6);
            walls.push(wall);
            cpus.push(cpu);
        } else {
            errors += 1;
        }
    }
    report_latency("wtype", "key", &vals, &walls, &cpus, errors);

    let text = ascii100();
    let mut vals = Vec::new();
    let mut walls = Vec::new();
    let mut cpus = Vec::new();
    let mut errors = 0usize;
    for _ in 0..trials {
        target.drain();
        let Ok(running) = Running::spawn("wtype", std::slice::from_ref(&text)) else {
            errors += 1;
            continue;
        };
        let started = running.start_ns();
        let mut got = String::new();
        let mut last_ns = 0u64;
        let deadline = Instant::now() + Duration::from_secs(5);
        while got.len() < text.len() && Instant::now() < deadline {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                break;
            };
            match target.rx.recv_timeout(remaining) {
                Ok(Ev::Key { ns, seat, state: 1, text: piece, .. })
                    if seat == "Hyprland" =>
                {
                    got.push_str(&piece);
                    last_ns = ns;
                    if got == text {
                        break;
                    }
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
        let (ok, cpu, wall) = running.reap();
        if ok && got == text && last_ns > 0 {
            vals.push((last_ns as i128 - started as i128) as f64 / 1e6);
            walls.push(wall);
            cpus.push(cpu);
        } else {
            errors += 1;
        }
    }
    report_latency("wtype", "text", &vals, &walls, &cpus, errors);
}

fn wlrctl_latency(target: &Target, win: &Win, trials: usize) {
    if !tool_available("wlrctl") {
        report_na("wlrctl", "move", "not installed");
        report_na("wlrctl", "click", "not installed");
        report_na("wlrctl", "key", "not installed");
        report_na("wlrctl", "text", "not installed");
        return;
    }
    let mut vals = Vec::new();
    let mut walls = Vec::new();
    let mut cpus = Vec::new();
    let mut errors = 0usize;
    for i in 0..trials {
        let Ok((cx, cy)) = cursor_pos() else {
            errors += 1;
            continue;
        };
        let (dx, dy) = if i % 2 == 0 { (40.0, 20.0) } else { (-40.0, -20.0) };
        let expected_x = cx + dx - win.at_x;
        let expected_y = cy + dy - win.at_y;
        target.drain();
        let args = vec![
            "pointer".to_string(),
            "move".to_string(),
            format!("{}", dx as i32),
            format!("{}", dy as i32),
        ];
        let Ok(running) = Running::spawn("wlrctl", &args) else {
            errors += 1;
            continue;
        };
        let started = running.start_ns();
        let ev = target.recv_until(Duration::from_secs(2), |ev| {
            matches!(
                ev,
                Ev::Motion { seat, x, y, .. }
                    if seat == "Hyprland"
                        && (*x - expected_x).abs() < 1.5
                        && (*y - expected_y).abs() < 1.5
            )
        });
        let (ok, cpu, wall) = running.reap();
        if let (Some(Ev::Motion { ns, .. }), true) = (ev, ok) {
            vals.push((ns as i128 - started as i128) as f64 / 1e6);
            walls.push(wall);
            cpus.push(cpu);
        } else {
            errors += 1;
        }
    }
    report_latency("wlrctl", "move", &vals, &walls, &cpus, errors);

    let mut vals = Vec::new();
    let mut walls = Vec::new();
    let mut cpus = Vec::new();
    let mut errors = 0usize;
    for _ in 0..trials {
        target.drain();
        let args = vec![
            "pointer".to_string(),
            "click".to_string(),
            "left".to_string(),
        ];
        let Ok(running) = Running::spawn("wlrctl", &args) else {
            errors += 1;
            continue;
        };
        let started = running.start_ns();
        let ev = target.recv_until(Duration::from_secs(2), |ev| {
            matches!(
                ev,
                Ev::Button { seat, button, state, .. }
                    if seat == "Hyprland" && *button == POINTER_BUTTON_LEFT && *state == 1
            )
        });
        let (ok, cpu, wall) = running.reap();
        if let (Some(Ev::Button { ns, .. }), true) = (ev, ok) {
            vals.push((ns as i128 - started as i128) as f64 / 1e6);
            walls.push(wall);
            cpus.push(cpu);
        } else {
            errors += 1;
        }
    }
    report_latency("wlrctl", "click", &vals, &walls, &cpus, errors);

    let mut vals = Vec::new();
    let mut walls = Vec::new();
    let mut cpus = Vec::new();
    let mut errors = 0usize;
    for _ in 0..trials {
        target.drain();
        let args = vec![
            "keyboard".to_string(),
            "type".to_string(),
            "a".to_string(),
        ];
        let Ok(running) = Running::spawn("wlrctl", &args) else {
            errors += 1;
            continue;
        };
        let started = running.start_ns();
        let ev = target.recv_until(Duration::from_secs(2), |ev| {
            matches!(ev, Ev::Key { seat, state: 1, text, .. } if seat == "Hyprland" && text == "a")
        });
        let (ok, cpu, wall) = running.reap();
        if let (Some(Ev::Key { ns, .. }), true) = (ev, ok) {
            vals.push((ns as i128 - started as i128) as f64 / 1e6);
            walls.push(wall);
            cpus.push(cpu);
        } else {
            errors += 1;
        }
    }
    report_latency("wlrctl", "key", &vals, &walls, &cpus, errors);

    let text = ascii100();
    let mut vals = Vec::new();
    let mut walls = Vec::new();
    let mut cpus = Vec::new();
    let mut errors = 0usize;
    for _ in 0..trials {
        target.drain();
        let args = vec!["keyboard".to_string(), "type".to_string(), text.clone()];
        let Ok(running) = Running::spawn("wlrctl", &args) else {
            errors += 1;
            continue;
        };
        let started = running.start_ns();
        let mut got = String::new();
        let mut last_ns = 0u64;
        let deadline = Instant::now() + Duration::from_secs(5);
        while got.len() < text.len() && Instant::now() < deadline {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                break;
            };
            match target.rx.recv_timeout(remaining) {
                Ok(Ev::Key { ns, seat, state: 1, text: piece, .. })
                    if seat == "Hyprland" =>
                {
                    got.push_str(&piece);
                    last_ns = ns;
                    if got == text {
                        break;
                    }
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
        let (ok, cpu, wall) = running.reap();
        if ok && got == text && last_ns > 0 {
            vals.push((last_ns as i128 - started as i128) as f64 / 1e6);
            walls.push(wall);
            cpus.push(cpu);
        } else {
            errors += 1;
        }
    }
    report_latency("wlrctl", "text", &vals, &walls, &cpus, errors);
}

fn ydotool_latency(target: &Target, _win: &Win, trials: usize) {
    if !tool_available("ydotool") {
        report_na("ydotool", "move", "not installed");
        report_na("ydotool", "click", "not installed");
        report_na("ydotool", "key", "not installed");
        report_na("ydotool", "text", "not installed");
        return;
    }

    let mut vals = Vec::new();
    let mut walls = Vec::new();
    let mut cpus = Vec::new();
    let mut errors = 0usize;
    for i in 0..trials {
        target.drain();
        let (dx, dy) = if i % 2 == 0 { (40, 20) } else { (-40, -20) };
        let args = vec![
            "mousemove".to_string(),
            "-x".to_string(),
            dx.to_string(),
            "-y".to_string(),
            dy.to_string(),
        ];
        let Ok(running) = Running::spawn("ydotool", &args) else {
            errors += 1;
            continue;
        };
        let started = running.start_ns();
        let ev = target.recv_until(Duration::from_secs(2), |ev| {
            matches!(ev, Ev::Motion { seat, .. } if seat == "Hyprland")
        });
        let (ok, cpu, wall) = running.reap();
        if let (Some(Ev::Motion { ns, .. }), true) = (ev, ok) {
            vals.push((ns as i128 - started as i128) as f64 / 1e6);
            walls.push(wall);
            cpus.push(cpu);
        } else {
            errors += 1;
        }
    }
    report_latency("ydotool", "move", &vals, &walls, &cpus, errors);

    let mut vals = Vec::new();
    let mut walls = Vec::new();
    let mut cpus = Vec::new();
    let mut errors = 0usize;
    for _ in 0..trials {
        target.drain();
        let args = vec!["click".to_string(), "0xC0".to_string()];
        let Ok(running) = Running::spawn("ydotool", &args) else {
            errors += 1;
            continue;
        };
        let started = running.start_ns();
        let ev = target.recv_until(Duration::from_secs(2), |ev| {
            matches!(
                ev,
                Ev::Button { seat, button, state, .. }
                    if seat == "Hyprland" && *button == POINTER_BUTTON_LEFT && *state == 1
            )
        });
        let (ok, cpu, wall) = running.reap();
        if let (Some(Ev::Button { ns, .. }), true) = (ev, ok) {
            vals.push((ns as i128 - started as i128) as f64 / 1e6);
            walls.push(wall);
            cpus.push(cpu);
        } else {
            errors += 1;
        }
    }
    report_latency("ydotool", "click", &vals, &walls, &cpus, errors);

    let mut vals = Vec::new();
    let mut walls = Vec::new();
    let mut cpus = Vec::new();
    let mut errors = 0usize;
    for _ in 0..trials {
        target.drain();
        let args = vec!["key".to_string(), "30:1".to_string(), "30:0".to_string()];
        let Ok(running) = Running::spawn("ydotool", &args) else {
            errors += 1;
            continue;
        };
        let started = running.start_ns();
        let ev = target.recv_until(Duration::from_secs(2), |ev| {
            matches!(ev, Ev::Key { seat, state: 1, text, .. } if seat == "Hyprland" && text == "a")
        });
        let (ok, cpu, wall) = running.reap();
        if let (Some(Ev::Key { ns, .. }), true) = (ev, ok) {
            vals.push((ns as i128 - started as i128) as f64 / 1e6);
            walls.push(wall);
            cpus.push(cpu);
        } else {
            errors += 1;
        }
    }
    report_latency("ydotool", "key", &vals, &walls, &cpus, errors);

    let text = ascii100();
    let mut vals = Vec::new();
    let mut walls = Vec::new();
    let mut cpus = Vec::new();
    let mut errors = 0usize;
    for _ in 0..trials {
        target.drain();
        let args = vec!["type".to_string(), text.clone()];
        let Ok(running) = Running::spawn("ydotool", &args) else {
            errors += 1;
            continue;
        };
        let started = running.start_ns();
        let mut got = String::new();
        let mut last_ns = 0u64;
        let deadline = Instant::now() + Duration::from_secs(10);
        while got.len() < text.len() && Instant::now() < deadline {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                break;
            };
            match target.rx.recv_timeout(remaining) {
                Ok(Ev::Key { ns, seat, state: 1, text: piece, .. })
                    if seat == "Hyprland" =>
                {
                    got.push_str(&piece);
                    last_ns = ns;
                    if got == text {
                        break;
                    }
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
        let (ok, cpu, wall) = running.reap();
        if ok && got == text && last_ns > 0 {
            vals.push((last_ns as i128 - started as i128) as f64 / 1e6);
            walls.push(wall);
            cpus.push(cpu);
        } else {
            errors += 1;
        }
    }
    report_latency("ydotool", "text", &vals, &walls, &cpus, errors);
}

fn dotool_latency(target: &Target, _win: &Win, trials: usize) {
    if !tool_available("dotool") {
        report_na("dotool", "move", "not installed");
        report_na("dotool", "click", "not installed");
        report_na("dotool", "key", "not installed");
        report_na("dotool", "text", "not installed");
        return;
    }

    let mut vals = Vec::new();
    let mut walls = Vec::new();
    let mut cpus = Vec::new();
    let mut errors = 0usize;
    for i in 0..trials {
        target.drain();
        let x = if i % 2 == 0 { 0.45 } else { 0.55 };
        let input = format!("mouseto {x} 0.50\n");
        let Ok(running) = Running::spawn_stdin("dotool", &[], &input) else {
            errors += 1;
            continue;
        };
        let started = running.start_ns();
        let ev = target.recv_until(Duration::from_secs(2), |ev| {
            matches!(ev, Ev::Motion { seat, .. } if seat == "Hyprland")
        });
        let (ok, cpu, wall) = running.reap();
        if let (Some(Ev::Motion { ns, .. }), true) = (ev, ok) {
            vals.push((ns as i128 - started as i128) as f64 / 1e6);
            walls.push(wall);
            cpus.push(cpu);
        } else {
            errors += 1;
        }
    }
    report_latency("dotool", "move", &vals, &walls, &cpus, errors);

    let mut vals = Vec::new();
    let mut walls = Vec::new();
    let mut cpus = Vec::new();
    let mut errors = 0usize;
    for _ in 0..trials {
        target.drain();
        let Ok(running) = Running::spawn_stdin("dotool", &[], "click left\n") else {
            errors += 1;
            continue;
        };
        let started = running.start_ns();
        let ev = target.recv_until(Duration::from_secs(2), |ev| {
            matches!(
                ev,
                Ev::Button { seat, button, state, .. }
                    if seat == "Hyprland" && *button == POINTER_BUTTON_LEFT && *state == 1
            )
        });
        let (ok, cpu, wall) = running.reap();
        if let (Some(Ev::Button { ns, .. }), true) = (ev, ok) {
            vals.push((ns as i128 - started as i128) as f64 / 1e6);
            walls.push(wall);
            cpus.push(cpu);
        } else {
            errors += 1;
        }
    }
    report_latency("dotool", "click", &vals, &walls, &cpus, errors);

    let mut vals = Vec::new();
    let mut walls = Vec::new();
    let mut cpus = Vec::new();
    let mut errors = 0usize;
    for _ in 0..trials {
        target.drain();
        let Ok(running) = Running::spawn_stdin("dotool", &[], "key a\n") else {
            errors += 1;
            continue;
        };
        let started = running.start_ns();
        let ev = target.recv_until(Duration::from_secs(2), |ev| {
            matches!(ev, Ev::Key { seat, state: 1, text, .. } if seat == "Hyprland" && text == "a")
        });
        let (ok, cpu, wall) = running.reap();
        if let (Some(Ev::Key { ns, .. }), true) = (ev, ok) {
            vals.push((ns as i128 - started as i128) as f64 / 1e6);
            walls.push(wall);
            cpus.push(cpu);
        } else {
            errors += 1;
        }
    }
    report_latency("dotool", "key", &vals, &walls, &cpus, errors);

    let text = ascii100();
    let mut vals = Vec::new();
    let mut walls = Vec::new();
    let mut cpus = Vec::new();
    let mut errors = 0usize;
    for _ in 0..trials {
        target.drain();
        let input = format!("type {text}\n");
        let Ok(running) = Running::spawn_stdin("dotool", &[], &input) else {
            errors += 1;
            continue;
        };
        let started = running.start_ns();
        let mut got = String::new();
        let mut last_ns = 0u64;
        let deadline = Instant::now() + Duration::from_secs(15);
        while got.len() < text.len() && Instant::now() < deadline {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                break;
            };
            match target.rx.recv_timeout(remaining) {
                Ok(Ev::Key { ns, seat, state: 1, text: piece, .. })
                    if seat == "Hyprland" =>
                {
                    got.push_str(&piece);
                    last_ns = ns;
                    if got == text {
                        break;
                    }
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
        let (ok, cpu, wall) = running.reap();
        if ok && got == text && last_ns > 0 {
            vals.push((last_ns as i128 - started as i128) as f64 / 1e6);
            walls.push(wall);
            cpus.push(cpu);
        } else {
            errors += 1;
        }
    }
    report_latency("dotool", "text", &vals, &walls, &cpus, errors);
}

fn hypr_shortcut_key(ch: char) -> Option<(String, String)> {
    match ch {
        'a'..='z' => Some((String::new(), ch.to_string())),
        'A'..='Z' => Some(("shift".into(), ch.to_ascii_lowercase().to_string())),
        '0'..='9' => Some((String::new(), ch.to_string())),
        ' ' => Some((String::new(), "space".into())),
        ',' => Some((String::new(), "comma".into())),
        '.' => Some((String::new(), "period".into())),
        '/' => Some((String::new(), "slash".into())),
        '-' => Some((String::new(), "minus".into())),
        '!' => Some(("shift".into(), "1".into())),
        '?' => Some(("shift".into(), "slash".into())),
        _ => None,
    }
}

fn hypr_shortcut_arg(ch: char) -> Option<String> {
    let (mods, key) = hypr_shortcut_key(ch)?;
    Some(format!(
        "hl.dsp.send_shortcut({{mods=\"{mods}\",key=\"{key}\"}})"
    ))
}

fn hyprctl_latency(target: &Target, _win: &Win, trials: usize) {
    if !tool_available("hyprctl") {
        report_na("hyprctl", "move", "not installed");
        report_na("hyprctl", "click", "not installed");
        report_na("hyprctl", "key", "not installed");
        report_na("hyprctl", "text", "not installed");
        return;
    }
    report_na("hyprctl", "click", "no mouse button dispatcher");
    report_na("hyprctl", "move", "warp emits no wl_pointer event");

    let mut vals = Vec::new();
    let mut walls = Vec::new();
    let mut cpus = Vec::new();
    let mut errors = 0usize;
    for _ in 0..trials {
        target.drain();
        let args = vec![
            "dispatch".to_string(),
            "hl.dsp.send_shortcut({mods=\"\",key=\"a\"})".to_string(),
        ];
        let Ok(running) = Running::spawn("hyprctl", &args) else {
            errors += 1;
            continue;
        };
        let started = running.start_ns();
        let ev = target.recv_until(Duration::from_secs(2), |ev| {
            matches!(ev, Ev::Key { seat, state: 1, text, .. } if seat == "Hyprland" && text == "a")
        });
        let (ok, cpu, wall) = running.reap();
        if let (Some(Ev::Key { ns, .. }), true) = (ev, ok) {
            vals.push((ns as i128 - started as i128) as f64 / 1e6);
            walls.push(wall);
            cpus.push(cpu);
        } else {
            errors += 1;
        }
    }
    report_latency("hyprctl", "key", &vals, &walls, &cpus, errors);

    let text = ascii100();
    let mut vals = Vec::new();
    let mut walls = Vec::new();
    let mut cpus = Vec::new();
    let mut errors = 0usize;
    let text_trials = trials.min(20);
    for _ in 0..text_trials {
        target.drain();
        let started = mono_ns();
        let mut got = String::new();
        let mut last_ns = 0u64;
        let mut total_cpu = 0.0;
        let mut total_wall = 0.0;
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut failed = false;
        for ch in text.chars() {
            let Some(dispatch) = hypr_shortcut_arg(ch) else {
                failed = true;
                break;
            };
            let args = vec!["dispatch".to_string(), dispatch];
            let Ok(running) = Running::spawn("hyprctl", &args) else {
                failed = true;
                break;
            };
            let (ok, cpu, wall) = running.reap();
            total_cpu += cpu;
            total_wall += wall;
            if !ok {
                failed = true;
                break;
            }
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                failed = true;
                break;
            };
            let ev = target.recv_until(remaining, |ev| {
                matches!(ev, Ev::Key { seat, state: 1, .. } if seat == "Hyprland")
            });
            match ev {
                Some(Ev::Key { ns, text: piece, .. }) => {
                    got.push_str(&piece);
                    last_ns = ns;
                }
                _ => {
                    failed = true;
                    break;
                }
            }
        }
        if !failed && got == text && last_ns > 0 {
            vals.push((last_ns as i128 - started as i128) as f64 / 1e6);
            walls.push(total_wall);
            cpus.push(total_cpu);
        } else {
            errors += 1;
        }
    }
    report_latency("hyprctl", "text", &vals, &walls, &cpus, errors);
}

fn stage_latency(target: &Target, win: &Win, trials: usize) -> Result<(), String> {
    focus_target();
    ensure_pointer_over_target(target, win);
    if let Ok(mut lupa) = Lupa::connect(1) {
        lupa_latency(target, win, trials, &mut lupa);
    } else {
        report_na("lupa", "move", "connect failed");
    }
    wtype_latency(target, trials);
    wlrctl_latency(target, win, trials);
    hyprctl_latency(target, win, trials);
    if in_sandbox() {
        println!("[latency] ydotool  n/a (uinput in nested sandbox would reach host desktop)");
        println!("[latency] dotool   n/a (not installed; uinput not isolated)");
    } else {
        ydotool_latency(target, win, trials);
        dotool_latency(target, win, trials);
    }
    Ok(())
}

fn move_target_to_monitor(monitor: &str) -> Result<Win, String> {
    focus_target();
    thread::sleep(Duration::from_millis(20));
    let audio = format!("hl.dsp.window.move({{monitor=\"{monitor}\"}})");
    hyprctl(&["dispatch", &audio])?;
    thread::sleep(Duration::from_millis(120));
    wait_stable_win(|_| true, Duration::from_secs(3))
}

fn accuracy_row(expected: (f64, f64), actual: (f64, f64)) -> f64 {
    ((actual.0 - expected.0).powi(2) + (actual.1 - expected.1).powi(2)).sqrt()
}

fn lupa_move_probe(
    target: &Target,
    win: &Win,
    lupa: &mut Lupa,
    local: (f64, f64),
    seat: &str,
    timeout: Duration,
) -> Result<(u64, f64, f64), String> {
    let batch = Batch::new().move_to(Point::new(local.0 as f32, local.1 as f32), Preset::Instant);
    let (_started, _wall, _cpu) = lupa.submit_wait(
        win.address,
        &batch,
        Point::new(local.0 as f32, local.1 as f32),
        timeout,
    )?;
    let ev = target
        .recv_until(timeout, |ev| matches!(ev, Ev::Motion { seat: s, .. } if s == seat))
        .ok_or_else(|| "no motion event".to_string())?;
    match ev {
        Ev::Motion { ns, x, y, .. } => Ok((ns, x, y)),
        _ => Err("unexpected event".into()),
    }
}

fn stage_accuracy(target: &Target, trials: usize) -> Result<(), String> {
    focus_target();
    let mut lupa = Lupa::connect(1).ok();
    let base_monitors = monitors()?;
    let primary = base_monitors
        .iter()
        .find(|m| m.focused)
        .or_else(|| base_monitors.first())
        .ok_or("no monitor")?
        .clone();
    wait_target_window()?;

    type AccConfig<'a> = (&'a str, &'a str, Option<(&'a str, &'a str, &'a str)>);
    let configs: [AccConfig; 4] = [
        ("scale1", "1x 1536x864@60 scale1", None),
        ("scale1.25", "1600x900@60 pos1536x0 scale1.25", Some(("1600x900@60", "1536x0", "1.25"))),
        ("scale1.5", "1536x864@60 pos1536x0 scale1.5", Some(("1536x864@60", "1536x0", "1.5"))),
        ("two-output", "1600x900@60 pos1536x0 scale1.25", Some(("1600x900@60", "1536x0", "1.25"))),
    ];

    let mut headless_name: Option<String> = None;
    for (label, desc, headless) in configs {
        if let Some((mode, pos, scale)) = headless {
            if headless_name.is_none() {
                let before: Vec<String> = monitors()?.into_iter().map(|m| m.name).collect();
                hyprctl(&["output", "create", "headless"])?;
                thread::sleep(Duration::from_millis(200));
                let after = monitors()?;
                let new_name = after
                    .iter()
                    .find(|m| !before.contains(&m.name))
                    .map(|m| m.name.clone())
                    .ok_or("no new headless output")?;
                headless_name = Some(new_name);
            }
            let name = headless_name.clone().unwrap();
            set_monitor(&name, mode, pos, scale)?;
            move_target_to_monitor(&name)?;
        } else {
            let _ = move_target_to_monitor(&primary.name)?;
        }
        let mon_list = monitors()?;
        let mon = mon_list
            .iter()
            .find(|m| m.name == headless_name.clone().unwrap_or_else(|| primary.name.clone()))
            .cloned()
            .unwrap_or_else(|| primary.clone());
        let win = wait_target_window()?;
        let actual_scale = mon.scale;
        let desc_actual = format!("{desc} actual_scale={actual_scale}");
        println!("[accuracy] config={label} {desc_actual} window={}x{} at=({}, {}) monitor={}", win.width, win.height, win.at_x, win.at_y, win.monitor);

        let points = [
            (win.width * 0.20, win.height * 0.20),
            (win.width * 0.50, win.height * 0.50),
            (win.width * 0.80, win.height * 0.35),
            (win.width * 0.35, win.height * 0.75),
            (win.width * 0.65, win.height * 0.65),
            (win.width * 0.25, win.height * 0.55),
        ];

        if let Some(client) = lupa.as_mut() {
            let mut errs = Vec::new();
            let mut failures = 0usize;
            for i in 0..trials {
                let (lx, ly) = points[i % points.len()];
                target.drain();
                match lupa_move_probe(target, &win, client, (lx, ly), "lupa-1", Duration::from_secs(2)) {
                    Ok((_ns, x, y)) => errs.push(accuracy_row((lx, ly), (x, y))),
                    Err(_) => failures += 1,
                }
            }
            if let Some((p50, p99, max)) = summary(&errs) {
                println!("[accuracy] {label:<11} lupa   n={} mean={:.3} p50={:.3} p99={:.3} max={:.3} fail={}", errs.len(), errs.iter().sum::<f64>() / errs.len() as f64, p50, p99, max, failures);
            } else {
                println!("[accuracy] {label:<11} lupa   n=0 fail={failures}");
            }
        }

        if tool_available("wlrctl") {
            let mut errs = Vec::new();
            let mut failures = 0usize;
            for i in 0..trials {
                let (lx, ly) = points[i % points.len()];
                let gx = win.at_x + lx;
                let gy = win.at_y + ly;
                let Ok((cx, cy)) = cursor_pos() else {
                    failures += 1;
                    continue;
                };
                let dx = (gx - cx).round() as i32;
                let dy = (gy - cy).round() as i32;
                target.drain();
                let Ok(running) = Running::spawn(
                    "wlrctl",
                    &[
                        "pointer".into(),
                        "move".into(),
                        dx.to_string(),
                        dy.to_string(),
                    ],
                ) else {
                    failures += 1;
                    continue;
                };
                let (ok, _cpu, _wall) = running.reap();
                let ev = target.recv_until(Duration::from_secs(2), |ev| {
                    matches!(ev, Ev::Motion { seat, .. } if seat == "Hyprland")
                });
                match (ok, ev) {
                    (true, Some(Ev::Motion { x, y, .. })) => {
                        errs.push(accuracy_row((lx, ly), (x, y)));
                    }
                    _ => failures += 1,
                }
                let _ = (dx, dy);
            }
            if let Some((p50, p99, max)) = summary(&errs) {
                println!("[accuracy] {label:<11} wlrctl n={} mean={:.3} p50={:.3} p99={:.3} max={:.3} fail={}", errs.len(), errs.iter().sum::<f64>() / errs.len() as f64, p50, p99, max, failures);
            } else {
                println!("[accuracy] {label:<11} wlrctl n=0 fail={failures}");
            }
        }

        if tool_available("hyprctl") {
            let mut errs = Vec::new();
            let mut event_hits = 0usize;
            for i in 0..trials {
                let (lx, ly) = points[i % points.len()];
                let gx = win.at_x + lx;
                let gy = win.at_y + ly;
                target.drain();
                let code = format!(
                    "hl.dsp.cursor.move({{x={},y={}}})",
                    gx.round() as i32,
                    gy.round() as i32
                );
                let _ = hyprctl(&["dispatch", &code]);
                if let Some(Ev::Motion { .. }) = target.recv_until(Duration::from_millis(80), |ev| {
                    matches!(ev, Ev::Motion { seat, .. } if seat == "Hyprland")
                }) {
                    event_hits += 1;
                }
                if let Ok((cx, cy)) = cursor_pos() {
                    errs.push(accuracy_row((gx, gy), (cx, cy)));
                }
            }
            if let Some((p50, p99, max)) = summary(&errs) {
                println!("[accuracy] {label:<11} hyprctl(cursorpos) n={} mean={:.3} p50={:.3} p99={:.3} max={:.3} wl_pointer_events={}", errs.len(), errs.iter().sum::<f64>() / errs.len() as f64, p50, p99, max, event_hits);
            }
        }
    }

    if let Some(name) = headless_name {
        let primary_name = base_monitors.first().map(|m| m.name.clone()).unwrap_or_default();
        let _ = move_target_to_monitor(&primary_name);
        let _ = hyprctl(&["output", "remove", &name]);
        thread::sleep(Duration::from_millis(200));
    }
    Ok(())
}

fn stage_single_seat(main: &Target, trials: usize) -> Result<(), String> {
    let class = "lupa-bench-single";
    let pointer_holder = if in_sandbox() {
        Some(Running::spawn(
            "yudaemond",
            &["pointer".into(), "wait:300000".into()],
        )?)
    } else {
        None
    };
    thread::sleep(Duration::from_millis(100));
    let single = Target::spawn(class, true)?;
    let _ = wait_stable_window(class, |_| true, Duration::from_secs(5))?;
    let mut lupa = Lupa::connect(10)?;
    let mut target_ok = 0usize;
    let mut pointer_leaves = 0usize;
    let mut keyboard_leaves = 0usize;
    let mut pointer_events = 0usize;
    let mut cursor_moved = 0usize;
    let mut active_changed = 0usize;
    let mut active_before = String::new();
    let mut active_after = String::new();
    for _ in 0..trials {
        focus_target();
        let main_win = wait_stable_win(|_| true, Duration::from_secs(2))?;
        ensure_pointer_over_target(main, &main_win);
        thread::sleep(Duration::from_millis(60));
        main.drain();
        single.drain();
        let win = wait_stable_window(class, |_| true, Duration::from_secs(2))?;
        let before_cursor = cursor_pos()?;
        let before_active = active_window();
        let local = (win.width * 0.5, win.height * 0.5);
        let batch = Batch::new()
            .move_to(Point::new(local.0 as f32, local.1 as f32), Preset::Instant)
            .click(Button::Left);
        let mut got_motion = false;
        let mut got_click = false;
        let pointer_res = lupa.submit_wait(
            win.address,
            &batch,
            Point::new(local.0 as f32, local.1 as f32),
            Duration::from_secs(2),
        );
        if std::env::var_os("LUPA_HB_DEBUG").is_some() {
            eprintln!("debug single pointer res={pointer_res:?} win={win:?}");
        }
        if pointer_res.is_ok()
        {
            let deadline = Instant::now() + Duration::from_millis(300);
            while Instant::now() < deadline && !(got_motion && got_click) {
                let rem = deadline
                    .checked_duration_since(Instant::now())
                    .unwrap_or_else(|| Duration::from_millis(0));
                match single.rx.recv_timeout(rem) {
                    Ok(Ev::Motion { seat, .. }) if seat == "Hyprland" => got_motion = true,
                    Ok(Ev::Button { seat, button, state, .. })
                        if seat == "Hyprland"
                            && button == POINTER_BUTTON_LEFT
                            && state == 1 =>
                    {
                        got_click = true
                    }
                    Ok(other) => {
                        if std::env::var_os("LUPA_HB_DEBUG").is_some() {
                            eprintln!("debug single pointer ev={other:?}");
                        }
                    }
                    Err(_) => break,
                }
            }
        }
        let key_batch = Batch::new().key("a").map_err(key_code_error)?;
        let mut got_key = false;
        let key_res = lupa.submit_wait(
            win.address,
            &key_batch,
            Point::new(local.0 as f32, local.1 as f32),
            Duration::from_secs(2),
        );
        if std::env::var_os("LUPA_HB_DEBUG").is_some() {
            eprintln!("debug single key res={key_res:?}");
        }
        if key_res.is_ok()
        {
            let deadline = Instant::now() + Duration::from_millis(400);
            while Instant::now() < deadline && !got_key {
                let rem = deadline
                    .checked_duration_since(Instant::now())
                    .unwrap_or_else(|| Duration::from_millis(0));
                match single.rx.recv_timeout(rem) {
                    Ok(Ev::Key { seat, state: 1, text, .. })
                        if seat == "Hyprland" && text == "a" =>
                    {
                        got_key = true
                    }
                    Ok(other) => {
                        if std::env::var_os("LUPA_HB_DEBUG").is_some() {
                            eprintln!("debug single key ev={other:?}");
                        }
                    }
                    Err(_) => break,
                }
            }
        }
        let text = "caf\u{e9} \u{1f642}";
        let text_batch = Batch::new().type_text(text);
        let mut got_text = false;
        let text_res = lupa.submit_wait(
            win.address,
            &text_batch,
            Point::new(local.0 as f32, local.1 as f32),
            Duration::from_secs(2),
        );
        if std::env::var_os("LUPA_HB_DEBUG").is_some() {
            eprintln!("debug single text res={text_res:?}");
        }
        if text_res.is_ok() {
            let deadline = Instant::now() + Duration::from_millis(500);
            let mut typed = String::new();
            while Instant::now() < deadline && typed != text {
                let rem = deadline
                    .checked_duration_since(Instant::now())
                    .unwrap_or_else(|| Duration::from_millis(0));
                match single.rx.recv_timeout(rem) {
                    Ok(Ev::Key {
                        seat,
                        state: 1,
                        text: piece,
                        ..
                    }) if seat == "Hyprland" => typed.push_str(&piece),
                    Ok(_) => {}
                    Err(_) => break,
                }
            }
            got_text = typed == text;
            if std::env::var_os("LUPA_HB_DEBUG").is_some() {
                eprintln!("debug single text typed={typed:?}");
            }
        }
        thread::sleep(Duration::from_millis(80));
        let user_events = main.collect();
        if std::env::var_os("LUPA_HB_DEBUG").is_some() {
            eprintln!("debug single got motion={got_motion} click={got_click} key={got_key} user_events={user_events:?}");
        }
        pointer_leaves += user_events
            .iter()
            .filter(|ev| matches!(ev, Ev::PointerLeave { seat } if seat == "Hyprland"))
            .count();
        keyboard_leaves += user_events
            .iter()
            .filter(|ev| matches!(ev, Ev::KeyboardLeave { seat } if seat == "Hyprland"))
            .count();
        pointer_events += user_events
            .iter()
            .filter(|ev| matches!(ev, Ev::Motion { seat, .. } if seat == "Hyprland"))
            .count();
        if got_motion && got_click && got_key && got_text {
            target_ok += 1;
        }
        let after_cursor = cursor_pos()?;
        if (after_cursor.0 - before_cursor.0).abs() > 0.5
            || (after_cursor.1 - before_cursor.1).abs() > 0.5
        {
            cursor_moved += 1;
        }
        let after_active = active_window();
        if before_active != after_active {
            active_changed += 1;
        }
        if let Some((_, c)) = &after_active {
            active_after = c.clone();
        }
        if let Some((_, c)) = &before_active {
            active_before = c.clone();
        }
    }
    if let Some(holder) = pointer_holder {
        holder.stop();
    }
    println!("[single-seat] lupa trials={} target_ok={} user_active={}->{} cursor_moved={} active_changed={} pointer_leaves={} keyboard_leaves={} user_motion_events={}", trials, target_ok, active_before, active_after, cursor_moved, active_changed, pointer_leaves, keyboard_leaves, pointer_events);
    Ok(())
}

fn typing_result(
    tool: &str,
    case: &str,
    expected: &str,
    got: &str,
    trial_count: usize,
    success_count: usize,
    errors: usize,
) {
    let ok = got == expected;
    println!(
        "[typing] {:<8} {:<10} expected={:?} got={:?} ok={} trials={} err={}",
        tool,
        case,
        expected,
        got,
        ok && success_count > 0,
        trial_count,
        errors.max(trial_count.saturating_sub(success_count))
    );
}

fn type_with_lupa(lupa: &mut Lupa, target: &Target, win: &Win, text: &str) -> Result<(String, f64), String> {
    target.drain();
    let batch = Batch::new().type_text(text);
    let (_started, _wall, _cpu) = lupa.submit_wait(
        win.address,
        &batch,
        Point::new(220.0, 160.0),
        Duration::from_secs(5),
    )?;
    let events = drain_for(target, 150);
    let got = collect_typed(&events, "lupa-1");
    Ok((got, 0.0))
}


fn stage_typing(target: &Target, win: &Win, trials: usize) -> Result<(), String> {
    focus_target();
    let mut lupa = Lupa::connect(1).ok();
    let cases: [(&str, &str); 3] = [
        ("ascii", "Hello, world 123"),
        ("unicode", "café 🙂"),
        ("de-layout", "a b c y z / - 1 2"),
    ];
    for (label, text) in cases {
        if label == "de-layout" {
            let _ = lua_repl("hl.config({input={kb_layout=\"de\"}}); return \"ok\"");
            thread::sleep(Duration::from_millis(150));
        }
        if let Some(client) = lupa.as_mut() {
            let mut ok_count = 0usize;
            let mut last_got = String::new();
            let mut errors = 0usize;
            for _ in 0..trials {
                match type_with_lupa(client, target, win, text) {
                    Ok((got, _)) => {
                        last_got = got.clone();
                        if got == text {
                            ok_count += 1;
                        }
                    }
                    Err(_) => {
                        errors += 1;
                        last_got = String::new();
                    }
                }
            }
            typing_result("lupa", label, text, &last_got, trials, ok_count, errors);
        }
        if tool_available("wtype") {
            let mut ok_count = 0usize;
            let mut last_got = String::new();
            let mut errors = 0usize;
            for _ in 0..trials {
                match type_with_cli(
                    target,
                    "Hyprland",
                    "wtype",
                    &[text.to_string()],
                    Duration::from_secs(5),
                ) {
                    Ok(got) => {
                        last_got = got.clone();
                        if got == text {
                            ok_count += 1;
                        }
                    }
                    Err(_) => errors += 1,
                }
            }
            typing_result("wtype", label, text, &last_got, trials, ok_count, errors);
        }
        if tool_available("wlrctl") {
            let mut ok_count = 0usize;
            let mut last_got = String::new();
            let mut errors = 0usize;
            for _ in 0..trials {
                match type_with_cli(
                    target,
                    "Hyprland",
                    "wlrctl",
                    &["keyboard".into(), "type".into(), text.into()],
                    Duration::from_secs(5),
                ) {
                    Ok(got) => {
                        last_got = got.clone();
                        if got == text {
                            ok_count += 1;
                        }
                    }
                    Err(_) => errors += 1,
                }
            }
            typing_result("wlrctl", label, text, &last_got, trials, ok_count, errors);
        }
        if tool_available("hyprctl") {
            let mut ok_count = 0usize;
            let mut last_got = String::new();
            let mut errors = 0usize;
            let hypr_trials = trials;
            for _ in 0..hypr_trials {
                target.drain();
                let mut got = String::new();
                for ch in text.chars() {
                    let Some(dispatch) = hypr_shortcut_arg(ch) else {
                        errors += 1;
                        break;
                    };
                    let Ok(running) = Running::spawn("hyprctl", &["dispatch".into(), dispatch]) else {
                        errors += 1;
                        break;
                    };
                    let (ok, _cpu, _wall) = running.reap();
                    if !ok {
                        errors += 1;
                    }
                    let deadline = Instant::now() + Duration::from_millis(400);
                    let remaining = deadline
                        .checked_duration_since(Instant::now())
                        .unwrap_or_else(|| Duration::from_millis(0));
                    if let Some(Ev::Key { text: piece, .. }) =
                        target.recv_until(remaining, |ev| {
                            matches!(ev, Ev::Key { seat, state: 1, .. } if seat == "Hyprland")
                        })
                    {
                        got.push_str(&piece);
                    }
                }
                last_got = got.clone();
                if got == text {
                    ok_count += 1;
                }
            }
            typing_result("hyprctl", label, text, &last_got, hypr_trials, ok_count, errors);
        }
        if !in_sandbox() && tool_available("ydotool") {
            let mut ok_count = 0usize;
            let mut last_got = String::new();
            let mut errors = 0usize;
            for _ in 0..trials {
                match type_with_cli(
                    target,
                    "Hyprland",
                    "ydotool",
                    &["type".to_string(), text.to_string()],
                    Duration::from_secs(5),
                ) {
                    Ok(got) => {
                        last_got = got.clone();
                        if got == text {
                            ok_count += 1;
                        }
                    }
                    Err(_) => errors += 1,
                }
            }
            typing_result("ydotool", label, text, &last_got, trials, ok_count, errors);
        }
        if !in_sandbox() && tool_available("dotool") {
            let mut ok_count = 0usize;
            let mut last_got = String::new();
            let mut errors = 0usize;
            for _ in 0..trials {
                let input = format!("type {text}\n");
                match type_with_cli_stdin(target, "Hyprland", "dotool", &input) {
                    Ok(got) => {
                        last_got = got.clone();
                        if got == text {
                            ok_count += 1;
                        }
                    }
                    Err(_) => errors += 1,
                }
            }
            typing_result("dotool", label, text, &last_got, trials, ok_count, errors);
        }
        if label == "de-layout" {
            let _ = lua_repl("hl.config({input={kb_layout=\"us\"}}); return \"ok\"");
            thread::sleep(Duration::from_millis(150));
        }
    }

    let chord_expected = "ctrl+a";
    if let Some(client) = lupa.as_mut() {
        let mut ok_count = 0usize;
        let mut last_mods = 0u32;
        for _ in 0..trials {
            target.drain();
            let batch = Batch::new().key(chord_expected).map_err(key_code_error)?;
            let Ok((_started, _wall, _cpu)) = client.submit_wait(
                win.address,
                &batch,
                Point::new(220.0, 160.0),
                Duration::from_secs(2),
            ) else {
                continue;
            };
            let events = drain_for(target, 100);
            for ev in &events {
                if let Ev::Key { seat, state: 1, mods, .. } = ev
                    && seat == "lupa-1"
                    && mods & 2 != 0
                {
                    last_mods = *mods;
                    ok_count += 1;
                    break;
                }
            }
        }
        println!("[typing] lupa     modifiers ctrl+a trials={} ok={} mods_last={}", trials, ok_count, last_mods);
        let unmappable = client.submit_wait(
            win.address,
            &Batch::new().type_text("\0"),
            Point::new(220.0, 160.0),
            Duration::from_secs(2),
        );
        let rejected = matches!(&unmappable, Err(error) if error.contains("error code 7"));
        println!("[typing] lupa     unmappable error=7 ok={rejected}");
    }
    if !in_sandbox() && tool_available("ydotool") {
        let mut ok_count = 0usize;
        let mut last_mods = 0u32;
        for _ in 0..trials {
            target.drain();
            let args: Vec<String> = ["key", "29:1", "30:1", "30:0", "29:0"]
                .iter()
                .map(|arg| (*arg).to_string())
                .collect();
            let Ok(running) = Running::spawn("ydotool", &args) else {
                continue;
            };
            let (ok, _cpu, _wall) = running.reap();
            if !ok {
                continue;
            }
            let events = drain_for(target, 100);
            for ev in &events {
                if let Ev::Key { seat, state: 1, mods, .. } = ev
                    && seat == "Hyprland"
                    && mods & 2 != 0
                {
                    last_mods = *mods;
                    ok_count += 1;
                    break;
                }
            }
        }
        println!("[typing] ydotool  modifiers ctrl+a trials={} ok={} mods_last={}", trials, ok_count, last_mods);
    }
    if !in_sandbox() && tool_available("dotool") {
        let mut ok_count = 0usize;
        let mut last_mods = 0u32;
        for _ in 0..trials {
            target.drain();
            let Ok(running) = Running::spawn_stdin("dotool", &[], "key ctrl+a\n") else {
                continue;
            };
            let (ok, _cpu, _wall) = running.reap();
            if !ok {
                continue;
            }
            let events = drain_for(target, 100);
            for ev in &events {
                if let Ev::Key { seat, state: 1, mods, .. } = ev
                    && seat == "Hyprland"
                    && mods & 2 != 0
                {
                    last_mods = *mods;
                    ok_count += 1;
                    break;
                }
            }
        }
        println!("[typing] dotool   modifiers ctrl+a trials={} ok={} mods_last={}", trials, ok_count, last_mods);
    }
    if tool_available("wtype") {
        let mut ok_count = 0usize;
        let mut last_mods = 0u32;
        for _ in 0..trials {
            target.drain();
            let args: Vec<String> = vec![
                "-M".into(),
                "ctrl".into(),
                "a".into(),
                "-m".into(),
                "ctrl".into(),
            ];
            let Ok(running) = Running::spawn("wtype", &args) else {
                continue;
            };
            let _ = running.reap();
            let events = drain_for(target, 100);
            for ev in &events {
                if let Ev::Key { seat, state: 1, mods, .. } = ev
                    && seat == "Hyprland"
                    && mods & 2 != 0
                {
                    last_mods = *mods;
                    ok_count += 1;
                    break;
                }
            }
        }
        println!("[typing] wtype    modifiers ctrl+a trials={} ok={} mods_last={}", trials, ok_count, last_mods);
    }
    if tool_available("wlrctl") {
        let mut ok_count = 0usize;
        let mut last_mods = 0u32;
        for _ in 0..trials {
            target.drain();
            let args: Vec<String> = vec![
                "keyboard".into(),
                "type".into(),
                "a".into(),
                "ctrl".into(),
            ];
            let Ok(running) = Running::spawn("wlrctl", &args) else {
                continue;
            };
            let (ok, _cpu, _wall) = running.reap();
            if !ok {
                continue;
            }
            let events = drain_for(target, 100);
            for ev in &events {
                if let Ev::Key { seat, state: 1, mods, .. } = ev
                    && seat == "Hyprland"
                    && mods & 2 != 0
                {
                    last_mods = *mods;
                    ok_count += 1;
                    break;
                }
            }
        }
        println!("[typing] wlrctl   modifiers ctrl+a trials={} ok={} mods_last={}", trials, ok_count, last_mods);
    }
    if tool_available("hyprctl") {
        let mut ok_count = 0usize;
        let mut last_mods = 0u32;
        for _ in 0..trials {
            target.drain();
            let args = vec![
                "dispatch".to_string(),
                "hl.dsp.send_shortcut({mods=\"ctrl\",key=\"a\"})".to_string(),
            ];
            let Ok(running) = Running::spawn("hyprctl", &args) else {
                continue;
            };
            let _ = running.reap();
            let events = drain_for(target, 100);
            for ev in &events {
                if let Ev::Key { seat, state: 1, mods, .. } = ev
                    && seat == "Hyprland"
                    && mods & 2 != 0
                {
                    last_mods = *mods;
                    ok_count += 1;
                    break;
                }
            }
        }
        println!("[typing] hyprctl  modifiers ctrl+a trials={} ok={} mods_last={}", trials, ok_count, last_mods);
    }
    Ok(())
}

fn drag_sequence_ok(events: &[Ev], seat: &str, start: (f64, f64), end: (f64, f64)) -> bool {
    let mut down = false;
    let mut moved_while_down = 0usize;
    let mut up = false;
    let mut prev = start;
    let mut last = start;
    for ev in events {
        match ev {
            Ev::Button { seat: s, button, state, .. } if s == seat && *button == POINTER_BUTTON_LEFT => {
                if *state == 1 {
                    down = true;
                } else if *state == 0 && down {
                    up = true;
                    down = false;
                }
            }
            Ev::Motion { seat: s, x, y, .. } if s == seat => {
                if down {
                    if (*x - prev.0).abs() + (*y - prev.1).abs() > 0.01 {
                        moved_while_down += 1;
                    }
                    prev = (*x, *y);
                    last = (*x, *y);
                } else {
                    last = (*x, *y);
                }
            }
            _ => {}
        }
    }
    up && moved_while_down >= 2
        && (last.0 - end.0).abs() < 3.0
        && (last.1 - end.1).abs() < 3.0
}

fn stage_drag_scroll(target: &Target, win: &Win, trials: usize) -> Result<(), String> {
    focus_target();
    let mut lupa = Lupa::connect(1).ok();
    let start = (win.width * 0.25, win.height * 0.35);
    let end = (win.width * 0.65, win.height * 0.65);
    if let Some(client) = lupa.as_mut() {
        let mut ok_count = 0usize;
        for i in 0..trials {
            let offset = (i % 3) as f64 * 12.0;
            let from = (start.0 + offset, start.1 + offset);
            let to = (end.0 + offset, end.1 + offset);
            target.drain();
            let batch = Batch::new().drag(
                Point::new(from.0 as f32, from.1 as f32),
                Point::new(to.0 as f32, to.1 as f32),
                Preset::Balanced,
            );
            let Ok((_started, _wall, _cpu)) = client.submit_wait(
                win.address,
                &batch,
                Point::new(from.0 as f32, from.1 as f32),
                Duration::from_secs(3),
            ) else {
                continue;
            };
            let events = drain_for(target, 120);
            if drag_sequence_ok(&events, "lupa-1", from, to) {
                ok_count += 1;
            }
        }
        println!("[drag] lupa trials={} ok={}", trials, ok_count);

        target.drain();
        let batch = Batch::new().scroll(0.0, 2.36);
        if client
            .submit_wait(
                win.address,
                &batch,
                Point::new(start.0 as f32, start.1 as f32),
                Duration::from_secs(2),
            )
            .is_ok()
        {
            let events = drain_for(target, 120);
            let axes: Vec<(u32, f64)> = events
                .iter()
                .filter_map(|ev| match ev {
                    Ev::Axis { seat, axis, value, .. } if seat == "lupa-1" => Some((*axis, *value)),
                    _ => None,
                })
                .collect();
            let ok = axes.len() == 1 && axes[0].0 == 0 && (axes[0].1 - 2.36).abs() < 0.01;
            println!("[scroll] lupa requested=(dx=0,dy=2.36) got={:?} ok={}", axes, ok);
        }

        target.drain();
        let batch = Batch::new().scroll(1.25, 0.0);
        if client
            .submit_wait(
                win.address,
                &batch,
                Point::new(start.0 as f32, start.1 as f32),
                Duration::from_secs(2),
            )
            .is_ok()
        {
            let events = drain_for(target, 120);
            let axes: Vec<(u32, f64)> = events
                .iter()
                .filter_map(|ev| match ev {
                    Ev::Axis { seat, axis, value, .. } if seat == "lupa-1" => Some((*axis, *value)),
                    _ => None,
                })
                .collect();
            let ok = axes.len() == 1 && axes[0].0 == 1 && (axes[0].1 - 1.25).abs() < 0.01;
            println!("[scroll] lupa requested=(dx=1.25,dy=0) got={:?} ok={}", axes, ok);
        }
    }

    if tool_available("wlrctl") {
        ensure_pointer_over_target(target, win);
        target.drain();
        let running = Running::spawn(
            "wlrctl",
            &["pointer".into(), "scroll".into(), "2".into(), "0".into()],
        )?;
        let (ok, _cpu, _wall) = running.reap();
        let events = drain_for(target, 120);
        let axes: Vec<(u32, f64)> = events
            .iter()
            .filter_map(|ev| match ev {
                Ev::Axis { seat, axis, value, .. } if seat == "Hyprland" => Some((*axis, *value)),
                _ => None,
            })
            .collect();
        println!("[scroll] wlrctl requested=(dy=2,dx=0) exit_ok={} got={:?}", ok, axes);
    }
    println!("[drag] wlrctl/hyprctl/wtype/ydotool: n/a (no hold-and-move API)");
    Ok(())
}

fn stage_multiseat(target: &Target, win: &Win, trials: usize) -> Result<(), String> {
    focus_target();
    let mut lupa1 = Lupa::connect(1).ok();
    let mut lupa2 = Lupa::connect(2).ok();
    let agent_t = (win.width * 0.70, win.height * 0.30);
    let agent2_t = (win.width * 0.30, win.height * 0.70);
    let mut independent = 0usize;
    let mut user_wins = 0usize;
    let mut default_agent_motions = 0usize;
    let path = [
        (win.at_x + 100.0, win.at_y + 100.0),
        (win.at_x + 120.0, win.at_y + 100.0),
        (win.at_x + 140.0, win.at_y + 100.0),
        (win.at_x + 160.0, win.at_y + 100.0),
    ];
    if let (Some(l1), Some(l2)) = (lupa1.as_mut(), lupa2.as_mut()) {
        for _ in 0..trials {
            target.drain();
            let user_args = user_pointer_move_points(&path);
            let user = Running::spawn("yudaemond", &user_args)?;
            let b1 = Batch::new().move_to(
                Point::new(agent_t.0 as f32, agent_t.1 as f32),
                Preset::Instant,
            );
            let b2 = Batch::new().move_to(
                Point::new(agent2_t.0 as f32, agent2_t.1 as f32),
                Preset::Instant,
            );
            let r1 = l1.submit_wait(
                win.address,
                &b1,
                Point::new(agent_t.0 as f32, agent_t.1 as f32),
                Duration::from_secs(2),
            );
            let r2 = l2.submit_wait(
                win.address,
                &b2,
                Point::new(agent2_t.0 as f32, agent2_t.1 as f32),
                Duration::from_secs(2),
            );
            let _ = user.reap();
            if r1.is_err() || r2.is_err() {
                continue;
            }
            let events = drain_for(target, 120);
            let got1 = events.iter().any(|ev| {
                matches!(ev, Ev::Motion { seat, x, y, .. } if seat == "lupa-1" && (*x - agent_t.0).abs() < 1.0 && (*y - agent_t.1).abs() < 1.0)
            });
            let got2 = events.iter().any(|ev| {
                matches!(ev, Ev::Motion { seat, x, y, .. } if seat == "lupa-2" && (*x - agent2_t.0).abs() < 1.0 && (*y - agent2_t.1).abs() < 1.0)
            });
            if got1 && got2 {
                independent += 1;
            }
            if events.iter().any(|ev| {
                matches!(ev, Ev::Motion { seat, x, y, .. } if seat == "Hyprland" && ((*x - agent_t.0).abs() < 1.0 && (*y - agent_t.1).abs() < 1.0 || (*x - agent2_t.0).abs() < 1.0 && (*y - agent2_t.1).abs() < 1.0))
            }) {
                default_agent_motions += 1;
            }
            if let Ok((cx, cy)) = cursor_pos()
                && (cx - (win.at_x + 160.0)).abs() < 2.0
                && (cy - (win.at_y + 100.0)).abs() < 2.0
            {
                user_wins += 1;
            }
        }
        println!(
            "[multiseat] lupa agents=2 trials={} both_agent_events_ok={} user_cursor_at_user_path={} default_seat_agent_motions={}",
            trials, independent, user_wins, default_agent_motions
        );
    }

    if tool_available("wlrctl") {
        let mut tool_landed = 0usize;
        let mut user_cursor_final = 0usize;
        let mut events_total = 0usize;
        for _ in 0..trials {
            target.drain();
            let user_args = user_pointer_move_points(&path);
            let user = Running::spawn("yudaemond", &user_args)?;
            let (cx, cy) = cursor_pos()?;
            let target_global = (win.at_x + agent_t.0, win.at_y + agent_t.1);
            let dx = (target_global.0 - cx).round() as i32;
            let dy = (target_global.1 - cy).round() as i32;
            let tool = Running::spawn(
                "wlrctl",
                &["pointer".into(), "move".into(), dx.to_string(), dy.to_string()],
            )?;
            let _ = tool.reap();
            let _ = user.reap();
            let events = drain_for(target, 120);
            events_total += events.len();
            if events.iter().any(|ev| {
                matches!(ev, Ev::Motion { seat, x, y, .. } if seat == "Hyprland" && (*x - agent_t.0).abs() < 2.0 && (*y - agent_t.1).abs() < 2.0)
            }) {
                tool_landed += 1;
            }
            if let Ok((fx, fy)) = cursor_pos()
                && (fx - (win.at_x + 160.0)).abs() < 2.0
                && (fy - (win.at_y + 100.0)).abs() < 2.0
            {
                user_cursor_final += 1;
            }
        }
        println!(
            "[multiseat] wlrctl trials={} tool_target_seen={} user_cursor_final={} events={} single_shared_cursor",
            trials, tool_landed, user_cursor_final, events_total
        );
    }
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut stage = String::from("all");
    let mut trials = 24usize;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--stage" => {
                i += 1;
                if let Some(value) = args.get(i) {
                    stage = value.clone();
                }
            }
            "--trials" => {
                i += 1;
                if let Some(value) = args.get(i) {
                    trials = value.parse().unwrap_or(24);
                }
            }
            "--help" | "-h" => {
                println!("usage: lupa-hands-bench [--stage latency|accuracy|typing|drag|multiseat|single|wpm|clicks|all] [--trials N]");
                return;
            }
            other => {
                eprintln!("unknown argument {other}");
                std::process::exit(2);
            }
        }
        i += 1;
    }
    if let Err(error) = run(&stage, trials) {
        eprintln!("lupa-hands-bench: {error}");
        std::process::exit(1);
    }
}

fn run_wpm_stage() -> Result<(), String> {
    let results = measure_wpm();
    print_detail_table(&results.detail());
    if let Some(error) = results.error {
        return Err(error);
    }
    Ok(())
}

fn run_clicks_stage() -> Result<(), String> {
    let results = measure_clicks();
    print_detail_table(&results.detail());
    if let Some(error) = results.error {
        return Err(error);
    }
    Ok(())
}

fn run(stage: &str, trials: usize) -> Result<(), String> {
    if in_sandbox() {
        let _ = Command::new("pkill").args(["-x", "quickshell"]).status();
        thread::sleep(Duration::from_millis(200));
    }
    if stage == "wpm" {
        return run_wpm_stage();
    }
    if stage == "clicks" {
        return run_clicks_stage();
    }
    let target = Target::spawn(TARGET_CLASS, false)?;
    let win = wait_target_window()?;
    let all = stage == "all";
    if all || stage == "latency" {
        stage_latency(&target, &win, trials)?;
    }
    if all || stage == "accuracy" {
        stage_accuracy(&target, trials)?;
    }
    if all || stage == "typing" {
        let _win = wait_target_window()?;
        stage_typing(&target, &_win, trials)?;
    }
    if all || stage == "drag" {
        let win = wait_target_window()?;
        stage_drag_scroll(&target, &win, trials)?;
    }
    if all || stage == "multiseat" {
        let win = wait_target_window()?;
        stage_multiseat(&target, &win, trials)?;
    }
    if all || stage == "single" {
        stage_single_seat(&target, trials)?;
    }
    if all {
        drop(target);
        thread::sleep(Duration::from_millis(100));
        run_wpm_stage()?;
        run_clicks_stage()?;
    }
    Ok(())
}
