import concurrent.futures
import json
import os
import sys
import time
import urllib.request
from pathlib import Path

LUPA_DATA = Path(os.environ.get("LUPA_DATA", str(Path.home() / "lupa-data"))).expanduser()
ROOT = LUPA_DATA / "train" / "gemma"
HF = "https://huggingface.co"
SOURCES = ROOT / "data" / "raw"


def head_size(url):
    req = urllib.request.Request(url, method="HEAD", headers={"User-Agent": "lupa-train"})
    with urllib.request.urlopen(req, timeout=60) as r:
        return int(r.headers.get("Content-Length", "0"))


def fetch_chunk(url, start, end, attempts=5):
    for attempt in range(attempts):
        try:
            req = urllib.request.Request(url, headers={"Range": f"bytes={start}-{end}", "User-Agent": "lupa-train"})
            with urllib.request.urlopen(req, timeout=180) as r:
                data = r.read()
            if len(data) != end - start + 1:
                raise IOError(f"short read {len(data)} != {end - start + 1}")
            return start, data
        except Exception:
            if attempt == attempts - 1:
                raise
            time.sleep(1 + attempt)


def download(url, dest, workers=6, chunk=8 * 1024 * 1024):
    dest = Path(dest)
    dest.parent.mkdir(parents=True, exist_ok=True)
    size = head_size(url)
    if dest.exists() and dest.stat().st_size == size:
        print(f"skip {dest} {size}", flush=True)
        return dest
    parts = dest.with_suffix(dest.suffix + ".chunks")
    parts.mkdir(parents=True, exist_ok=True)
    ranges = []
    for start in range(0, size, chunk):
        ranges.append((start, min(size - 1, start + chunk - 1)))
    todo = [(a, b) for a, b in ranges if not (parts / str(a)).exists() or (parts / str(a)).stat().st_size != b - a + 1]
    t0 = time.time()
    done = sum((parts / str(a)).stat().st_size for a, b in ranges if (parts / str(a)).exists())
    if todo:
        with concurrent.futures.ThreadPoolExecutor(workers) as ex:
            it = iter(todo)
            pending = {}
            for _ in range(workers * 2):
                try:
                    a, b = next(it)
                except StopIteration:
                    break
                pending[ex.submit(fetch_chunk, url, a, b)] = (a, b)
            while pending:
                done_set, _ = concurrent.futures.wait(pending, return_when=concurrent.futures.FIRST_COMPLETED)
                for fut in done_set:
                    a, b = pending.pop(fut)
                    _, data = fut.result()
                    tp = parts / f"{a}.tmp"
                    tp.write_bytes(data)
                    tp.replace(parts / str(a))
                    done += len(data)
                    if done == size or (done // (64 * 1024 * 1024)) != ((done - len(data)) // (64 * 1024 * 1024)):
                        rate = done / max(0.1, time.time() - t0) / 1e6
                        print(f"{dest.name}: {done/1e6:.0f}/{size/1e6:.0f}MB {rate:.1f}MB/s", flush=True)
                    try:
                        na, nb = next(it)
                        pending[ex.submit(fetch_chunk, url, na, nb)] = (na, nb)
                    except StopIteration:
                        pass
    tmp = dest.with_suffix(dest.suffix + ".part")
    with open(tmp, "wb") as out:
        for a, b in ranges:
            out.write((parts / str(a)).read_bytes())
    tmp.replace(dest)
    for a, b in ranges:
        (parts / str(a)).unlink(missing_ok=True)
    parts.rmdir()
    print(f"done {dest} {size} in {time.time()-t0:.1f}s", flush=True)
    return dest


def hf_file(repo, path, local, repo_type="datasets"):
    if repo_type == "model":
        url = f"{HF}/{repo}/resolve/main/{path}"
    else:
        url = f"{HF}/{repo_type}/{repo}/resolve/main/{path}"
    return download(url, local)


def tree_files(repo, prefix="", repo_type="datasets"):
    api = f"https://huggingface.co/api/{repo_type}/{repo}/tree/main?recursive=true"
    req = urllib.request.Request(api, headers={"User-Agent": "lupa-train"})
    data = json.load(urllib.request.urlopen(req, timeout=60))
    return [x for x in data if x["type"] == "file" and x["path"].startswith(prefix)]


def fetch_gemma():
    out = ROOT / "models" / "gemma-4-E2B-it"
    files = ["config.json", "processor_config.json", "tokenizer.json", "tokenizer_config.json", "chat_template.jinja", "generation_config.json", "README.md", "model.safetensors"]
    for name in files:
        hf_file("google/gemma-4-E2B-it", name, out / name, repo_type="model")


def fetch_grounding():
    os_atlas = SOURCES / "os-atlas"
    for name in ["desktop_domain/linux_splited.json", "desktop_domain/macos_splited.json", "desktop_domain/windows_splited.json", "mobile_domain/uibert_raw.json", "mobile_domain/aw_mobile.json", "web_domain/seeclick_web.json"]:
        p = os_atlas / Path(name).name
        if not p.exists():
            hf_file("OS-Copilot/OS-Atlas-data", name, p)
    hf_file("OS-Copilot/OS-Atlas-data", "mobile_domain/UIBert.zip", os_atlas / "UIBert.zip")
    hf_file("OS-Copilot/OS-Atlas-data", "mobile_domain/mobile_images.zip", os_atlas / "mobile_images.zip")
    aria = SOURCES / "aria_ui"
    for name in ["desktop/screenshots_fix.zip", "desktop/aria_ui_desktop_fix_with_instructions.json"]:
        p = aria / Path(name).name
        if not p.exists():
            hf_file("Aria-UI/Aria-UI_Data", name, p)
    showui = SOURCES / "showui_desktop"
    for entry in tree_files("showlab/ShowUI-desktop", "data/"):
        if entry["path"].endswith(".parquet"):
            hf_file("showlab/ShowUI-desktop", entry["path"], showui / Path(entry["path"]).name)


def main():
    which = sys.argv[1] if len(sys.argv) > 1 else "all"
    if which in ("all", "gemma"):
        fetch_gemma()
    if which in ("all", "grounding"):
        fetch_grounding()


if __name__ == "__main__":
    main()
