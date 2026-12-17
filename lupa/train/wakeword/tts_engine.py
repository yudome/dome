import hashlib
import json
import os
import sys
import time
from pathlib import Path

import numpy as np
import soundfile as sf
import soxr
import torch

SR = 24000
BATCH = 8


def save_audio(path: Path, audio, sr: int, speed: float = 1.0) -> None:
    wav = np.asarray(audio, dtype=np.float32)
    if wav.ndim > 1:
        wav = wav.mean(axis=0 if wav.shape[0] <= 2 else -1)
    wav = wav.reshape(-1)
    if sr != SR:
        wav = soxr.resample(wav, sr, SR).astype(np.float32)
    speed = max(0.5, min(1.5, float(speed)))
    if abs(speed - 1.0) > 1e-3 and len(wav) > 1:
        n = max(1, int(round(len(wav) / speed)))
        wav = np.interp(np.linspace(0, len(wav) - 1, n), np.arange(len(wav)), wav).astype(
            np.float32
        )
    if len(wav) < int(0.15 * SR):
        raise RuntimeError(f"audio too short: {len(wav)} samples")
    peak = float(np.abs(wav).max())
    if not np.isfinite(wav).all() or peak < 1e-3:
        raise RuntimeError(f"degenerate audio peak={peak}")
    if peak > 0.9:
        wav = wav / peak * 0.9
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name(f"{path.stem}.{os.getpid()}.tmp.flac")
    sf.write(tmp, wav, SR, format="FLAC", subtype="PCM_16")
    os.replace(tmp, path)


def batch_seed(items: list[dict]) -> int:
    raw = "|".join(sorted(r["path"] for r in items))
    return int(hashlib.sha1(raw.encode()).hexdigest()[:8], 16)


def group_by_voice(requests: list[dict]) -> list[tuple[str, list[dict]]]:
    groups: dict[str, list[dict]] = {}
    for r in requests:
        groups.setdefault(r["voice_id"], []).append(r)
    return [(vid, groups[vid]) for vid in sorted(groups)]


def report(mode: str, done: int, total: int, t0: float, failed: list, force: bool = False) -> None:
    if force or done % 10 == 0 or done == total:
        print(
            f"[{mode}] {done}/{total} elapsed={time.time()-t0:.0f}s "
            f"vram={torch.cuda.max_memory_allocated()/2**30:.2f}G failed={len(failed)}",
            flush=True,
        )


def main() -> int:
    spec_path = Path(sys.argv[1])
    spec = json.loads(spec_path.read_text())
    mode = spec["engine"]
    voices = {v["id"]: v for v in spec["voices"]}
    requests = [r for r in spec["requests"] if not Path(r["path"]).exists()]
    total = len(requests)
    print(f"[{mode}] {total} pending requests", flush=True)
    if not total:
        return 0
    model_dir = spec["model_dir"]
    failed: list[dict] = []
    done = 0
    t0 = time.time()
    if mode in ("qwen-vd", "qwen-base"):
        from qwen_tts import Qwen3TTSModel

        model = Qwen3TTSModel.from_pretrained(
            model_dir, device_map="cuda:0", dtype=torch.bfloat16
        )
        for vid, items in group_by_voice(requests):
            v = voices[vid]
            if mode == "qwen-base":
                prompt = model.create_voice_clone_prompt(
                    ref_audio=v["ref_audio"], ref_text=v["ref_text"]
                )
            batch = 1 if mode == "qwen-base" else BATCH
            for start in range(0, len(items), batch):
                chunk = items[start : start + batch]
                try:
                    seed = batch_seed(chunk)
                    torch.manual_seed(seed)
                    torch.cuda.manual_seed_all(seed)
                    texts = [r["text"] for r in chunk]
                    if mode == "qwen-base":
                        wavs, sr = model.generate_voice_clone(
                            text=texts,
                            language=["English"] * len(texts),
                            voice_clone_prompt=prompt,
                        )
                    else:
                        wavs, sr = model.generate_voice_design(
                            text=texts,
                            instruct=[v["instruct"]] * len(texts),
                            language="English",
                        )
                    if len(wavs) != len(chunk):
                        raise RuntimeError(f"expected {len(chunk)} wavs, got {len(wavs)}")
                    for r, wav in zip(chunk, wavs):
                        save_audio(
                            Path(r["path"]), wav, sr, speed=float(r.get("speed", 1.0))
                        )
                        done += 1
                except Exception as e:
                    for r in chunk:
                        if not Path(r["path"]).exists():
                            failed.append(
                                {"voice": r["voice_id"], "text": r["text"], "error": repr(e)}
                            )
                    print(f"[{mode}] FAIL batch {vid}: {e!r}", flush=True)
                    done += len(chunk)
                report(mode, done, total, t0, failed)
    elif mode == "zonos":
        from transformers import AutoModel

        model = AutoModel.from_pretrained(
            model_dir, trust_remote_code=True, dtype=torch.bfloat16
        ).to("cuda")
        for r in requests:
            try:
                v = voices[r["voice_id"]]
                torch.manual_seed(int(r["seed"]))
                torch.cuda.manual_seed_all(int(r["seed"]))
                out = model.generate(r["text"], voice=v["voice"], seed=int(r["seed"]))
                wav = out.waveform
                if hasattr(wav, "detach"):
                    wav = wav.detach().float().cpu().numpy()
                save_audio(
                    Path(r["path"]), wav, int(out.sampling_rate), speed=float(r.get("speed", 1.0))
                )
            except Exception as e:
                failed.append({"voice": r["voice_id"], "text": r["text"], "error": repr(e)})
                print(f"[{mode}] FAIL {r['voice_id']}: {e!r}", flush=True)
            done += 1
            report(mode, done, total, t0, failed)
    elif mode == "chatterbox":
        from chatterbox.tts_turbo import ChatterboxTurboTTS

        model = ChatterboxTurboTTS.from_local(model_dir, device="cuda")
        current = None
        for vid, items in group_by_voice(requests):
            v = voices[vid]
            if vid != current:
                model.prepare_conditionals(
                    v["ref_audio"], exaggeration=0.0, norm_loudness=False
                )
                current = vid
            for r in items:
                try:
                    torch.manual_seed(int(r["seed"]))
                    torch.cuda.manual_seed_all(int(r["seed"]))
                    wav = model.generate(r["text"])
                    if hasattr(wav, "detach"):
                        wav = wav.detach().float().cpu().numpy()
                    save_audio(
                        Path(r["path"]),
                        np.asarray(wav).reshape(-1),
                        int(model.sr),
                        speed=float(r.get("speed", 1.0)),
                    )
                except Exception as e:
                    failed.append({"voice": r["voice_id"], "text": r["text"], "error": repr(e)})
                    print(f"[{mode}] FAIL {vid}: {e!r}", flush=True)
                done += 1
                report(mode, done, total, t0, failed)
    else:
        raise RuntimeError(f"unknown engine {mode}")
    if failed:
        print(f"[{mode}] failed {len(failed)}/{total}: {failed[:3]}", flush=True)
        return 1
    print(f"[{mode}] done {total} in {time.time()-t0:.1f}s", flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
