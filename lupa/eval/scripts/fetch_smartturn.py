#!/usr/bin/env python3
import hashlib
import json
import shutil
import subprocess
import sys
import time
import urllib.request
import wave
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "train"))
import paths

DATASET = "pipecat-ai/smart-turn-data-v3.2-test"
BASE = (
    "https://datasets-server.huggingface.co/rows"
    f"?dataset={DATASET}&config=default&split=train"
)
UA = {"User-Agent": "lupa-eval-smartturn/0.1"}
TARGET = 100
VERSION = 2


def rows_page(offset):
    req = urllib.request.Request(
        f"{BASE}&offset={offset}&length=100", headers=UA
    )
    for attempt in range(4):
        try:
            with urllib.request.urlopen(req, timeout=120) as response:
                return json.load(response)["rows"]
        except Exception:
            if attempt == 3:
                raise
            time.sleep(1 + attempt)
    return []


def select(rows):
    complete = [row["row"] for row in rows if row["row"]["endpoint_bool"]]
    incomplete = [row["row"] for row in rows if not row["row"]["endpoint_bool"]]
    if len(complete) < TARGET or len(incomplete) < TARGET:
        return None, None

    def pick(group):
        step = len(group) / TARGET
        return [group[int(index * step)] for index in range(TARGET)]

    return pick(complete), pick(incomplete)


def sha256_file(path):
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        while True:
            chunk = handle.read(1024 * 1024)
            if not chunk:
                break
            digest.update(chunk)
    return digest.hexdigest()


def main():
    out = paths.eval() / "smartturn"
    rows = []
    offset = 0
    while True:
        page = rows_page(offset)
        if not page:
            raise SystemExit(f"datasets-server returned no rows at offset {offset}")
        rows.extend(page)
        complete, incomplete = select(rows)
        offset += 100
        if complete is not None:
            break
        if offset > 3000:
            raise SystemExit("too many rows fetched")
    if out.exists():
        shutil.rmtree(out)
    out.mkdir(parents=True)
    items = []
    for label, group in (("complete", complete), ("incomplete", incomplete)):
        for index, row in enumerate(group):
            src = row["audio"][0]["src"]
            flac = out / f"{label}_{index:03d}.flac"
            wav = out / f"{label}_{index:03d}.wav"
            req = urllib.request.Request(src, headers=UA)
            with urllib.request.urlopen(req, timeout=120) as response:
                flac.write_bytes(response.read())
            subprocess.run(
                [
                    "ffmpeg",
                    "-v",
                    "error",
                    "-y",
                    "-i",
                    str(flac),
                    "-ac",
                    "1",
                    "-ar",
                    "16000",
                    str(wav),
                ],
                check=True,
            )
            flac.unlink()
            with wave.open(str(wav)) as handle:
                seconds = handle.getnframes() / handle.getframerate()
            items.append(
                {
                    "id": f"smartturn-{label}-{index:03d}",
                    "split": "test",
                    "label": label,
                    "file": wav.name,
                    "seconds": seconds,
                    "source": f"smartturn-v3.2-test:{row['dataset']}:{row['id']}",
                    "language": row.get("language") or "",
                    "sha256": sha256_file(wav),
                }
            )
    manifest = {"version": VERSION, "items": items}
    manifest_path = out / "manifest.json"
    manifest_path.write_text(json.dumps(manifest, indent=2) + "\n")
    hashes = []
    for path in sorted([manifest_path, *sorted(out.glob("*.wav"))]):
        hashes.append(
            {
                "path": str(path),
                "relative": str(path.relative_to(out)),
                "sha256": sha256_file(path),
            }
        )
    (out / "data-sha256.jsonl").write_text(
        "\n".join(json.dumps(row, separators=(",", ":")) for row in hashes) + "\n"
    )
    (out / "PROVENANCE.md").write_text(
        "# SmartTurn evaluation data provenance\n\n"
        "Downloaded by `lupa/eval/scripts/fetch_smartturn.py`; no data is committed to git.\n\n"
        "| Dataset | Source | Licence | Items | Local path |\n"
        "|---|---|---|---:|---|\n"
        f"| SmartTurn v3.2 test | https://huggingface.co/datasets/{DATASET} | CC-BY-4.0 | "
        f"{len(items)} | `{out}` |\n\n"
        f"Fetched: {time.strftime('%Y-%m-%d')}\n\n"
        "Balanced deterministic subset: 100 complete and 100 incomplete clips from the public test split, "
        "decoded to 16 kHz mono WAV. `data-sha256.jsonl` lists hashes for `manifest.json` and every WAV.\n"
    )
    print(f"smartturn: wrote {len(items)} items to {out}", flush=True)


if __name__ == "__main__":
    main()
