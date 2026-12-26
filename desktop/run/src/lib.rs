mod calls;
mod hyprland;

use kit::{Picture, Room, Shell, Stage};
use std::{path::{Path, PathBuf}, time::Duration};

const USE: &str = "use: [desktop | sim | shot FILE | call NAME | measure | level | blame] [--size WIDTHxHEIGHT] [--scale N] [--wallpaper FILE] [--open NAME] [--empty]";

#[derive(Debug, PartialEq)]
enum Way { Desktop, Sim, Measure, Level, Blame, Shot(PathBuf), Call(String) }

#[derive(Debug, PartialEq)]
struct Asked { way: Way, size: (f32, f32), scale: f32, wallpaper: Option<PathBuf>, open: Option<String>, empty: bool }

fn read(mut words: impl Iterator<Item = String>) -> Result<Asked, String> {
    let mut asked = Asked { way: if cfg!(target_os = "linux") { Way::Desktop } else { Way::Sim }, size: (1280.0, 800.0), scale: 1.0, wallpaper: None, open: None, empty: false };
    while let Some(word) = words.next() {
        let mut next = || words.next().ok_or_else(|| format!("{word} needs a value\n{USE}"));
        let number = |v: &str| v.parse::<f32>().ok().filter(|n| n.is_finite() && *n > 0.0).ok_or_else(|| format!("{v} is not a size\n{USE}"));
        match word.as_str() {
            "desktop" => asked.way = Way::Desktop,
            "sim" => asked.way = Way::Sim,
            "blame" => asked.way = Way::Blame,
            "measure" => asked.way = Way::Measure,
            "level" => asked.way = Way::Level,
            "call" => asked.way = Way::Call(next()?),
            "shot" => asked.way = Way::Shot(next()?.into()),
            "--size" => { let v = next()?; let (w, h) = v.split_once('x').ok_or_else(|| format!("{v} is not WIDTHxHEIGHT\n{USE}"))?; asked.size = (number(w)?, number(h)?) }
            "--scale" => asked.scale = number(&next()?)?,
            "--wallpaper" => asked.wallpaper = Some(next()?.into()),
            "--open" => asked.open = Some(next()?),
            "--empty" => asked.empty = true,
            _ => return Err(format!("unknown word {word}\n{USE}")),
        }
    }
    Ok(asked)
}

fn room(asked: &Asked) -> Result<Room, String> {
    let mut room = Room::default().size(asked.size.0, asked.size.1);
    if let Some(p) = &asked.wallpaper { room = room.wallpaper(Picture::file(p, (asked.size.0.max(asked.size.1) * asked.scale) as u32)?) }
    Ok(if asked.empty { room.empty() } else { room })
}

fn shot<S: 'static>(shell: Shell<S>, asked: &Asked, to: &Path) -> Result<(), String> {
    let mut stage = headless(shell, room(asked)?, asked.scale);
    let real = std::env::var_os("SHELL_SOURCE").is_some_and(|s| !s.is_empty() && s != "fake");
    stage.wait(Duration::from_millis(if real { 5000 } else { 300 }), |_| false);
    if let Some(name) = &asked.open && !stage.open_named(name) { return Err(format!("no surface is called {name}")) }
    stage.shot().ok_or("there is no graphics driver to draw with")?.save(to)
}

fn ram_mb() -> Option<f64> {
    let text = std::fs::read_to_string("/proc/self/smaps_rollup").ok()?;
    let line = text.lines().find(|l| l.starts_with("Pss:"))?;
    Some(line.split_whitespace().nth(1)?.parse::<f64>().ok()? / 1024.0)
}

fn measure<S: 'static>(shell: Shell<S>, asked: &Asked) -> Result<(), String> {
    source::still();
    let mut stage = headless(shell, room(asked)?, asked.scale);
    stage.wait(Duration::from_millis(300), |_| false);
    let none = "there is no graphics driver to draw with";
    let mut frames = vec![("bars".to_string(), stage.frame_ms().ok_or(none)?)];
    let idle_draws = stage.idle_draws(2.0);
    let ram_mb = ram_mb();
    for name in stage.surfaces() {
        stage.open_named(name);
        frames.push((name.into(), stage.frame_ms().ok_or(none)?));
    }
    println!("{}", source::json!({ "idle_draws": idle_draws, "frames": frames, "ram_mb": ram_mb, "software": stage.software() }));
    Ok(())
}

fn level<S: 'static>(shell: Shell<S>, asked: &Asked) -> Result<(), String> {
    source::still();
    let mut stage = headless(shell, room(asked)?.empty(), asked.scale);
    stage.wait(Duration::from_millis(300), |_| false);
    for a in stage.askew().ok_or("there is no graphics driver to draw with")? { println!("{}", source::json!({ "part": a.part, "what": a.what })) }
    Ok(())
}

#[cfg(feature = "blame")]
#[global_allocator]
static COUNTER: kit::blame::memory::Counter = kit::blame::memory::Counter;

fn blame<S: 'static>(shell: Shell<S>, asked: &Asked) -> Result<(), String> {
    let mut stage = headless(shell, room(asked)?.empty(), asked.scale);
    stage.wait(Duration::from_millis(300), |_| false);
    let costs = stage.blame(Duration::from_secs(3)).ok_or("there is no graphics driver to draw with")?;
    for c in costs { println!("{}", source::json!({ "part": c.part, "build_ms": c.build_ms, "draw_ms": c.draw_ms, "redraws": c.redraws, "ram": c.ram, "grows": c.grows })) }
    Ok(())
}

fn go<S: 'static>(shell: Shell<S>, words: impl Iterator<Item = String>) -> Result<(), String> {
    let asked = read(words)?;
    if let Way::Call(name) = &asked.way { return calls::ask(shell.name(), name) }
    if asked.way != Way::Desktop { source::pretend() }
    if let Some(root) = std::env::var_os("SHELL_FILES") { Picture::copies_in(root.into()) }
    match &asked.way {
        Way::Desktop => {
            let (name, all) = (shell.name(), shell.calls());
            kit::start(shell.when_ready(move |remote| {
                if let Err(why) = calls::serve(name, all.clone(), remote.clone()) { eprintln!("{why}"); std::process::exit(2) }
                hyprland::keys(name, all, remote)
            }), hyprland::focused_screen, cfg!(debug_assertions))
        }
        Way::Call(_) => {}
        Way::Sim => kit::simulate(shell, room(&asked)?),
        Way::Measure => measure(shell, &asked)?,
        Way::Level => level(shell, &asked)?,
        Way::Blame => blame(shell, &asked)?,
        Way::Shot(to) => shot(shell, &asked, to)?,
    }
    Ok(())
}

pub fn start<S: 'static>(shell: Shell<S>) { start_with(shell, std::env::args().skip(1)) }

pub fn start_with<S: 'static>(shell: Shell<S>, words: impl Iterator<Item = String>) { if let Err(why) = go(shell, words) { eprintln!("{why}"); std::process::exit(2) } }

pub fn headless<S: 'static>(shell: Shell<S>, room: Room, scale: f32) -> Stage<S> { source::pretend(); Stage::shell(shell, room, scale) }

pub fn feed<S: 'static, D: source::Parts>(remote: kit::Remote<S>, from: source::Source<D>, live: fn(&mut S) -> &mut source::Live<D>) -> source::Link {
    follow(remote, from, live, |_, _| {})
}

pub fn follow<S: 'static, D: source::Parts>(remote: kit::Remote<S>, from: source::Source<D>, live: fn(&mut S) -> &mut source::Live<D>, then: fn(&mut S, &mut kit::Act)) -> source::Link {
    from.open(move |update| remote.change(move |s, act| { live(s).take(update); then(s, act) }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(words: &str) -> Result<Asked, String> { read(words.split_whitespace().map(Into::into)) }

    #[test]
    fn reads_what_was_asked() {
        let a = said("shot out.png --size 1920x1200 --scale 1.25 --open panel --empty").unwrap();
        assert_eq!(a, Asked { way: Way::Shot("out.png".into()), size: (1920.0, 1200.0), scale: 1.25, wallpaper: None, open: Some("panel".into()), empty: true });
        assert_eq!(said("sim").unwrap().way, Way::Sim);
        assert_eq!(said("call panel").unwrap().way, Way::Call("panel".into()));
        for wrong in ["shot", "call", "--size 10", "--size 0x10", "--scale x", "fly"] { assert!(said(wrong).unwrap_err().contains("use:"), "{wrong}") }
    }
}
