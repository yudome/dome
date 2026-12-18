use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::Instant;

use lupa_omni::{AskOptions, Config, LlamaOmni};
use lupa_stream::{Modality, OmniModel, TokenGroupItem, crop_tokens};

fn parse_wav(path: &Path) -> (u32, Vec<f32>) {
    let data = fs::read(path).unwrap();
    assert_eq!(&data[0..4], b"RIFF");
    let mut pos = 12usize;
    let mut rate = 0u32;
    let mut channels = 0u16;
    let mut bits = 0u16;
    let mut pcm: Vec<f32> = Vec::new();
    while pos + 8 <= data.len() {
        let id = &data[pos..pos + 4];
        let size = u32::from_le_bytes(data[pos + 4..pos + 8].try_into().unwrap()) as usize;
        let body = pos + 8;
        if id == b"fmt " {
            let format = u16::from_le_bytes(data[body..body + 2].try_into().unwrap());
            assert_eq!(format, 1);
            channels = u16::from_le_bytes(data[body + 2..body + 4].try_into().unwrap());
            rate = u32::from_le_bytes(data[body + 4..body + 8].try_into().unwrap());
            bits = u16::from_le_bytes(data[body + 14..body + 16].try_into().unwrap());
        } else if id == b"data" {
            assert_eq!(bits, 16);
            let end = (body + size).min(data.len());
            let ch = channels.max(1) as usize;
            for frame in data[body..end].chunks_exact(2 * ch) {
                let mut sum = 0.0f32;
                for c in 0..ch {
                    let s = i16::from_le_bytes([frame[2 * c], frame[2 * c + 1]]);
                    sum += s as f32 / 32768.0;
                }
                pcm.push(sum / ch as f32);
            }
        }
        pos = body + size + (size & 1);
    }
    (rate, pcm)
}

fn resample(samples: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to {
        return samples.to_vec();
    }
    let n_out = (samples.len() as u64 * to as u64 / from as u64) as usize;
    let ratio = from as f64 / to as f64;
    let mut out = Vec::with_capacity(n_out);
    for i in 0..n_out {
        let pos = i as f64 * ratio;
        let idx = pos.floor() as usize;
        let frac = (pos - idx as f64) as f32;
        let a = samples.get(idx).copied().unwrap_or(0.0);
        let b = samples.get(idx + 1).copied().unwrap_or(a);
        out.push(a + (b - a) * frac);
    }
    out
}

fn render_crop(dir: &Path) -> (Vec<u8>, u32, u32) {
    let script = dir.join("crop.py");
    let out = dir.join("crop.raw");
    let py = r#"import sys
from PIL import Image, ImageDraw, ImageFont
img = Image.new("RGBA", (196, 196), (242, 244, 248, 255))
d = ImageDraw.Draw(img)
try:
    font = ImageFont.truetype("/usr/share/fonts/TTF/DejaVuSans-Bold.ttf", 16)
except Exception:
    font = ImageFont.load_default()
d.rectangle([0, 0, 195, 34], fill=(225, 230, 240, 255))
d.text((10, 8), "Notes - Project Phoenix", fill=(20, 20, 20, 255), font=font)
d.line([10, 52, 186, 52], fill=(180, 185, 195, 255), width=2)
d.text((12, 64), "Draft saved to cloud.", fill=(60, 60, 60, 255), font=font)
d.text((12, 94), "Review figures before noon.", fill=(60, 60, 60, 255), font=font)
d.rounded_rectangle([112, 144, 184, 180], radius=6, fill=(30, 100, 220, 255))
d.text((129, 154), "Save", fill=(255, 255, 255, 255), font=font)
open(sys.argv[1], "wb").write(img.tobytes())
"#;
    fs::write(&script, py).unwrap();
    let status = Command::new("python3")
        .arg(&script)
        .arg(&out)
        .status()
        .unwrap();
    assert!(status.success());
    let rgba = fs::read(&out).unwrap();
    (rgba, 196, 196)
}

#[test]
#[ignore]
fn gemma4_e2b_audio_and_crop_question_cpu() {
    let dir = std::env::temp_dir().join(format!("lupa-omni-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let phrases = [
        "Tick zero. Opening the notes document.",
        "Tick one. The document is titled Project Phoenix.",
        "Tick two. I see a save button on the screen.",
        "Tick three. The meeting is on Thursday at three.",
        "Tick four. Remember to review the figures before noon.",
    ];
    let config = Config {
        n_gpu_layers: 0,
        n_ctx: 2048,
        threads: 4,
        max_new_tokens: 24,
        ..Default::default()
    };
    let mut omni = LlamaOmni::new(config).expect("load llama/mtmd");
    let (rgba, w, h) = render_crop(&dir);
    let img_t = 2_200_000_000u64;
    for (i, phrase) in phrases.iter().enumerate() {
        let wav = dir.join(format!("t{i}.wav"));
        let status = Command::new("espeak-ng")
            .args(["-w", wav.to_str().unwrap(), "-s", "150", phrase])
            .status()
            .expect("espeak-ng");
        assert!(status.success());
        let (rate, pcm) = parse_wav(&wav);
        let mut pcm = resample(&pcm, rate, 16000);
        pcm.resize(16000, 0.0);
        pcm.truncate(16000);
        let t_ns = i as u64 * 1_000_000_000;
        omni.push_audio(t_ns, &pcm, 16000).unwrap();
        let mut items = vec![TokenGroupItem {
            t_ns,
            modality: Modality::Audio,
            tokens: 25,
        }];
        if i == 2 {
            omni.push_image(img_t, &rgba, w, h).unwrap();
            items.push(TokenGroupItem {
                t_ns: img_t,
                modality: Modality::Vision,
                tokens: crop_tokens(w as u16, h as u16),
            });
        }
        let t0 = Instant::now();
        omni.prefill(&items);
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        let errs = omni.take_errors();
        assert!(errs.is_empty(), "prefill errors: {errs:?}");
        println!("tick {i} latency: {ms:.1} ms");
    }
    let q0 = Instant::now();
    let answer = omni.ask("where is the Save button?").expect("ask");
    let qms = q0.elapsed().as_secs_f64() * 1000.0;
    let errs = omni.take_errors();
    assert!(errs.is_empty(), "errors: {errs:?}");
    println!("ask latency: {qms:.1} ms");
    println!("answer: {answer}");
    assert!(!answer.trim().is_empty(), "empty answer");
    let low = answer.to_lowercase();
    assert!(
        low.contains("save")
            && (low.contains("right") || low.contains("bottom") || low.contains("corner")),
        "unexpected answer: {answer}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
#[ignore]
fn gemma4_e2b_grammar_click_or_done_cpu() {
    let grammar = r#"root ::= "click #" [0-9]+ | "done""#;
    let config = Config {
        n_gpu_layers: 0,
        n_ctx: 512,
        threads: 4,
        max_new_tokens: 8,
        ..Default::default()
    };
    let omni = LlamaOmni::new(config).expect("load llama/mtmd");
    let answer = omni
        .ask_with(
            "Reply in the required format: click #<number> for the Save button #3, or done if no click is needed. Which one?",
            AskOptions {
                grammar: Some(grammar.to_string()),
                max_new: 8,
                lora_scale: 0.0,
                grounding: false,
            },
        )
        .expect("ask");
    let errs = omni.take_errors();
    assert!(errs.is_empty(), "errors: {errs:?}");
    println!("grammar answer: {answer}");
    let valid = answer == "done"
        || answer
            .strip_prefix("click #")
            .is_some_and(|number| !number.is_empty() && number.chars().all(|c| c.is_ascii_digit()));
    assert!(valid, "invalid grammar answer: {answer:?}");
}

#[test]
#[ignore]
fn gemma4_e2b_action_grammar_set_grammar() {
    let config = Config {
        n_gpu_layers: 0,
        n_ctx: 512,
        threads: 4,
        max_new_tokens: 8,
        ..Default::default()
    };
    let omni = LlamaOmni::new(config).expect("load llama/mtmd");
    let grammar = lupa_mind::action_grammar();
    let result = omni.set_grammar(Some(grammar.as_str()));
    println!("set_grammar action_grammar result: {result:?}");
    assert!(result.is_ok(), "action grammar must parse: {result:?}");
    let cleared = omni.set_grammar(None);
    println!("set_grammar None result: {cleared:?}");
    assert!(cleared.is_ok());
    let errs = omni.take_errors();
    assert!(errs.is_empty(), "errors: {errs:?}");
}
