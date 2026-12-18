use std::time::Instant;

use lupa_omni::{Config, LlamaOmni};
use lupa_stream::{KvPolicy, Modality, OmniModel, TokenGroupItem};

fn gpu_free() -> bool {
    let Ok(output) = std::process::Command::new("nvidia-smi")
        .args(["--query-compute-apps=pid", "--format=csv,noheader"])
        .output()
    else {
        return false;
    };
    output.status.success() && output.stdout.iter().all(|b| b.is_ascii_whitespace())
}

fn estimate_tokens(text: &str) -> u32 {
    (text.chars().count().div_ceil(4)).max(1) as u32
}

fn voice_line(t: u64, total_ticks: u64) -> Option<&'static str> {
    if t == total_ticks.saturating_sub(30) {
        return Some("user: Save complete.");
    }
    if t == total_ticks.saturating_sub(25) {
        return Some("lupa: The document is saved.");
    }
    match t {
        5 => Some("user: Project Phoenix."),
        15 => Some("user: Meeting Thursday."),
        20 => Some("lupa: I will remember the meeting."),
        40 => Some("user: Report due Friday."),
        75 => Some("user: Review before noon."),
        80 => Some("lupa: I will review the figures."),
        105 => Some("user: Design approved."),
        120 => Some("user: Lunch at noon."),
        138 => Some("user: Printer is fixed."),
        150 => Some("user: Batteries tomorrow."),
        168 => Some("user: Press Save."),
        _ => None,
    }
}

fn screen_state(
    t: u64,
    total_ticks: u64,
) -> (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
) {
    let dialog_start = total_ticks.saturating_sub(15);
    if t < 30 {
        ("Project Phoenix", "(150,168)", "none", "none", "none")
    } else if t < 90 {
        (
            "Project Phoenix",
            "(150,168)",
            "Low disk space",
            "none",
            if t == 30 {
                "banner Low disk space appeared"
            } else {
                "none"
            },
        )
    } else if t < 180 {
        (
            "Project Aurora",
            "(8,8)",
            "Synced",
            "none",
            if t == 90 {
                "title changed from Project Phoenix to Project Aurora; banner Synced"
            } else {
                "none"
            },
        )
    } else if t < dialog_start {
        ("Project Aurora", "(150,8)", "none", "none", "none")
    } else {
        (
            "Project Aurora",
            "(150,8)",
            "none",
            "Save complete",
            if t == dialog_start {
                "dialog Save complete appeared"
            } else {
                "none"
            },
        )
    }
}

fn check_answer(low: &str, any: &[&str]) -> bool {
    any.iter().any(|needle| low.contains(needle))
}

#[test]
#[ignore]
fn long_session_20min_compaction_and_older_voice() {
    let ctx: u32 = std::env::var("LUPA_LONG_CTX")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(12288);
    let retain_s: u64 = std::env::var("LUPA_LONG_RETAIN_S")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(60);
    let config = Config {
        n_gpu_layers: if gpu_free() { 999 } else { 0 },
        n_ctx: ctx,
        compact_retain_ns: retain_s * 1_000_000_000,
        threads: 4,
        max_new_tokens: 64,
        ..Config::default()
    };
    println!(
        "config ngl={} ctx={} summary_max_tokens={} soft={} hard={} quiet_s={} retain_s={}",
        config.n_gpu_layers,
        config.n_ctx,
        config.summary_max_tokens,
        config.compact_soft_fraction,
        config.compact_hard_fraction,
        config.compact_quiet_ns / 1_000_000_000,
        config.compact_retain_ns / 1_000_000_000
    );
    let total_ticks: u64 = std::env::var("LUPA_LONG_TICKS")
        .ok()
        .and_then(|s| s.parse().ok())
        .filter(|&n| n >= 200)
        .unwrap_or(1200);
    println!("total_ticks={total_ticks}");
    let mut omni = LlamaOmni::new(config.clone()).expect("load omni");
    let policy = KvPolicy::default();
    let mut max_pos = 0i32;
    let mut ticks_ms = 0.0f64;
    let mut ask_during_compaction_ms: Option<f64> = None;
    let ticks_start = Instant::now();
    for t in 0..total_ticks {
        let t_ns = t * 1_000_000_000;
        let (title, save_btn, banner, dialog, changed) = screen_state(t, total_ticks);
        let mut digest = format!("t{t} {title} save_btn@{save_btn}");
        if banner != "none" {
            digest.push_str(&format!(" banner {banner}"));
        }
        if dialog != "none" {
            digest.push_str(&format!(" dialog {dialog}"));
        }
        if changed != "none" {
            digest.push_str(&format!(" changed {changed}"));
        }
        let mut items = Vec::new();
        omni.push_text(t_ns, &digest).unwrap();
        items.push(TokenGroupItem {
            t_ns,
            modality: Modality::Text,
            tokens: estimate_tokens(&digest),
        });
        if let Some(line) = voice_line(t, total_ticks) {
            omni.push_text(t_ns, line).unwrap();
            items.push(TokenGroupItem {
                t_ns,
                modality: Modality::Text,
                tokens: estimate_tokens(line),
            });
        }
        let t0 = Instant::now();
        omni.prefill(&items);
        omni.evict(&policy);
        ticks_ms += t0.elapsed().as_secs_f64() * 1000.0;
        let errs = omni.take_errors();
        assert!(errs.is_empty(), "tick {t} errors: {errs:?}");
        let stats = omni.stats().expect("stats");
        max_pos = max_pos.max(stats.n_past);
        assert!(
            stats.n_past < stats.n_ctx as i32,
            "position overflow tick {t}: {} >= {}",
            stats.n_past,
            stats.n_ctx
        );
        if stats.compacting && ask_during_compaction_ms.is_none() {
            let q0 = Instant::now();
            let answer = omni
                .ask_max("What is the document title right now?", 16)
                .expect("ask during compaction");
            let ms = q0.elapsed().as_secs_f64() * 1000.0;
            ask_during_compaction_ms = Some(ms);
            println!("ask during compaction at tick {t}: {ms:.1} ms => {answer}");
        }
        if t % 200 == 199 {
            println!(
                "tick {t}: n_past={} summary_chars={} history={} avg_tick_ms={:.2}",
                stats.n_past,
                stats.summary_chars,
                stats.history_items,
                ticks_ms / (t + 1) as f64
            );
        }
    }
    let stats = omni.stats().expect("final stats");
    let compactions = omni.take_compactions();
    println!(
        "simulated {:.1} min done in {:.2}s wall, avg tick {:.2} ms, max_pos={} final_pos={} n_ctx={} compactions={}",
        total_ticks as f64 / 60.0,
        ticks_start.elapsed().as_secs_f64(),
        ticks_ms / total_ticks as f64,
        max_pos,
        stats.n_past,
        stats.n_ctx,
        compactions.len()
    );
    for (i, c) in compactions.iter().enumerate() {
        println!(
            "compaction {i}: at t={:.0}s pos {}->{} retained_items={} summary_chars={} work_ms={:.2} slices={}",
            c.at_ns as f64 / 1e9,
            c.position_before,
            c.position_after,
            c.retained_items,
            c.summary_chars,
            c.elapsed_ms,
            c.slices
        );
    }
    let mid = ask_during_compaction_ms.expect("ask issued during compaction");
    println!("ask_during_compaction_ms={mid:.1}");
    if config.n_gpu_layers != 0 {
        assert!(
            mid < 1000.0,
            "ask during compaction exceeded 1s timeout: {mid:.1} ms"
        );
    }
    assert!(!compactions.is_empty(), "expected at least one compaction");
    assert!(
        max_pos < stats.n_ctx as i32,
        "position neared/exceeded n_ctx"
    );
    assert!(stats.n_past < stats.n_ctx as i32);
    assert!(
        compactions
            .iter()
            .all(|c| c.position_after < c.position_before),
        "compaction did not reduce positions"
    );
    if let Some(summary) = omni.latest_summary().expect("latest summary") {
        println!("latest summary:\n{summary}");
    }

    let cases: [(&str, &[&str]); 14] = [
        (
            "What is the document title at the end of the session?",
            &["aurora"],
        ),
        (
            "Where is the Save button at the end of the session?",
            &["150", "right", "bottom"],
        ),
        (
            "What dialog is on the screen at the end?",
            &["save complete"],
        ),
        (
            "What did the voice say 30 seconds before the end?",
            &["save complete"],
        ),
        (
            "What did the voice say around t=168?",
            &["press save", "save"],
        ),
        ("What did the voice say around t=138?", &["printer"]),
        ("What did the voice say around t=120?", &["lunch", "noon"]),
        (
            "What did the voice say at the very beginning, around t=5?",
            &["phoenix"],
        ),
        (
            "According to the voice around t=15, when is the meeting?",
            &["thursday"],
        ),
        (
            "According to the voice around t=40, when is the budget report due?",
            &["friday"],
        ),
        ("What happened on the screen around t=30?", &["disk"]),
        ("What happened to the document title at t=90?", &["aurora"]),
        ("What did the voice say around t=75?", &["review", "noon"]),
        (
            "What did the voice say around t=105?",
            &["design", "approved"],
        ),
    ];
    let older_voice = [7usize, 8, 9, 12, 13];
    let mut passed = 0usize;
    let mut older_passed = 0usize;
    for (i, (q, any)) in cases.iter().enumerate() {
        let q0 = Instant::now();
        let answer = omni.ask_max(q, 64).expect("ask");
        let ms = q0.elapsed().as_secs_f64() * 1000.0;
        let errs = omni.take_errors();
        assert!(errs.is_empty(), "ask {i} errors: {errs:?}");
        let low = answer.to_lowercase();
        let ok = check_answer(&low, any);
        if ok {
            passed += 1;
        }
        let is_older = older_voice.contains(&i);
        if is_older && ok {
            older_passed += 1;
        }
        println!(
            "q{i}{}: {q} => {answer} [{ok} {ms:.0} ms]",
            if is_older { " older-voice" } else { "" }
        );
    }
    println!(
        "questions passed {}/14, older-voice {}/5, max_pos {}/{}",
        passed, older_passed, max_pos, stats.n_ctx
    );
    assert_eq!(older_passed, 5, "older-voice questions failed");
    assert_eq!(passed, 14, "not all timeline questions correct");
}
