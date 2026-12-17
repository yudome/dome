import json
import os
import time
from pathlib import Path

import numpy as np
import requests
import soundfile as sf
import soxr

DATASET = "sanchit-gandhi/vctk"
CORPUS = "CSTR VCTK Corpus"
LICENSE = "CC-BY-4.0"
LICENSE_URL = "https://creativecommons.org/licenses/by/4.0/"
DATASET_URL = "https://huggingface.co/datasets/sanchit-gandhi/vctk"
TARGET_SR = 24000
N_QWEN = 24
N_CHATTERBOX = 24


def _filter(speaker: str, length: int = 10) -> list[dict]:
    where = f'"speaker_id"=\'{speaker}\''
    url = (
        "https://datasets-server.huggingface.co/filter?dataset="
        f"{requests.utils.quote(DATASET, safe='')}&config=default&split=train"
        f"&where={requests.utils.quote(where, safe='')}&offset=0&length={length}"
    )
    for attempt in range(4):
        try:
            r = requests.get(url, timeout=30)
            if r.status_code == 200:
                return [{"row_idx": x.get("row_idx"), **x["row"]} for x in r.json().get("rows", [])]
            if r.status_code == 404:
                return []
        except Exception:
            pass
        time.sleep(1.5 * (attempt + 1))
    return []


def _download(url: str, dest: Path) -> None:
    r = requests.get(url, timeout=60)
    r.raise_for_status()
    dest.write_bytes(r.content)


def ensure_vctk_prompts(root: Path) -> list[dict]:
    root = Path(root)
    out = root / "prompts" / "vctk"
    manifest_path = out / "provenance.json"
    if manifest_path.exists():
        try:
            data = json.loads(manifest_path.read_text())
            if len(data) == N_QWEN + N_CHATTERBOX and all(
                Path(d["prompt_wav"]).exists() for d in data
            ):
                return data
        except Exception:
            pass
    out.mkdir(parents=True, exist_ok=True)
    chosen: list[dict] = []
    for num in range(225, 377):
        if len(chosen) >= N_QWEN + N_CHATTERBOX:
            break
        speaker = f"p{num}"
        rows = _filter(speaker)
        if not rows:
            continue
        ref_parts: list[np.ndarray] = []
        used = []
        total_s = 0.0
        seen_text: set[str] = set()
        mic1_rows = [r for r in rows if "mic1" in str(r.get("file", ""))]
        ordered_rows = mic1_rows + [r for r in rows if r not in mic1_rows]
        for row in ordered_rows:
            text_id = str(row.get("text_id"))
            if text_id in seen_text:
                continue
            src = row["audio"][0]["src"]
            dest = out / speaker / f"{row['text_id']}.flac"
            dest.parent.mkdir(parents=True, exist_ok=True)
            try:
                if not dest.exists():
                    _download(src, dest)
                audio, sr = sf.read(dest, dtype="float32", always_2d=True)
                audio = audio.mean(1)
                if sr != TARGET_SR:
                    audio = soxr.resample(audio, sr, TARGET_SR).astype(np.float32)
            except Exception:
                continue
            seen_text.add(text_id)
            used.append(
                {
                    "row_idx": row.get("row_idx"),
                    "file": row.get("file"),
                    "text_id": row.get("text_id"),
                    "text": row.get("text"),
                    "audio_url": src,
                }
            )
            ref_parts.append(audio)
            total_s += len(audio) / TARGET_SR
            if total_s >= 6.0:
                break
        if total_s < 5.5:
            continue
        gap = np.zeros(int(0.15 * TARGET_SR), dtype=np.float32)
        merged = []
        for i, a in enumerate(ref_parts):
            if i:
                merged.append(gap)
            merged.append(a)
        wav = np.concatenate(merged)
        peak = float(np.abs(wav).max())
        if peak > 0:
            wav = wav / peak * 0.9
        prompt_wav = out / f"{speaker}_ref.wav"
        sf.write(prompt_wav, wav, TARGET_SR, subtype="PCM_16")
        engine = "qwen-base" if len(chosen) < N_QWEN else "chatterbox"
        first = rows[0]
        chosen.append(
            {
                "engine": engine,
                "speaker_id": speaker,
                "name": speaker,
                "gender": first.get("gender") or "unknown",
                "accent": first.get("accent") or "English",
                "region": first.get("region") or "",
                "prompt_wav": str(prompt_wav),
                "prompt_text": " ".join(
                    str(u["text"]).strip() for u in used if u.get("text")
                ),
                "prompt_seconds": round(len(wav) / TARGET_SR, 3),
                "source_dataset": DATASET,
                "corpus": CORPUS,
                "license": LICENSE,
                "license_url": LICENSE_URL,
                "dataset_url": DATASET_URL,
                "utterances": used,
            }
        )
    if len(chosen) != N_QWEN + N_CHATTERBOX:
        raise RuntimeError(
            f"only {len(chosen)} VCTK prompt speakers found, need {N_QWEN + N_CHATTERBOX}"
        )
    manifest_path.write_text(json.dumps(chosen, indent=2) + "\n")
    return chosen
