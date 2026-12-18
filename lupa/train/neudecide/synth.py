import json
import random
import sys
from pathlib import Path

import numpy as np
import soundfile as sf
import soxr
from piper_tts import PiperVoice

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
import paths

ROOT = paths.train() / "neudecide"
PIPER = paths.train() / "piper/en"
NOISE_DIR = paths.eval() / "noise"
SR = 16000
SEED = 20261216

LABELS = ["Save", "Cancel", "Close", "Settings", "Open", "File", "Edit", "View", "Send", "Back", "Next", "Help"]
APPS = ["browser", "terminal", "files", "editor", "chat", "music", "settings", "mail"]
CHORDS = ["ctrl+c", "ctrl+v", "ctrl+s", "ctrl+z", "ctrl+a", "alt+tab", "super", "enter", "escape", "ctrl+w"]


def commands():
    out = []
    for l in LABELS:
        for tpl in ["click {}", "press the {} button", "tap {}", "hit the {} button", "select {}"]:
            out.append((tpl.format(l.lower()), "click", {"target": l}))
    for a in APPS:
        for tpl in ["open {}", "launch {}", "start the {} app", "run {}", "open the {} application"]:
            out.append((tpl.format(a), "open_app", {"name": a}))
    for a in APPS:
        for tpl in ["switch to {}", "go to the {} window", "focus {}", "switch to the {} window"]:
            out.append((tpl.format(a), "switch_window", {"name": a}))
    for text in ["change to the browser window", "focus the terminal window", "go to the music window"]:
        app = "browser" if "browser" in text else "terminal" if "terminal" in text else "music"
        out.append((text, "switch_window", {"name": app}))
    scrolls = [
        ("scroll down a little", "down", "small"),
        ("scroll down slightly", "down", "small"),
        ("scroll down a bit", "down", "small"),
        ("scroll down a small amount", "down", "small"),
        ("scroll down a lot", "down", "large"),
        ("scroll down a large amount", "down", "large"),
        ("scroll down a long way", "down", "large"),
        ("scroll all the way down", "down", "large"),
        ("scroll up a little", "up", "small"),
        ("scroll up slightly", "up", "small"),
        ("scroll up a bit", "up", "small"),
        ("scroll up a small amount", "up", "small"),
        ("scroll up a lot", "up", "large"),
        ("scroll up a large amount", "up", "large"),
        ("scroll up a long way", "up", "large"),
        ("scroll all the way up", "up", "large"),
        ("scroll the page down a little", "down", "small"),
        ("scroll the page down a lot", "down", "large"),
        ("scroll the page up slightly", "up", "small"),
        ("scroll the page up a lot", "up", "large"),
        ("scroll the view down a bit", "down", "small"),
        ("scroll the view up a bit", "up", "small"),
        ("scroll the page down a large amount", "down", "large"),
        ("scroll the page up a small amount", "up", "small"),
        ("scroll the page down a long way", "down", "large"),
        ("scroll the page up a long way", "up", "large"),
        ("scroll the view down a lot", "down", "large"),
        ("scroll the view up slightly", "up", "small"),
        ("scroll the view down slightly", "down", "small"),
        ("scroll the view up a lot", "up", "large"),
    ]
    for text, d, amt in scrolls:
        out.append((text, "scroll", {"direction": d, "amount": amt}))
    for chord in CHORDS:
        if chord.startswith("ctrl+"):
            k = chord[-1]
            texts = [f"press control {k}", f"hit ctrl {k}", f"press the control {k} keys"]
        elif chord == "alt+tab":
            texts = ["press alt tab", "hit alt tab", "press the alt tab keys"]
        elif chord == "super":
            texts = ["press super", "press the super key", "hit the super key"]
        elif chord == "enter":
            texts = ["press enter", "hit enter", "press the enter key"]
        else:
            texts = ["press escape", "hit escape", "press the escape key"]
        for t in texts:
            out.append((t, "press_key", {"chord": chord}))
    for text, chord in [
        ("press control c to copy", "ctrl+c"),
        ("press control v to paste", "ctrl+v"),
        ("press control s to save", "ctrl+s"),
        ("press control z to undo", "ctrl+z"),
        ("press control a to select all", "ctrl+a"),
    ]:
        out.append((text, "press_key", {"chord": chord}))
    texts = [
        "hello world",
        "thank you",
        "good morning",
        "see you soon",
        "lupa is ready",
        "test one two three",
        "open the pod bay doors",
        "the quick brown fox",
        "coffee at nine",
        "meet me at noon",
        "project status update",
        "send the report",
        "buy milk and eggs",
        "call mom tomorrow",
        "check the weather",
        "my name is alex",
        "password reset",
        "meeting notes",
        "follow up friday",
        "address line two",
        "order number seven",
        "hello again",
        "let us begin",
        "almost done",
        "good night",
    ]
    for t in texts:
        out.append((f"type {t}", "type_text", {"text": t}))
    for t in [
        "stop",
        "stop now",
        "stop everything",
        "stop all agents",
        "stop the agent",
        "please stop",
        "halt",
        "halt now",
        "abort",
        "abort the action",
        "stop the task",
        "stop what you are doing",
        "stop what you're doing",
        "cease",
        "quit",
        "cancel the task",
        "stop immediately",
        "stop right now",
        "abort everything",
        "stop the operation",
    ]:
        out.append((t, "stop", {}))
    for t in [
        "yes",
        "yeah",
        "yes please",
        "yes go ahead",
        "confirm",
        "confirmed",
        "yes do it",
        "affirmative",
        "sure",
        "go ahead",
        "okay",
        "do it",
        "yes proceed",
    ]:
        out.append((t, "confirm", {"answer": "yes"}))
    for t in [
        "no",
        "nope",
        "no thanks",
        "no thank you",
        "do not do it",
        "don't do it",
        "negative",
        "no i do not",
        "do not proceed",
        "no way",
        "deny",
        "decline",
    ]:
        out.append((t, "confirm", {"answer": "no"}))
    for t in [
        "go back",
        "back",
        "go back one page",
        "navigate back",
        "go back to the previous page",
        "return",
        "previous page",
        "take me back",
        "go to the previous page",
        "back one page",
        "go back a page",
        "navigate to the previous page",
        "return to the previous page",
        "back to the previous page",
        "go backwards",
        "step back",
        "move back one page",
        "go back now",
        "take me to the previous page",
        "return now",
        "back please",
        "go back please",
        "navigate back one step",
        "go back a step",
        "previous view",
        "return to the last page",
        "go back to the last page",
        "back to the last page",
        "go to the last page",
        "take me back one page",
    ]:
        out.append((t, "go_back", {}))
    assert len(out) == 300, len(out)
    return out


NEG_SPEECH = [
    "the weather looks nice today",
    "I think we should grab lunch after this meeting",
    "did you see the game last night",
    "my phone battery is almost dead",
    "remember to stop at the grocery store on your way home",
    "the report is due next friday",
    "she told me the back door was left open",
    "let me check my calendar for tomorrow",
    "that movie was way longer than I expected",
    "can you believe how cold it got this morning",
    "we need to buy milk and eggs",
    "the train was late again today",
    "I left my keys on the kitchen counter",
    "what time does the pharmacy close",
    "he is working from home this week",
    "the coffee machine is broken again",
    "our neighbor adopted a puppy last weekend",
    "I have not finished reading that book yet",
    "they are painting the hallway tomorrow",
    "the internet has been slow all afternoon",
    "I asked him to stop by the post office",
    "the open sign was still on after closing",
    "my printer keeps jamming on the last page",
    "we watched the sunset from the balcony",
    "nobody remembered to water the plants",
]


def resample(x, sr):
    return x.astype(np.float32) if sr == SR else soxr.resample(x.astype(np.float32), sr, SR)


def rms(x):
    return float(np.sqrt(np.mean(np.square(x)) + 1e-12))


def peak_norm(x, ceiling=0.98):
    p = float(np.max(np.abs(x)))
    return x * (ceiling / p) if p > ceiling else x


def build_voices():
    specs = [
        ("libritts", PIPER / "en_US/libritts_r/medium/en_US-libritts_r-medium.onnx", ["3922", "8699", "4535", "6701", "3638"]),
        ("vctk", PIPER / "en_GB/vctk/medium/en_GB-vctk-medium.onnx", ["p239", "p236", "p264", "p250"]),
        ("lessac", PIPER / "en_US/lessac/medium/en_US-lessac-medium.onnx", [None]),
        ("amy", PIPER / "en_US/amy/medium/en_US-amy-medium.onnx", [None]),
        ("alba", PIPER / "en_GB/alba/medium/en_GB-alba-medium.onnx", [None]),
        ("north", PIPER / "en_GB/northern_english_male/medium/en_GB-northern_english_male-medium.onnx", [None]),
    ]
    cache = {}
    voices = []
    for tag, path, speakers in specs:
        if tag in ("libritts", "vctk"):
            cfg = json.loads(Path(str(path) + ".json").read_text())
            smap = cfg.get("speaker_id_map", {})
            speakers = [str(smap.get(s, i)) if s in smap else str(i) for i, s in enumerate(speakers)]
        cache[tag] = PiperVoice.load(path)
        for spk in speakers:
            voices.append((f"{tag}:{spk or 'default'}", cache[tag], spk))
    return voices


def synth_one(voice, spk, text, length_scale):
    from piper_tts.config import SynthesisConfig

    cfg = SynthesisConfig(speaker_id=int(spk) if spk is not None else None, length_scale=length_scale)
    chunks = list(voice.synthesize(text, syn_config=cfg))
    pcm = np.concatenate([c.audio_int16_array for c in chunks]).astype(np.float32) / 32768.0
    sr = chunks[0].sample_rate
    return resample(pcm, sr)


def main():
    rng = random.Random(SEED)
    out_dir = ROOT / "audio"
    out_dir.mkdir(parents=True, exist_ok=True)
    voices = build_voices()
    print("voices", len(voices), [v[0] for v in voices], flush=True)
    noise_files = sorted(NOISE_DIR.glob("*.wav"))
    noise_beds = []
    for nf in noise_files:
        x, sr = sf.read(nf, dtype="float32")
        if x.ndim == 2:
            x = x.mean(axis=1)
        noise_beds.append(resample(x, sr))
    items = []
    cmds = commands()
    for i, (text, tool, args) in enumerate(cmds):
        vid, voice, spk = voices[i % len(voices)]
        wav = synth_one(voice, spk, text, 0.92 + 0.16 * rng.random())
        wav = peak_norm(wav, 0.7)
        cid = f"cmd{i:03d}"
        items.append({
            "id": cid,
            "kind": "command",
            "text": text,
            "voice": vid,
            "expected": {"name": tool, "arguments": args},
            "clean": wav,
        })
        if (i + 1) % 50 == 0:
            print("synth commands", i + 1, flush=True)
    for j, text in enumerate(NEG_SPEECH):
        vid, voice, spk = voices[(j * 5 + 3) % len(voices)]
        wav = synth_one(voice, spk, text, 0.9 + 0.2 * rng.random())
        wav = peak_norm(wav, 0.7)
        items.append({
            "id": f"negspeech{j:02d}",
            "kind": "neg_speech",
            "text": text,
            "voice": vid,
            "expected": None,
            "clean": wav,
        })
    speech_rms = np.array([rms(it["clean"]) for it in items if it["kind"] == "command"])
    s_ref = float(np.median(speech_rms))
    print("speech rms median", round(s_ref, 5), "voices", len(set(it["voice"] for it in items)), flush=True)
    manifest = []
    for it in items:
        clean = it.pop("clean")
        sf.write(out_dir / f"{it['id']}_clean.wav", clean, SR, subtype="PCM_16")
        for snr_db in (20, 10):
            bed = noise_beds[rng.randrange(len(noise_beds))]
            n = len(clean)
            start = rng.randrange(max(1, len(bed) - n)) if len(bed) > n else 0
            if len(bed) < n:
                reps = int(np.ceil(n / len(bed)))
                noise = np.tile(bed, reps)[:n]
            else:
                noise = bed[start : start + n]
            noise = noise - noise.mean()
            nr = rms(noise)
            target = rms(clean) / (10.0 ** (snr_db / 20.0))
            mixed = clean + noise * (target / nr)
            mixed = peak_norm(mixed, 0.98)
            sf.write(out_dir / f"{it['id']}_snr{snr_db}.wav", mixed, SR, subtype="PCM_16")
        it["files"] = {
            "clean": f"audio/{it['id']}_clean.wav",
            "snr20": f"audio/{it['id']}_snr20.wav",
            "snr10": f"audio/{it['id']}_snr10.wav",
        }
        manifest.append(it)
    for k in range(25):
        n_src = k % len(noise_beds)
        dur = 1.0 + 0.1 * (k % 6) + 0.5 * rng.random()
        n = int(dur * SR)
        bed = noise_beds[n_src]
        start = rng.randrange(max(1, len(bed) - n)) if len(bed) > n else 0
        if len(bed) < n:
            clip = np.tile(bed, int(np.ceil(n / len(bed))))[:n]
        else:
            clip = bed[start : start + n].copy()
        clip = clip - clip.mean()
        clip = clip / rms(clip)
        nid = f"negnoise{k:02d}"
        files = {}
        for cond, gain_db in (("clean", 0.0), ("snr20", -20.0), ("snr10", -10.0)):
            level = s_ref * (10.0 ** (gain_db / 20.0))
            x = clip * level
            x = peak_norm(x, 0.98)
            sf.write(out_dir / f"{nid}_{cond}.wav", x, SR, subtype="PCM_16")
            files[cond] = f"audio/{nid}_{cond}.wav"
        manifest.append({
            "id": nid,
            "kind": "neg_noise",
            "text": None,
            "voice": None,
            "expected": None,
            "source": noise_files[n_src].name,
            "duration": round(n / SR, 3),
            "files": files,
        })
    meta = {
        "seed": SEED,
        "sample_rate": SR,
        "speech_active_rms_ref": s_ref,
        "voices": [v[0] for v in voices],
        "n_commands": 300,
        "n_neg_speech": 25,
        "n_neg_noise": 25,
        "conditions": ["clean", "snr20", "snr10"],
        "items": manifest,
    }
    (ROOT / "manifest.json").write_text(json.dumps(meta, indent=2))
    print("items", len(manifest), "written", ROOT / "manifest.json", flush=True)


if __name__ == "__main__":
    main()
