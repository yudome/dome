import argparse
import glob
import json
import math
import os
import random
import sys

import numpy as np
import soundfile as sf
import soxr
from scipy.signal import fftconvolve

RATE = 16000
POSITIVE_TEXTS = ["Hey Lupa", "Hey, Lupa!"]
CONDITIONS = ["clean", "noise_snr10", "noise_snr5", "noise_snr0", "reverb", "babble"]
KOKORO_VOICES = [
    "af_heart",
    "am_michael",
    "bf_emma",
    "bm_george",
    "af_bella",
    "am_adam",
    "bf_isabella",
    "bm_lewis",
    "af_nicole",
    "am_puck",
]
PIPER_MODELS = {
    "libritts_r": ("en/en_US/libritts_r/medium/en_US-libritts_r-medium", 64, 6),
    "vctk": ("en/en_GB/vctk/medium/en_GB-vctk-medium", 36, 4),
}
PIPER_TRAIN_COUNTS = {"libritts_r": 64, "vctk": 36}
NOISE_FILES = 10
NOISE_SECONDS = 120.0
DATASET_VERSION = 4
TARGET_HOURS = {
    "librispeech": 3.5,
    "tv_podcast_speech": 3.0,
    "music": 2.0,
    "noise": 2.5,
}


def rms(x):
    if len(x) == 0:
        return 0.0
    return float(np.sqrt(np.mean(np.asarray(x, dtype=np.float64) ** 2)))


def normalize_peak(x, ceiling=0.98):
    peak = float(np.max(np.abs(x))) if len(x) else 0.0
    if peak > ceiling and peak > 0.0:
        return (x * (ceiling / peak)).astype(np.float32)
    return x.astype(np.float32)


def speech_bounds(x):
    peak = float(np.max(np.abs(x))) if len(x) else 0.0
    if peak < 1e-3:
        return 0.0, len(x) / RATE
    threshold = max(peak * 0.02, 0.002)
    indices = np.flatnonzero(np.abs(x) > threshold)
    if len(indices) == 0:
        return 0.0, len(x) / RATE
    return float(indices[0]) / RATE, float(indices[-1] + 1) / RATE


def load_audio(path):
    audio, sr = sf.read(path, dtype="float32", always_2d=True)
    audio = audio.mean(axis=1)
    if sr != RATE:
        audio = soxr.resample(audio, sr, RATE).astype(np.float32)
    return audio


def pad_speech(speech, tail=0.5):
    lead = np.zeros(int(0.5 * RATE), dtype=np.float32)
    trail = np.zeros(int(tail * RATE), dtype=np.float32)
    return np.concatenate([lead, speech, trail])


def add_noise(speech, noise_clips, rng, snr_db):
    out = pad_speech(speech).copy()
    clip = noise_clips[int(rng.integers(0, len(noise_clips)))]
    start = int(rng.integers(0, len(clip))) if len(clip) else 0
    repeats = int(math.ceil(len(out) / max(1, len(clip))))
    phased = np.concatenate([np.roll(clip, start) for _ in range(repeats)])[: len(out)]
    scale = rms(speech) / (10 ** (snr_db / 20.0) * max(rms(phased), 1e-9))
    out = np.clip(out + phased * scale, -1.0, 1.0)
    return normalize_peak(out)


def make_rir(rng):
    rt60 = float(rng.uniform(0.2, 0.5))
    length = max(int(RATE * rt60 * 1.2), int(0.2 * RATE))
    t = np.arange(length, dtype=np.float32) / RATE
    rir = rng.standard_normal(length).astype(np.float32) * np.exp(-6.9 * t / rt60)
    rir[0] = 1.0
    rir /= math.sqrt(float(np.sum(rir * rir))) + 1e-9
    return rir


def add_reverb(speech, rng):
    rir = make_rir(rng)
    wet = fftconvolve(speech, rir, mode="full")[: len(speech) + int(0.12 * RATE)]
    wet = normalize_peak(wet.astype(np.float32))
    return normalize_peak(pad_speech(wet, tail=0.6))


def add_babble(speech, talkers, rng):
    out = pad_speech(speech).copy()
    count = int(rng.integers(2, 5))
    chosen = rng.choice(len(talkers), size=min(count, len(talkers)), replace=False)
    interference = np.zeros(len(out), dtype=np.float32)
    for index in chosen:
        talker = talkers[int(index)]
        start = int(rng.integers(0, len(talker))) if len(talker) else 0
        repeats = int(math.ceil(len(out) / max(1, len(talker))))
        phased = np.concatenate([np.roll(talker, start) for _ in range(repeats)])[: len(out)]
        interference += phased
    sir_db = float(rng.uniform(3.0, 12.0))
    scale = rms(speech) / (10 ** (sir_db / 20.0) * max(rms(interference), 1e-9))
    out = np.clip(out + interference * scale, -1.0, 1.0)
    return normalize_peak(out)


def render_condition(speech, condition, noise_clips, talkers, rng):
    if condition == "clean":
        return normalize_peak(pad_speech(speech)), 0.5, 0.5
    if condition == "noise_snr10":
        return add_noise(speech, noise_clips, rng, 10.0), 0.5, 0.5
    if condition == "noise_snr5":
        return add_noise(speech, noise_clips, rng, 5.0), 0.5, 0.5
    if condition == "noise_snr0":
        return add_noise(speech, noise_clips, rng, 0.0), 0.5, 0.5
    if condition == "reverb":
        return add_reverb(speech, rng), 0.5, 0.6
    if condition == "babble":
        return add_babble(speech, talkers, rng), 0.5, 0.5
    raise ValueError(condition)


def detect_piper_voices(piper_root):
    voices = []
    for model_name, (rel, train_count, pick) in PIPER_MODELS.items():
        config_path = os.path.join(piper_root, rel + ".onnx.json")
        onnx_path = os.path.join(piper_root, rel + ".onnx")
        if not os.path.exists(config_path) or not os.path.exists(onnx_path):
            raise RuntimeError("missing piper voice model: " + onnx_path)
        config = json.load(open(config_path))
        speakers = sorted(config.get("speaker_id_map", {}).items(), key=lambda kv: kv[1])
        used = [sid for i in range(train_count) for name, sid in [speakers[(i * len(speakers)) // train_count]]]
        used_set = set(used)
        unused = [(name, sid) for name, sid in speakers if sid not in used_set]
        step = max(1, len(unused) // pick)
        selected = unused[::step][:pick]
        for name, sid in selected:
            voices.append(
                {
                    "engine": "piper",
                    "voice": f"{model_name}:{name}",
                    "model": model_name,
                    "onnx": onnx_path,
                    "speaker_id": sid,
                    "speed": 1.0,
                }
            )
    return voices


def synth_piper(voice, text, cache):
    from piper_tts import PiperVoice
    from piper_tts.config import SynthesisConfig

    if voice["onnx"] not in cache:
        cache[voice["onnx"]] = PiperVoice.load(voice["onnx"], use_cuda=False)
    chunks = list(
        cache[voice["onnx"]].synthesize(
            text,
            syn_config=SynthesisConfig(
                speaker_id=voice["speaker_id"],
                length_scale=1.0 / voice["speed"],
                noise_scale=0.667,
                noise_w_scale=0.8,
            ),
        )
    )
    if not chunks:
        raise RuntimeError("empty piper output for " + text)
    audio = np.concatenate([c.audio_float_array.astype(np.float32) for c in chunks])
    sr = chunks[0].sample_rate
    if sr != RATE:
        audio = soxr.resample(audio, sr, RATE).astype(np.float32)
    return audio


def synth_kokoro(pipe, voice, text):
    chunks = [r.audio for r in pipe(text, voice=voice, speed=1.0)]
    if not chunks:
        raise RuntimeError("empty kokoro output for " + text)
    audio = torch_to_numpy(chunks)
    sr = 24000
    if sr != RATE:
        audio = soxr.resample(audio, sr, RATE).astype(np.float32)
    return audio.astype(np.float32)


def torch_to_numpy(chunks):
    out = []
    for chunk in chunks:
        if hasattr(chunk, "detach"):
            chunk = chunk.detach().cpu().numpy()
        out.append(np.asarray(chunk, dtype=np.float32).reshape(-1))
    return np.concatenate(out)


def load_noise(noise_dir):
    clips = []
    for name in sorted(os.listdir(noise_dir)):
        if name.endswith(".wav"):
            clips.append(load_audio(os.path.join(noise_dir, name)))
    if not clips:
        raise RuntimeError("no ESC-50 noise clips in " + noise_dir)
    return clips


def load_talkers(librispeech_dir, noise_clips, rng):
    talkers = []
    for split in ("test-clean", "test-other"):
        manifest = os.path.join(librispeech_dir, split, "manifest.json")
        rows = json.load(open(manifest))
        stride = max(1, len(rows) // 25)
        for row in rows[::stride][:25]:
            path = os.path.join(librispeech_dir, split, row["file"])
            audio = load_audio(path)
            if len(audio) > int(0.5 * RATE):
                talkers.append(audio)
    if not talkers:
        raise RuntimeError("no LibriSpeech talkers available")
    return talkers


def write_noise_negatives(out_dir, noise_clips, rng, items):
    total = int(NOISE_SECONDS * RATE)
    for index in range(NOISE_FILES):
        out = np.zeros(total, dtype=np.float32)
        pos = 0
        while pos < total:
            clip = noise_clips[int(rng.integers(0, len(noise_clips)))]
            start = int(rng.integers(0, len(clip)))
            take = min(len(clip) - start, total - pos)
            segment = clip[start : start + take].copy()
            fade = min(int(0.01 * RATE), take // 4)
            if fade > 0:
                ramp = np.linspace(0.0, 1.0, fade, dtype=np.float32)
                segment[:fade] *= ramp
                segment[-fade:] *= ramp[::-1]
            out[pos : pos + take] = segment
            pos += take
        out = normalize_peak(out)
        name = f"noise_{index:02d}.wav"
        sf.write(os.path.join(out_dir, name), out, RATE, subtype="PCM_16")
        items.append(
            {
                "kind": "noise",
                "text": "",
                "file": name,
                "seconds": len(out) / RATE,
                "onset": None,
                "offset": None,
                "voice": "esc50",
                "condition": "tiled",
                "engine": "esc50",
            }
        )


def add_speech_negatives(out_dir, librispeech_dir, items):
    for split in ("test-clean", "test-other"):
        manifest = os.path.join(librispeech_dir, split, "manifest.json")
        rows = json.load(open(manifest))
        for row in rows:
            path = os.path.join(librispeech_dir, split, row["file"])
            info = sf.info(path)
            items.append(
                {
                    "kind": "speech",
                    "text": row["text"],
                    "file": f"../librispeech/{split}/{row['file']}",
                    "seconds": info.frames / info.samplerate,
                    "onset": None,
                    "offset": None,
                    "voice": f"librispeech:{split}",
                    "condition": "public",
                    "engine": "librispeech",
                    "category": "librispeech",
                }
            )


def load_existing(out_dir, phrase):
    path = os.path.join(out_dir, "manifest.json")
    if not os.path.exists(path):
        return None
    try:
        manifest = json.load(open(path))
    except Exception:
        return None
    if manifest.get("phrase") != phrase:
        return None
    migrated = []
    for item in manifest.get("items", []):
        item = dict(item)
        if item.get("kind") not in ("pos", "adversarial", "speech", "noise"):
            continue
        if not os.path.isfile(os.path.join(out_dir, item.get("file", ""))):
            continue
        category = item.get("category")
        if not category:
            if item["kind"] == "speech":
                category = "librispeech"
            elif item["kind"] == "noise":
                category = "noise"
            else:
                category = item["kind"]
            item["category"] = category
        migrated.append(item)
    if not any(item["kind"] == "pos" for item in migrated):
        return None
    return migrated


def category_seconds(items, category):
    return sum(
        float(item.get("seconds", 0))
        for item in items
        if item.get("category") == category
        and item.get("kind") in ("speech", "noise", "neg", "real_speech")
    )


def add_source_rows(items, out_dir, rows, source_dir, category, kind, engine, seconds_to_add=None, remaining_target=None):
    added = 0.0
    for row in rows:
        if seconds_to_add is not None and added >= seconds_to_add:
            break
        if remaining_target is not None:
            if category_seconds(items, category) >= remaining_target:
                break
        name = row.get("name")
        duration = float(row.get("duration_s", 0))
        if not name or duration <= 0:
            continue
        path = os.path.join(source_dir, name)
        if not os.path.isfile(path):
            continue
        rel = os.path.relpath(path, out_dir)
        items.append(
            {
                "kind": kind,
                "category": category,
                "text": "",
                "file": rel,
                "seconds": duration,
                "onset": None,
                "offset": None,
                "voice": engine,
                "condition": "public",
                "engine": engine,
            }
        )
        added += duration
    return added


def load_lkwb_rows(train_root, source):
    base = os.path.join(train_root, "cache/livekit-wakeword/lkwb/sources", source)
    manifest = os.path.join(base, "manifest.jsonl")
    if not os.path.isfile(manifest):
        raise RuntimeError("missing public source manifest: " + manifest)
    rows = [json.loads(line) for line in open(manifest) if line.strip()]
    return base, rows


def add_librispeech_train(items, out_dir, train_root):
    base = os.path.join(train_root, "earlybird/data")
    shards = []
    for directory in sorted(glob.glob(os.path.join(base, "libri_train_*"))):
        manifest = os.path.join(directory, "manifest.jsonl")
        if os.path.isfile(manifest):
            shards.append((directory, [json.loads(line) for line in open(manifest) if line.strip()]))
    if not shards:
        raise RuntimeError("missing LibriSpeech train shards under " + base)
    longest = max(len(rows) for _, rows in shards)
    rows = []
    for index in range(longest):
        for directory, shard_rows in shards:
            if index >= len(shard_rows):
                continue
            row = shard_rows[index]
            audio = row.get("audio", "")
            path = os.path.join(directory, audio)
            duration = float(row.get("dur", 0))
            if duration <= 0 and os.path.isfile(path):
                duration = sf.info(path).duration
            rows.append(
                {
                    "name": os.path.relpath(path, directory),
                    "duration_s": duration,
                    "_dir": directory,
                }
            )
    target = TARGET_HOURS["librispeech"] * 3600
    for row in rows:
        if category_seconds(items, "librispeech") >= target:
            break
        path = os.path.join(row["_dir"], row["name"])
        if not os.path.isfile(path) or row["duration_s"] <= 0:
            continue
        items.append(
            {
                "kind": "speech",
                "category": "librispeech",
                "text": "",
                "file": os.path.relpath(path, out_dir),
                "seconds": row["duration_s"],
                "onset": None,
                "offset": None,
                "voice": "librispeech:train",
                "condition": "public",
                "engine": "librispeech",
            }
        )


def add_public_negatives(items, out_dir, train_root):
    add_librispeech_train(items, out_dir, train_root)
    for source, engine, cap in (
        ("ami", "ami", 3600.0),
        ("peoples_speech", "peoples_speech", 3600.0),
        ("earnings22", "earnings22", 3600.0),
    ):
        base, rows = load_lkwb_rows(train_root, source)
        rows = sorted(rows, key=lambda row: float(row.get("duration_s", 0)), reverse=True)
        add_source_rows(
            items,
            out_dir,
            rows,
            base,
            "tv_podcast_speech",
            "speech",
            engine,
            seconds_to_add=cap,
        )
    base, rows = load_lkwb_rows(train_root, "musan_music")
    rows = sorted(rows, key=lambda row: float(row.get("duration_s", 0)), reverse=True)
    add_source_rows(
        items,
        out_dir,
        rows,
        base,
        "music",
        "noise",
        "musan_music",
        remaining_target=TARGET_HOURS["music"] * 3600,
    )
    base, rows = load_lkwb_rows(train_root, "musan_noise")
    rows = sorted(rows, key=lambda row: float(row.get("duration_s", 0)), reverse=True)
    add_source_rows(
        items,
        out_dir,
        rows,
        base,
        "noise",
        "noise",
        "musan_noise",
        remaining_target=TARGET_HOURS["noise"] * 3600,
    )


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("out")
    parser.add_argument("--phrase", default="hey lupa")
    parser.add_argument("--extra", action="append", default=[])
    args = parser.parse_args()

    out_dir = os.path.abspath(args.out)
    eval_root = os.path.dirname(out_dir)
    os.makedirs(out_dir, exist_ok=True)
    home = os.path.expanduser("~")
    train_root = os.path.join(home, ".local/share/lupa/train")
    rng = np.random.default_rng(20261217)
    py_rng = random.Random(20261217)
    noise_clips = load_noise(os.path.join(eval_root, "noise"))
    librispeech_dir = os.path.join(eval_root, "librispeech")
    talkers = load_talkers(librispeech_dir, noise_clips, py_rng)
    existing = load_existing(out_dir, args.phrase)
    voices = []
    if existing is not None:
        items = existing
    else:
        for name in os.listdir(out_dir):
            path = os.path.join(out_dir, name)
            if os.path.isfile(path):
                os.remove(path)
        piper_root = os.path.join(train_root, "piper")
        voices = detect_piper_voices(piper_root)
        kokoro_ref = os.path.join(home, ".local/share/lupa/train/hf/hub/models--hexgrad--Kokoro-82M/snapshots")
        if not os.path.isdir(kokoro_ref):
            raise RuntimeError("missing Kokoro-82M snapshot at " + kokoro_ref)
        snapshot = os.path.join(kokoro_ref, sorted(os.listdir(kokoro_ref))[-1])
        for voice in KOKORO_VOICES:
            if not os.path.exists(os.path.join(snapshot, "voices", voice + ".pt")):
                raise RuntimeError("missing Kokoro voice: " + voice)
            voices.append({"engine": "kokoro", "voice": voice, "speed": 1.0})
        extra_bases = {}
        for spec in args.extra:
            key, path = spec.split("=", 1)
            engine, index = key.split(":", 1)
            extra_bases[(engine, int(index))] = load_audio(path)
        for engine in ("linnet", "phonon"):
            for index in range(len(POSITIVE_TEXTS)):
                if (engine, index) not in extra_bases:
                    raise RuntimeError(f"missing extra base {engine}:{index}")
            voices.append({"engine": engine, "voice": engine, "speed": 1.0})
        if len(voices) < 20:
            raise RuntimeError(f"need at least 20 voices, got {len(voices)}")
        from kokoro import KPipeline

        kokoro_pipe = KPipeline(lang_code="a", device="cpu")
        piper_cache = {}
        bases = []
        for voice in voices:
            engine = voice["engine"]
            for text_index, text in enumerate(POSITIVE_TEXTS):
                if engine == "piper":
                    speech = synth_piper(voice, text, piper_cache)
                elif engine == "kokoro":
                    speech = synth_kokoro(kokoro_pipe, voice["voice"], text)
                else:
                    speech = extra_bases[(engine, text_index)]
                start, end = speech_bounds(speech)
                bases.append((voice, text_index, text, speech, start, end))
        items = []
        counter = 0
        for voice_index, (voice, text_index, text, speech, start, end) in enumerate(bases):
            for condition_index, condition in enumerate(CONDITIONS):
                clip_rng = np.random.default_rng(100000 + voice_index * 100 + text_index * 10 + condition_index)
                audio, lead, _ = render_condition(speech, condition, noise_clips, talkers, clip_rng)
                filename = f"pos_{counter:04d}.wav"
                counter += 1
                sf.write(os.path.join(out_dir, filename), audio, RATE, subtype="PCM_16")
                items.append(
                    {
                        "kind": "pos",
                        "category": "positive",
                        "text": text,
                        "file": filename,
                        "seconds": len(audio) / RATE,
                        "onset": lead + start,
                        "offset": lead + end,
                        "voice": voice["voice"],
                        "condition": condition,
                        "engine": voice["engine"],
                    }
                )
        adversarial_text = "hey lucas"
        for voice in voices:
            engine = voice["engine"]
            if engine in ("linnet", "phonon"):
                continue
            if engine == "piper":
                speech = synth_piper(voice, adversarial_text, piper_cache)
            else:
                speech = synth_kokoro(kokoro_pipe, voice["voice"], adversarial_text)
            start, end = speech_bounds(speech)
            for condition_index, condition in enumerate(("clean", "noise_snr10")):
                clip_rng = np.random.default_rng(500000 + len(items) * 10 + condition_index)
                audio, lead, _ = render_condition(speech, condition, noise_clips, talkers, clip_rng)
                filename = f"adv_{counter:04d}.wav"
                counter += 1
                sf.write(os.path.join(out_dir, filename), audio, RATE, subtype="PCM_16")
                items.append(
                    {
                        "kind": "adversarial",
                        "category": "adversarial",
                        "text": adversarial_text,
                        "file": filename,
                        "seconds": len(audio) / RATE,
                        "onset": lead + start,
                        "offset": lead + end,
                        "voice": voice["voice"],
                        "condition": condition,
                        "engine": engine,
                    }
                )
        add_speech_negatives(out_dir, librispeech_dir, items)
        write_noise_negatives(out_dir, noise_clips, rng, items)

    add_public_negatives(items, out_dir, train_root)
    seen = set()
    deduped = []
    for item in items:
        key = (item.get("kind"), item.get("category"), item.get("file"))
        if key in seen:
            continue
        seen.add(key)
        deduped.append(item)
    items = deduped
    manifest = {"version": DATASET_VERSION, "phrase": args.phrase, "items": items}
    with open(os.path.join(out_dir, "manifest.json"), "w") as handle:
        json.dump(manifest, handle)
    hours = {}
    for category in TARGET_HOURS:
        hours[category] = round(category_seconds(items, category) / 3600.0, 3)
    print(
        json.dumps(
            {
                "items": len(items),
                "positives": sum(1 for item in items if item["kind"] == "pos"),
                "voices": len({item["voice"] for item in items if item["kind"] == "pos"}),
                "category_hours": hours,
            }
        )
    )


if __name__ == "__main__":
    main()
