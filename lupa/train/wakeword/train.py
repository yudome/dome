import asyncio
import gc
import hashlib
import importlib
import json
import logging
import os
import shutil
import subprocess
import sys
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(os.environ.get("LUPA_TRAIN_DIR", Path.home() / ".local/share/lupa/train"))
os.environ.setdefault("HF_HOME", str(ROOT / "hf"))
os.environ.setdefault("TMPDIR", str(Path.home() / ".cache/tmp"))
Path(os.environ["TMPDIR"]).mkdir(parents=True, exist_ok=True)

import numpy as np
import soundfile as sf
import soxr
from huggingface_hub import hf_hub_download, snapshot_download
from piper_tts import PiperVoice
from piper_tts.config import SynthesisConfig

from fetch_prompts import ensure_vctk_prompts

bg = importlib.import_module("livekit_wakeword_bench.generate")
from livekit_wakeword_bench.config import make_config
from livekit_wakeword_bench.tts import TTSRequest
from livekit_wakeword_bench.voices import Voice
from livekit.wakeword_train import config as wcfg
from livekit.wakeword_train import data as wdata
from livekit.wakeword_train import pipeline
from livekit.wakeword_train.config import WakeWordConfig

logging.basicConfig(level=logging.INFO, format="%(asctime)s %(levelname)s %(name)s: %(message)s")
log = logging.getLogger("lupa.wake")
logging.getLogger("livekit_wakeword_bench").setLevel(logging.INFO)
logging.getLogger("huggingface_hub").setLevel(logging.WARNING)
logging.getLogger("httpx2").setLevel(logging.WARNING)
logging.getLogger("httpx").setLevel(logging.WARNING)
logging.getLogger("datasets").setLevel(logging.WARNING)

TRAIN_ROOT = ROOT
CACHE = TRAIN_ROOT / "cache" / "livekit-wakeword"
BENCH_CACHE = CACHE / "lkwb"
WORK = TRAIN_ROOT / "wakeword"
DATA = WORK / "dataset"
PIPER_DIR = TRAIN_ROOT / "piper"
MODELS_DIR = TRAIN_ROOT / "models"
PROMPTS_DIR = TRAIN_ROOT / "prompts"
OUT_DIR = Path(os.environ.get("LUPA_WAKE_OUT", Path.home() / ".local/share/lupa/models/wake"))
STEPS = int(os.environ.get("LUPA_WAKE_STEPS", "20000"))
N_POS = int(os.environ.get("LUPA_WAKE_CLIPS", "2500"))
N_SENT = int(os.environ.get("LUPA_WAKE_SENTENCES", "750"))
VAL_POS = 300
VAL_ADV = 300
VAL_SENT = 100
HERE = Path(__file__).resolve().parent
TTS_SR = 24000

wcfg.CACHE = CACHE
wcfg.BENCH_CACHE = BENCH_CACHE
wdata.CACHE = CACHE
wdata.BENCH_CACHE = BENCH_CACHE

PIPER_MODELS = {
    "libritts_r": (
        "en/en_US/libritts_r/medium/en_US-libritts_r-medium",
        64,
        "US",
        "unknown",
    ),
    "vctk": (
        "en/en_GB/vctk/medium/en_GB-vctk-medium",
        36,
        "UK",
        "unknown",
    ),
    "lessac": ("en/en_US/lessac/medium/en_US-lessac-medium", 1, "US", "female"),
    "amy": ("en/en_US/amy/medium/en_US-amy-medium", 1, "US", "female"),
    "alba": ("en/en_GB/alba/medium/en_GB-alba-medium", 1, "UK", "female"),
    "northern": (
        "en/en_GB/northern_english_male/medium/en_GB-northern_english_male-medium",
        1,
        "UK",
        "male",
    ),
}

QWEN_VD_VOICES = [
    ("ava", "female", "US", "A warm young adult woman with a clear American accent, speaking naturally and clearly."),
    ("noah", "male", "US", "A friendly adult man with a relaxed American accent and a slightly nasal voice."),
    ("eleanor", "female", "UK", "A poised middle-aged woman with a crisp British accent and measured delivery."),
    ("oliver", "male", "UK", "A calm middle-aged man with a soft British accent and a deep resonant voice."),
    ("maya", "female", "IN", "A cheerful young woman with a clear Indian English accent and bright expression."),
    ("arjun", "male", "IN", "An articulate adult man with a warm Indian English accent and confident tone."),
    ("siobhan", "female", "IE", "A gentle young woman with a musical Irish accent and soft breathy voice."),
    ("liam", "male", "IE", "A lively young man with an Irish accent and friendly natural delivery."),
    ("chloe", "female", "AU", "An energetic young woman with a bright Australian accent."),
    ("jack", "male", "AU", "A laid-back adult man with an Australian accent and warm baritone voice."),
    ("zanele", "female", "ZA", "A confident adult woman with a warm South African accent."),
    ("kofi", "male", "NG", "A mellow adult man with a clear Nigerian English accent."),
    ("claire", "female", "CA", "A soft-spoken adult woman with a gentle Canadian accent."),
    ("ethan", "male", "CA", "A cheerful young man with a clear Canadian accent and light tone."),
    ("rosalind", "female", "US", "An older woman with a warm grandmotherly American voice and slight rasp."),
    ("walter", "male", "US", "An older man with a gravelly American voice and slow, deliberate delivery."),
    ("niamh", "female", "IE", "A bright young woman with a light Irish accent, speaking quickly with playful energy."),
    ("aiden", "male", "IE", "A warm middle-aged man with a gentle Irish accent and soft, slower delivery."),
    ("priya", "female", "IN", "A calm adult woman with a clear Indian English accent, speaking slowly and softly."),
    ("rohan", "male", "IN", "A confident young man with an Indian English accent, quick speech and crisp diction."),
    ("isla", "female", "UK", "A soft-spoken older Scottish woman with a gentle rasp and slow, warm delivery."),
    ("dylan", "male", "UK", "A cheerful young Welsh man with a light accent and lively, fast speech."),
    ("tane", "male", "NZ", "A relaxed adult man with a New Zealand accent and friendly, casual voice."),
    ("aroha", "female", "NZ", "A warm young woman with a New Zealand accent and bright, clear voice."),
    ("mei", "female", "SG", "A cheerful young woman with a Singaporean English accent and brisk delivery."),
    ("jian", "male", "SG", "A calm adult man with a Singaporean English accent and precise, steady speech."),
    ("amara", "female", "ZA", "A bright young woman with a South African accent and energetic, fast speech."),
    ("sipho", "male", "ZA", "A deep-voiced adult man with a South African accent and measured, resonant delivery."),
    ("lena", "female", "DE", "A softly spoken adult woman with a light German accent and breathy, slower style."),
    ("tobias", "male", "DE", "A cheerful adult man with a light German accent and clear, brisk speech."),
    ("delphine", "female", "FR", "A hushed adult woman with a light French accent and smooth, intimate delivery."),
    ("mateo", "male", "ES", "A lively adult man with a light Spanish accent and fast, animated speech."),
]

HARD_NEGATIVES = [
    "hey",
    "lupa",
    "hey look",
    "hey lucas",
    "loop",
    "luna",
    "hey loop",
    "hey luca",
    "hey lupe",
    "hey lula",
    "hey luau",
    "lucas",
    "luca",
    "lupe",
    "lula",
    "looper",
    "lupus",
    "hello lupa",
    "hi lupa",
]

ZONOS_VOICES = [
    ("Cillian", "male", "Irish"),
    ("Imogen", "female", "British"),
    ("Jett", "male", "energetic"),
    ("Morgana", "female", "witch"),
    ("Rupert", "male", "British"),
    ("Sakura", "female", "anime"),
    ("Savannah", "female", "American"),
    ("Thaddeus", "male", "announcer"),
    ("Willow", "female", "ASMR"),
    ("Wyatt", "male", "American"),
]

MODEL_NAMES = {
    "piper": "local/piper",
    "qwen-vd": "local/qwen3-tts-vd",
    "qwen-base": "local/qwen3-tts-base",
    "zonos": "local/zonos3",
    "chatterbox": "local/chatterbox",
}

POSITIVE_WEIGHTS = {
    "local/piper": 0.68,
    "local/qwen3-tts-vd": 0.13,
    "local/qwen3-tts-base": 0.03,
    "local/zonos3": 0.04,
    "local/chatterbox": 0.12,
}

WEIGHTS = {
    "Qwen3-TTS-12Hz-1.7B-VoiceDesign": "Qwen/Qwen3-TTS-12Hz-1.7B-VoiceDesign",
    "Qwen3-TTS-12Hz-1.7B-Base": "Qwen/Qwen3-TTS-12Hz-1.7B-Base",
    "ZONOS3-Mini-hf": "Zyphra/ZONOS3-Mini-hf",
    "chatterbox-turbo": "ResembleAI/chatterbox-turbo",
}
MODEL_KEYS = {
    "Qwen3-TTS-12Hz-1.7B-VoiceDesign": "model.safetensors",
    "Qwen3-TTS-12Hz-1.7B-Base": "model.safetensors",
    "ZONOS3-Mini-hf": "model.safetensors",
    "chatterbox-turbo": "t3_turbo_v1.safetensors",
}
ENGINE_MODEL = {
    "qwen-vd": "Qwen3-TTS-12Hz-1.7B-VoiceDesign",
    "qwen-base": "Qwen3-TTS-12Hz-1.7B-Base",
    "zonos": "ZONOS3-Mini-hf",
    "chatterbox": "chatterbox-turbo",
}
ENGINE_VENV = {
    "qwen-vd": "qwen-venv",
    "qwen-base": "qwen-venv",
    "zonos": "qwen-venv",
    "chatterbox": "chatterbox-venv",
}


def ensure_weights() -> None:
    for name, repo in WEIGHTS.items():
        dest = MODELS_DIR / name
        if (dest / MODEL_KEYS[name]).exists():
            continue
        log.info("downloading weights %s -> %s", repo, dest)
        dest.mkdir(parents=True, exist_ok=True)
        snapshot_download(repo, local_dir=str(dest))


def prepare_voices() -> tuple[list[Voice], dict[str, dict], dict[str, tuple[str, int | None]]]:
    catalog: list[Voice] = []
    specs: dict[str, dict] = {}
    piper_map: dict[str, tuple[str, int | None]] = {}
    local = PIPER_DIR
    for key, (rel, count, accent, gender) in PIPER_MODELS.items():
        onnx = hf_hub_download(
            "rhasspy/piper-voices",
            rel + ".onnx",
            repo_type="model",
            local_dir=str(local),
        )
        cfg_path = hf_hub_download(
            "rhasspy/piper-voices",
            rel + ".onnx.json",
            repo_type="model",
            local_dir=str(local),
        )
        cfg = json.loads(Path(cfg_path).read_text())
        speakers = sorted(cfg.get("speaker_id_map", {}).items(), key=lambda kv: kv[1])
        if count > 1 and speakers:
            chosen = [speakers[(i * len(speakers)) // count] for i in range(count)]
        else:
            chosen = [("", None)]
        for sid_name, sid in chosen:
            vid = f"{key}:{sid_name}" if sid_name else key
            catalog.append(
                Voice(
                    model=MODEL_NAMES["piper"],
                    id=vid,
                    name=f"{key}-{sid_name}" if sid_name else key,
                    gender=gender,
                    accent=accent,
                    accent_detail=accent,
                    languages=frozenset({"en"}),
                )
            )
            specs[vid] = {"engine": "piper", "onnx": str(onnx), "speaker": sid}
            piper_map[vid] = (str(onnx), sid)
    for idx, (name, gender, accent, instruct) in enumerate(QWEN_VD_VOICES):
        vid = f"vd-{idx + 1:02d}"
        catalog.append(
            Voice(
                model=MODEL_NAMES["qwen-vd"],
                id=vid,
                name=name,
                gender=gender,
                accent=accent,
                accent_detail=accent,
                languages=frozenset({"en"}),
            )
        )
        specs[vid] = {"engine": "qwen-vd", "instruct": instruct}
    vctk = ensure_vctk_prompts(TRAIN_ROOT)
    for item in vctk:
        engine = item["engine"]
        engine_key = "qwen-base" if engine == "qwen-base" else "chatterbox"
        vid = f"{engine_key}-{item['speaker_id']}"
        gender = {"F": "female", "M": "male"}.get(item.get("gender", ""), "unknown")
        catalog.append(
            Voice(
                model=MODEL_NAMES[engine_key],
                id=vid,
                name=f"vctk-{item['speaker_id']}",
                gender=gender,
                accent="UK",
                accent_detail=str(item.get("region", "")),
                languages=frozenset({"en"}),
            )
        )
        spec = {
            "engine": engine_key,
            "ref_audio": item["prompt_wav"],
            "speaker_id": item["speaker_id"],
        }
        if engine_key == "qwen-base":
            spec["ref_text"] = item["prompt_text"]
        specs[vid] = spec
    for name, gender, style in ZONOS_VOICES:
        vid = f"zonos-{name.lower()}"
        catalog.append(
            Voice(
                model=MODEL_NAMES["zonos"],
                id=vid,
                name=name,
                gender=gender,
                accent="release",
                accent_detail=style,
                languages=frozenset({"en"}),
            )
        )
        specs[vid] = {"engine": "zonos", "voice": name}
    return catalog, specs, piper_map


VOICES, VOICE_SPECS, PIPER_MAP = prepare_voices()
PIPER_LOCK = threading.Lock()
PIPER_CACHE: dict[str, PiperVoice] = {}


def load_piper(onnx_path: str) -> PiperVoice:
    with PIPER_LOCK:
        voice = PIPER_CACHE.get(onnx_path)
        if voice is None:
            voice = PiperVoice.load(onnx_path)
            PIPER_CACHE[onnx_path] = voice
        return voice


def save_flac(path: Path, audio: np.ndarray, sr: int) -> None:
    wav = np.asarray(audio, dtype=np.float32).reshape(-1)
    if sr != TTS_SR:
        wav = soxr.resample(wav, sr, TTS_SR).astype(np.float32)
    if len(wav) < int(0.15 * TTS_SR):
        raise RuntimeError(f"audio too short: {len(wav)} samples")
    peak = float(np.abs(wav).max())
    if not np.isfinite(wav).all() or peak < 1e-3:
        raise RuntimeError(f"degenerate audio peak={peak}")
    if peak > 0.9:
        wav = wav / peak * 0.9
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name(f"{path.stem}.{os.getpid()}.{threading.get_ident()}.tmp.flac")
    sf.write(tmp, wav, TTS_SR, format="FLAC", subtype="PCM_16")
    os.replace(tmp, path)


def synth_piper_one(req: TTSRequest, path: Path) -> None:
    spec = VOICE_SPECS[req.voice]
    voice = load_piper(spec["onnx"])
    speed = max(0.5, min(1.5, float(req.speed)))
    h = int(hashlib.sha1(req.key().encode()).hexdigest()[:8], 16)
    ns = 0.35 + 0.25 * ((h & 0xFFFF) / 65535.0)
    pitch = 0.90 + 0.20 * (((h >> 16) & 0xFFFF) / 65535.0)
    chunks = list(
        voice.synthesize(
            req.text,
            syn_config=SynthesisConfig(
                speaker_id=spec["speaker"],
                length_scale=pitch / speed,
                noise_scale=ns,
                noise_w_scale=ns,
            ),
        )
    )
    if not chunks:
        raise RuntimeError("empty piper audio")
    sr = int(chunks[0].sample_rate)
    audio = np.concatenate([c.audio_float_array for c in chunks]).astype(np.float32)
    if abs(pitch - 1.0) > 1e-3 and len(audio) > 1:
        n = max(1, int(round(len(audio) / pitch)))
        audio = np.interp(np.linspace(0, len(audio) - 1, n), np.arange(len(audio)), audio).astype(
            np.float32
        )
    save_flac(path, audio, sr)


def cache_path(req: TTSRequest) -> Path:
    k = req.key()
    return BENCH_CACHE / "tts" / k[:2] / f"{k}.flac"


def run_piper(reqs: list[tuple[TTSRequest, Path]]) -> None:
    log.info("synthesizing %d piper clips", len(reqs))
    errors = []
    with ThreadPoolExecutor(max_workers=8) as pool:
        futs = [(req, path, pool.submit(synth_piper_one, req, path)) for req, path in reqs]
        for req, path, fut in futs:
            try:
                fut.result()
            except Exception as exc:
                errors.append((req.voice, req.text, repr(exc)))
    if errors:
        raise RuntimeError(f"piper failures: {errors[:4]}")
    PIPER_CACHE.clear()
    gc.collect()


def run_engine(engine: str, reqs: list[tuple[TTSRequest, Path]]) -> None:
    venv = TRAIN_ROOT / ENGINE_VENV[engine] / "bin" / "python"
    model_dir = MODELS_DIR / ENGINE_MODEL[engine]
    voice_ids = sorted({r.voice for r, _ in reqs})
    voices = [{"id": vid, **{k: v for k, v in VOICE_SPECS[vid].items() if k != "engine"}} for vid in voice_ids]
    ordered = sorted(reqs, key=lambda item: (item[0].voice, str(item[1])))
    requests = [
        {
            "path": str(path),
            "voice_id": req.voice,
            "text": req.text,
            "speed": float(req.speed),
            "seed": int(hashlib.sha1(str(path).encode()).hexdigest()[:8], 16),
        }
        for req, path in ordered
    ]
    spec_path = WORK / f"tts-{engine}-{os.getpid()}-{int(time.time())}.json"
    spec_path.write_text(
        json.dumps(
            {
                "engine": engine,
                "model_dir": str(model_dir),
                "voices": voices,
                "requests": requests,
            }
        )
    )
    env = dict(os.environ)
    env["HF_HOME"] = str(TRAIN_ROOT / "hf")
    env["TMPDIR"] = os.environ.get("TMPDIR", str(Path.home() / ".cache/tmp"))
    env["TOKENIZERS_PARALLELISM"] = "false"
    env["TQDM_DISABLE"] = "1"
    env["TRANSFORMERS_VERBOSITY"] = "error"
    env["PYTHONWARNINGS"] = "ignore"
    log.info("synthesizing %d %s clips on %s", len(reqs), engine, venv)
    t0 = time.time()
    proc = subprocess.run([str(venv), str(HERE / "tts_engine.py"), str(spec_path)], env=env)
    spec_path.unlink(missing_ok=True)
    if proc.returncode != 0:
        raise RuntimeError(f"{engine} worker exited {proc.returncode}")
    missing = [p for _, p in reqs if not p.exists()]
    if missing:
        raise RuntimeError(f"{engine} worker left {len(missing)} clips missing")
    log.info("%s generated %d clips in %.1fs", engine, len(reqs), time.time() - t0)
    gc.collect()


def prefetch(reqs: list[tuple[TTSRequest, Path]]) -> None:
    missing = [(r, p) for r, p in reqs if not p.exists()]
    if not missing:
        log.info("all %d TTS clips already cached", len(reqs))
        return
    log.info("prefetching %d missing TTS clips (%d cached)", len(missing), len(reqs) - len(missing))
    groups: dict[str, list[tuple[TTSRequest, Path]]] = {}
    for r, p in missing:
        engine = VOICE_SPECS[r.voice]["engine"]
        groups.setdefault(engine, []).append((r, p))
    if "piper" in groups:
        run_piper(groups.pop("piper"))
    for engine in ("zonos", "chatterbox", "qwen-base", "qwen-vd"):
        if engine in groups:
            run_engine(engine, groups.pop(engine))
    if groups:
        raise RuntimeError(f"unhandled engines: {sorted(groups)}")


class LocalGenerator(bg.Generator):
    def _pick(self, rng, voices, weights=None):
        models = sorted({v.model for v in voices})
        if weights:
            ms = [m for m in models if weights.get(m, 0) > 0]
            m = rng.choices(ms, weights=[weights[m] for m in ms], k=1)[0]
        else:
            m = rng.choice(models)
        return rng.choice([v for v in voices if v.model == m])

    def plan(self, split, spec):
        rng = bg.random.Random(f"{self.cfg.seed}:{split}")
        hard = self.cfg.hard_negatives
        texts = bg.TextSampler(
            self.cfg.wake_word,
            self.cfg.positive_texts,
            hard,
            self.cfg.p_carrier,
            rng,
        )
        voices = self._voices_for(split)
        piper_voices = [v for v in voices if v.model == MODEL_NAMES["piper"]]
        lo, hi = self.cfg.tts.speed
        plans = []

        def add(cat, n, make):
            for i in range(n):
                if cat == "positive":
                    v = self._pick(rng, voices, POSITIVE_WEIGHTS)
                else:
                    v = rng.choice(piper_voices)
                speed = round(rng.uniform(lo, hi) / 0.05) * 0.05
                plans.append(bg.Plan(f"{split}-{cat}-{i:06d}", cat, make(), v, speed))

        add("positive", spec.n_positive, texts.positive)
        n_adversarial = spec.n_adversarial
        if n_adversarial and not texts.adv:
            n_adversarial = 0
        add("adversarial", n_adversarial, texts.adversarial)
        add("speech", spec.n_speech, texts.speech)
        for i in range(spec.n_noise):
            plans.append(bg.Plan(f"{split}-noise-{i:06d}", "noise", None, None, 1.0))
        return plans

    def run(self, splits=None, overwrite=False, progress=None):
        todo = {k: v for k, v in self.cfg.splits.items() if not splits or k in splits}
        plans = {split: self.plan(split, spec) for split, spec in todo.items()}
        reqs: list[tuple[TTSRequest, Path]] = []
        seen: set[str] = set()
        for ps in plans.values():
            for p in ps:
                if p.utt is None:
                    continue
                for r in self._requests(p):
                    path = cache_path(r)
                    if str(path) not in seen:
                        seen.add(str(path))
                        reqs.append((r, path))
        prefetch(reqs)
        return super().run(splits=splits, overwrite=overwrite, progress=progress)


class CachedSynthesizer:
    def __init__(
        self,
        cache_dir: Path,
        concurrency: int = 16,
        sample_rate: int = 24000,
        retries: int = 3,
        timeout_s: float = 30.0,
    ) -> None:
        self.cache_dir = Path(cache_dir) / "tts"
        self.sample_rate = int(sample_rate)

    async def __aenter__(self):
        return self

    async def __aexit__(self, *exc):
        return None

    def cache_path(self, req: TTSRequest) -> Path:
        k = req.key()
        return self.cache_dir / k[:2] / f"{k}.flac"

    def load(self, req: TTSRequest) -> np.ndarray:
        audio, _ = sf.read(self.cache_path(req), dtype="float32")
        return audio

    async def ensure(self, req: TTSRequest) -> bool:
        return self.cache_path(req).exists()

    async def synthesize(self, req: TTSRequest, load: bool = True):
        if not self.cache_path(req).exists():
            return None
        return self.load(req) if load else np.zeros(0, dtype=np.float32)


def install_local_voices() -> None:
    local_voices = VOICES
    bg.load_voices = lambda models=None: [
        v for v in local_voices if not models or v.model in models
    ]
    bg.Synthesizer = CachedSynthesizer
    bg.Generator = LocalGenerator


def make_local_config() -> WakeWordConfig:
    cfg = WakeWordConfig(
        wakeword="hey lupa",
        model_name="hey_lupa",
        output_dir=OUT_DIR,
        data_dir=DATA,
        n_positive=N_POS,
        n_confusable=N_POS,
        n_sentence=N_SENT,
        steps=STEPS,
        target_fpph=0.5,
        hard_negatives=HARD_NEGATIVES,
    )
    cfg.save(WORK / "hey_lupa.yaml")
    return cfg


def dataset_models(dataset: Path) -> set[str]:
    import pyarrow.parquet as pq

    models: set[str] = set()
    for f in (dataset / "data").glob("*.parquet"):
        table = pq.read_table(f, columns=["model"])
        models.update(v for v in table.column("model").to_pylist() if v)
    return models


def generate_split(cfg: WakeWordConfig, kind: str, split: str, counts: tuple[int, int, int] | None) -> None:
    out = cfg.dataset_dir / kind
    knobs = pipeline._knobs(cfg, kind, confusables=counts is None or counts[1] > 0)
    knobs["tts__phonemes"] = False
    knobs["cache_dir"] = json.dumps(str(BENCH_CACHE))
    knobs["tts__concurrency"] = 8
    knobs["tts__sample_rate"] = TTS_SR
    knobs["tts__speed"] = [0.8, 1.25]
    if counts is not None:
        n_pos, n_conf, n_sent = counts
        prefix = "validation" if split == "validation" else "train"
        knobs[f"splits__{prefix}__n_positive"] = n_pos
        knobs[f"splits__{prefix}__n_adversarial"] = n_conf
        knobs[f"splits__{prefix}__n_speech"] = n_sent
        if split == "validation":
            knobs["splits__validation__n_noise"] = 30
            knobs["splits__validation__real_speech_minutes"] = 0.0
    kv = {k.replace("__", "."): v for k, v in knobs.items()}
    bench_cfg = make_config(cfg.wakeword, None, "small", "build", kv)
    log.info("generating %s set %s -> %s", split, kind, out)
    gen = LocalGenerator(bench_cfg, out)
    stats = gen.run(splits=[split], overwrite=True)
    failed = int((stats or {}).get(split, {}).get("tts_failures", 0))
    if failed:
        raise RuntimeError(f"{failed} TTS clips failed for {split}/{kind}")


def ensure_datasets(cfg: WakeWordConfig) -> list[str]:
    wanted = pipeline._wanted(cfg)
    pending = pipeline.pending_sets(cfg)
    if pending:
        log.info("dataset work: %s", pending)
        for kind, counts in wanted.items():
            if kind in pending:
                generate_split(cfg, kind, "train", counts)
    val = cfg.dataset_dir / "validation"
    if not pipeline._done(val, "validation") or pipeline._config_change(val, cfg) is not None:
        generate_split(cfg, "validation", "validation", (VAL_POS, VAL_ADV, VAL_SENT))
    test = cfg.dataset_dir / "test"
    expected = set(MODEL_NAMES.values())
    stale = (
        not pipeline._done(test, "test")
        or pipeline._config_change(test, cfg) is not None
        or not expected.issubset(dataset_models(test))
    )
    if stale:
        generate_split(cfg, "test", "test", None)
    remaining = pipeline.pending_sets(cfg)
    if remaining:
        raise RuntimeError(f"datasets still incomplete: {remaining}")
    return pipeline.train_datasets(cfg)


def engine_stats() -> dict:
    import pyarrow.parquet as pq

    stats: dict[str, dict] = {}
    for split, dirs in (
        ("train", [DATA / "steered", DATA / "natural"]),
        ("test", [DATA / "test"]),
    ):
        for d in dirs:
            for f in sorted((d / "data").glob("*.parquet")):
                table = pq.read_table(f, columns=["category", "model", "voice_id", "voice_name"])
                cats = table.column("category").to_pylist()
                models = table.column("model").to_pylist()
                vids = table.column("voice_id").to_pylist()
                names = table.column("voice_name").to_pylist()
                for cat, model, vid, name in zip(cats, models, vids, names):
                    if not model:
                        continue
                    key = model.replace("local/", "")
                    s = stats.setdefault(
                        key,
                        {
                            "model": model,
                            "voice_ids": set(),
                            "positive_voice_ids": set(),
                            "positive_voice_names": {},
                            "positive_clips": {"train": 0, "test": 0},
                            "all_clips": {"train": 0, "test": 0},
                        },
                    )
                    s["voice_ids"].add(vid)
                    s["all_clips"][split] += 1
                    if cat == "positive":
                        s["positive_voice_ids"].add(vid)
                        s["positive_voice_names"][vid] = name
                        s["positive_clips"][split] += 1
    out = {}
    for key, s in sorted(stats.items()):
        out[key] = {
            "model": s["model"],
            "voices_total": len(s["voice_ids"]),
            "positive_voices": len(s["positive_voice_ids"]),
            "positive_voice_names": sorted(
                s["positive_voice_names"].get(v, v) for v in s["positive_voice_ids"]
            ),
            "positive_clips_train": s["positive_clips"]["train"],
            "positive_clips_test": s["positive_clips"]["test"],
            "all_clips_train": s["all_clips"]["train"],
            "all_clips_test": s["all_clips"]["test"],
        }
    return out


def build_validation_windows(val_dir: Path, split: str = "validation"):
    import torch
    from livekit_wakeword_bench.dataset import decode_audio, load_bench
    import soxr

    ds = load_bench(str(val_dir), split=split)
    W = 40960
    SR = 16000
    rng = np.random.default_rng(1234)
    xs = []
    ys = []
    pe_t = W - int(0.5 * SR)
    for row in ds:
        cat = row["category"]
        if cat not in ("positive", "adversarial", "speech"):
            continue
        audio, sr = decode_audio(row["audio"])
        audio = audio.astype(np.float32)
        if sr != SR:
            audio = soxr.resample(audio, sr, SR).astype(np.float32)
        pcm = (np.clip(audio, -1.0, 1.0) * 32767).astype(np.int16)
        if cat == "positive":
            off = row.get("phrase_offset_s")
            end = (
                int(float(off) * SR)
                if off is not None and off == off
                else len(pcm)
            )
            end = max(0, min(len(pcm), end))
            start_in = end - pe_t
            x = np.zeros(W, np.int16)
            src_start = max(0, start_in)
            src_end = min(len(pcm), start_in + W)
            dst = src_start - start_in
            if src_end > src_start:
                x[dst : dst + src_end - src_start] = pcm[src_start:src_end]
            xs.append(x)
            ys.append(1)
        else:
            if len(pcm) <= W:
                x = np.zeros(W, np.int16)
                x[: len(pcm)] = pcm
                xs.append(x)
                ys.append(0)
            else:
                for _ in range(2):
                    st = int(rng.integers(0, len(pcm) - W + 1))
                    xs.append(pcm[st : st + W].copy())
                    ys.append(0)
    log.info(
        "validation windows: %d pos, %d neg",
        sum(ys),
        len(ys) - sum(ys),
    )
    return torch.from_numpy(np.stack(xs)), np.asarray(ys, dtype=np.int64)


def eval_wake_set(model_path: Path, thresholds: list[float]) -> dict | None:
    import soundfile as sf
    import soxr
    import torch
    from livekit.wakeword import WakeWordModel

    base_dir = Path.home() / ".local/share/lupa/eval/wake"
    manifest_path = base_dir / "manifest.json"
    if not manifest_path.exists():
        return None
    items = json.loads(manifest_path.read_text()).get("items", [])
    audio_cache = {}
    for item in items:
        wav, sr = sf.read(base_dir / item["file"], dtype="float32", always_2d=True)
        x = wav.mean(axis=1)
        if sr != 16000:
            x = soxr.resample(x, sr, 16000).astype(np.float32)
        audio_cache[item["file"]] = x
    results = {}
    for thr in sorted({round(float(t), 4) for t in thresholds}):
        model = WakeWordModel(models=[str(model_path)], sample_rate=16000)
        positives = detected = 0
        negative_items = 0
        negative_hits = 0
        negative_seconds = 0.0
        for item in items:
            x = audio_cache[item["file"]]
            model.reset()
            hit = False
            for start in range(0, len(x), 640):
                chunk = x[start : start + 640]
                if len(chunk) < 640:
                    buf = np.zeros(640, dtype=np.float32)
                    buf[: len(chunk)] = chunk
                    chunk = buf
                score = model.predict(chunk)["hey_lupa"]
                if score >= thr:
                    hit = True
                    model.reset()
                    if item["kind"] == "pos":
                        break
                    negative_hits += 1
            if item["kind"] == "pos":
                positives += 1
                detected += int(hit)
            else:
                negative_items += 1
                negative_seconds += float(item.get("seconds", len(x) / 16000))
        hours = negative_seconds / 3600.0
        results[str(thr)] = {
            "recall": detected / positives if positives else None,
            "fa_per_hour": negative_hits / hours if hours > 0 else None,
            "detected": detected,
            "positives": positives,
            "negative_hits": negative_hits,
            "negative_items": negative_items,
            "negative_hours": round(hours, 4),
        }
    return results


def main() -> None:
    WORK.mkdir(parents=True, exist_ok=True)
    OUT_DIR.mkdir(parents=True, exist_ok=True)
    CACHE.mkdir(parents=True, exist_ok=True)
    BENCH_CACHE.mkdir(parents=True, exist_ok=True)
    ensure_weights()
    install_local_voices()
    cfg = make_local_config()
    log.info(
        "voices: %d (%d piper), steps: %d, clips: %d, sentences: %d",
        len(VOICES),
        len(PIPER_MAP),
        STEPS,
        N_POS,
        N_SENT,
    )
    datasets = ensure_datasets(cfg)
    val_x, val_y = build_validation_windows(cfg.dataset_dir / "validation")
    PIPER_CACHE.clear()
    gc.collect()
    log.info("training on %s", datasets)
    import torch

    torch.set_num_threads(4)
    import early_stop
    import livekit.wakeword_train.loop as loop
    from dataclasses import replace

    original_aug = loop.default_aug

    def strong_default_aug(det):
        base = original_aug(det)
        return replace(
            base,
            p_rir=0.7,
            p_noise=0.95,
            snr_db=(-8.0, 25.0),
            p_babble=0.25,
            p_eq=0.45,
            p_bandlimit=0.4,
            p_clip=0.06,
            p_codec=0.35,
            p_highpass=0.4,
            p_quiet=0.2,
            p_device_noise=0.6,
            device_noise_dbfs=(-95.0, -60.0),
            quantize=True,
            party_talkers=(2, 5),
            party_sir_db=(3.0, 12.0),
        )

    loop.default_aug = strong_default_aug
    pipeline.STANDARD_P_PARTY = 0.45
    early_stop.set_validation(val_x, val_y)
    original_train = early_stop.train

    def low_memory_train(det, dataset, train_cfg, *args, **kwargs):
        train_cfg.workers = 2
        return original_train(det, dataset, train_cfg, *args, **kwargs)

    loop.train = low_memory_train
    t0 = time.time()
    model_path = pipeline.run_train(cfg, type="standard")
    train_s = time.time() - t0
    log.info("trained %s in %.1fs", model_path, train_s)
    dest = OUT_DIR / "hey_lupa.onnx"
    if model_path.resolve() != dest.resolve():
        shutil.copy2(model_path, dest)
    log.info("evaluating %s", dest)
    t1 = time.time()
    summary = pipeline.run_eval(cfg, model_path=dest, workers=2)
    eval_s = time.time() - t1
    rec_thr = (
        summary.get("at_target_fpph", {}).get("fpph<=0.5", {}).get("threshold", 0.5)
    )
    log.info("evaluating eval crate wake set at 0.5 and %.2f", rec_thr)
    wake_eval = eval_wake_set(dest, [0.5, float(rec_thr)])
    result = {
        "model": str(dest),
        "size_bytes": dest.stat().st_size,
        "train_seconds": round(train_s, 1),
        "eval_seconds": round(eval_s, 1),
        "eval": summary,
        "eval_wake_set": wake_eval,
        "engines": engine_stats(),
        "provenance": str(PROMPTS_DIR / "vctk" / "provenance.json"),
    }
    (WORK / "eval.json").write_text(json.dumps(result, indent=2, default=str) + "\n")
    print(json.dumps(result, indent=2, default=str))


if __name__ == "__main__":
    main()
