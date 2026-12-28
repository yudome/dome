#!/usr/bin/env python3
import json
import os
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
from common import root, xdg_cache_home, xdg_data_home

failures = []
passes = 0


def ok(name, detail=""):
    global passes
    passes += 1
    print(f"ok    {name:<22} {detail}")


def fail(name, detail=""):
    failures.append(name)
    print(f"FAIL  {name:<22} {detail}")


def check(name, cond, detail=""):
    if cond:
        ok(name, detail)
    else:
        fail(name, detail)
    return cond


def decode(text):
    try:
        return json.loads(text)
    except Exception:
        return None


def sh(command):
    result = subprocess.run(["sh", "-c", command + " 2>/dev/null; true"], capture_output=True, text=True)
    return result.stdout.strip()


def sh_all(command):
    result = subprocess.run(["sh", "-c", command + " 2>&1; true"], capture_output=True, text=True)
    return (result.stdout + result.stderr).strip()


def skip(name, detail=""):
    print(f"skip  {name:<22} {detail}")


def call(target, method, args=None):
    result = subprocess.run(
        ["yudae", "--json", "call", target, method, json.dumps(args or {})],
        capture_output=True, text=True,
    )
    return decode(result.stdout) or {}


def cmd(target, method, args=None):
    subprocess.run(["yudae", "call", "-q", target, method, json.dumps(args or {})])


def stats():
    return call("wallpaper", "stats") or {}


def state():
    return call("state", "x") or {}


def inks():
    return state().get("ink", {}).get("inks", {})


def pid():
    return sh("pgrep -of 'yudaemond run'")


def gpu_fds():
    p = pid()
    if p == "":
        return -1
    value = sh(f"ls -l /proc/{p}/fd | grep -c /dev/dri")
    try:
        return int(value)
    except ValueError:
        return -1


def gpu_mib():
    p = pid()
    if p == "":
        return 0
    output = sh(f"nvidia-smi | grep ' {p} '")
    import re
    match = re.search(r"(\d+)MiB", output)
    return int(match.group(1)) if match else 0


def idle_gpu(st):
    return st.get("gl") is False and gpu_mib() <= 2


def idle_detail(st):
    return f"gl={str(st.get('gl')).lower()}, gpu memory {gpu_mib()}MiB, device fds {gpu_fds()} (the NVIDIA driver keeps its files open)"


def wait_for(seconds, test):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        if test():
            return True
        time.sleep(0.2)
    return test()


def focused():
    out = sh("hyprctl monitors -j")
    monitors = decode(out)
    if monitors:
        for m in monitors:
            if m.get("focused"):
                return m.get("name", "")
        if monitors:
            return monitors[0].get("name", "")
    return ""


def apply(path, transition="none", output=None):
    cmd("wallpaper", "apply", {"path": path, "transition": transition or "none", "output": output})


def fixtures(directory):
    directory.mkdir(parents=True, exist_ok=True)
    video = directory / "check-1080p30.mp4"
    if not video.is_file():
        subprocess.run([
            "ffmpeg", "-v", "error", "-y",
            "-f", "lavfi", "-i", "testsrc2=size=1920x1080:rate=30",
            "-f", "lavfi", "-i", "sine=frequency=440",
            "-t", "6", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", video,
        ])
    dark, light = directory / "check-dark.png", directory / "check-light.png"
    if not dark.is_file():
        subprocess.run([
            "ffmpeg", "-v", "error", "-y", "-f", "lavfi",
            "-i", "color=c=0x101418:s=2560x1440", "-frames:v", "1", dark,
        ])
    if not light.is_file():
        subprocess.run([
            "ffmpeg", "-v", "error", "-y", "-f", "lavfi",
            "-i", "color=c=0xeae6dc:s=2560x1440", "-frames:v", "1", light,
        ])
    return {"video": str(video), "dark": str(dark), "light": str(light)}


def section_daemon(ctx):
    st = stats()
    check("daemon answers", st.get("running") is True, f"wallpaper.stats running={str(st.get('running')).lower()}")
    awww = sh("pgrep -x awww-daemon")
    if ctx["guest"]:
        skip("no awww", "guest; its desktop scripts come from the host repo")
    else:
        check("no awww", awww == "", "awww-daemon is not running" if awww == "" else f"awww-daemon still runs as pid {awww}")
    shader = sh_all("yudae transition check '" + str(ctx["root"] / "templates" / "_template-transition" / "transition.frag") + "'")
    check("shader check", shader.startswith("ok "), "template compiles on the real driver")


def section_images(ctx):
    out = ctx["output"]
    for transition in ("none", "fade", ctx["plugin"]):
        apply(ctx["f"]["dark"], transition)
        dark_ink = wait_for(4, lambda: inks().get(out) == "#ffffff")
        apply(ctx["f"]["light"], transition)
        light_ink = wait_for(4, lambda: inks().get(out) == "#000000")
        check(f"ink {transition}", dark_ink and light_ink, f"dark image gives white ink, light gives black on {out}")
    time.sleep(1)
    a = stats()
    time.sleep(3)
    b = stats()
    check("idle commits", (b.get("commits", 0) or 0) - (a.get("commits", 0) or 0) == 0, f"{(b.get('commits', 0) or 0) - (a.get('commits', 0) or 0)} commits in 3s")
    check("idle gpu", idle_gpu(b), idle_detail(b))
    share = Path(os.environ.get("XDG_RUNTIME_DIR") or "/run/user/1000") / "yudae-state" / "state.json"
    if ctx["guest"]:
        skip("vm share", "guest; only the host writes it")
    else:
        wait_for(3, lambda: share.is_file())
        body = share.read_text() if share.is_file() else ""
        check("vm share", ctx["f"]["light"] in body, f"{share} names the shown image")


def section_video(ctx):
    cmd("wallpaper", "frame", {"path": ctx["f"]["video"], "t": 5.8})
    apply(ctx["f"]["video"], "fade")
    check("video plays", wait_for(5, lambda: stats().get("video") == "playing"), "wallpaper.stats video=playing")
    time.sleep(0.5)
    a = stats()
    time.sleep(3)
    b = stats()
    rate = ((b.get("presented", 0) or 0) - (a.get("presented", 0) or 0)) / 3
    decoded = ((b.get("decoded", 0) or 0) - (a.get("decoded", 0) or 0)) / 3
    check("video pacing", 27 < rate < 33, f"{rate:.1f} presented/s, {decoded:.1f} decoded/s for a 30 fps video")
    check("video dropped", (b.get("dropped", 0) or 0) - (a.get("dropped", 0) or 0) == 0, f"{(b.get('dropped', 0) or 0) - (a.get('dropped', 0) or 0)} dropped")
    check("video settles", wait_for(12, lambda: stats().get("video") == "still"), "plays once and lands on the still frame")
    c = stats()
    check("settle exact", (c.get("landedErrorMs", 99) or 99) < 34, f"landed {(c.get('landedErrorMs', -1)):.2f} ms from the still frame" if c.get("landedErrorMs") is not None else "landed -1 ms")
    time.sleep(2)
    d = stats()
    time.sleep(3)
    e = stats()
    commits = (e.get("commits", 0) or 0) - (d.get("commits", 0) or 0)
    check("still idle", commits == 0 and idle_gpu(e), f"{commits} commits, " + idle_detail(e))
    share = Path(os.environ.get("XDG_RUNTIME_DIR") or "/run/user/1000") / "yudae-state" / "still.jpg"
    if ctx["guest"]:
        skip("vm share still", "guest; only the host writes it")
    else:
        check("vm share still", wait_for(5, lambda: share.is_file()), str(share))


def section_controls(ctx):
    apply(ctx["f"]["video"], "none")
    wait_for(12, lambda: stats().get("video") == "still")
    cmd("wallpaper", "play")
    check("play", wait_for(3, lambda: stats().get("video") == "playing"), "wallpaper.play ramps up from the still frame")
    time.sleep(1)
    cmd("wallpaper", "pause", True)
    time.sleep(0.5)
    a = stats()
    time.sleep(2)
    b = stats()
    check("pause", b.get("paused") is True and b.get("commits") == a.get("commits") and b.get("decoded") == a.get("decoded"),
          f"paused at {(b.get('position', -1)):.3f}s, {(b.get('commits', 0) or 0) - (a.get('commits', 0) or 0)} commits, {(b.get('decoded', 0) or 0) - (a.get('decoded', 0) or 0)} decodes in 2s")
    cmd("wallpaper", "pause", False)
    time.sleep(0.5)
    c = stats()
    check("resume", c.get("paused") is False and (c.get("position", 0) or 0) >= (b.get("position", 0) or 0), f"resumed at {(c.get('position', -1)):.3f}s")
    cmd("wallpaper", "settle")
    check("settle", wait_for(12, lambda: stats().get("video") == "still"), "wallpaper.settle lands on the still frame")


def section_fullscreen(ctx):
    term = os.environ.get("TERMINAL") or "alacritty"
    apply(ctx["f"]["video"], "none")
    wait_for(12, lambda: stats().get("video") == "still")
    cmd("wallpaper", "play")
    wait_for(3, lambda: stats().get("video") == "playing")
    before = sh("hyprctl clients -j | grep -c '\"address\"'")
    sh(f"hyprctl eval 'hl.dispatch(hl.dsp.exec_cmd(\"{term}\"))'")
    wait_for(5, lambda: sh("hyprctl clients -j | grep -c '\"address\"'") != before)
    time.sleep(0.8)
    sh("hyprctl eval 'hl.dispatch(hl.dsp.window.fullscreen())'")
    paused = wait_for(3, lambda: stats().get("paused") is True)
    check("fullscreen pauses", paused, f"a fullscreen {term} pauses the video")
    sh("hyprctl eval 'hl.dispatch(hl.dsp.window.fullscreen())'")
    resumed = wait_for(3, lambda: stats().get("paused") is False)
    check("windowed resumes", resumed, "leaving fullscreen resumes it")
    sh("hyprctl eval 'hl.dispatch(hl.dsp.window.close())'")
    cmd("wallpaper", "settle")
    wait_for(12, lambda: stats().get("video") == "still")


def section_still(ctx):
    strip = call("wallpaper", "filmstrip", {"path": ctx["f"]["video"]}) or {}
    frames = strip.get("frames") or []
    check("filmstrip", bool(frames) and Path(frames[0].get("thumb", "")).is_file(), f"{len(frames)} keyframe thumbnails")
    preview = call("wallpaper", "preview", {"path": ctx["f"]["video"], "t": 2.5}) or {}
    thumb = preview.get("thumb", "")
    check("preview", bool(thumb) and Path(thumb).is_file(), "exact frame at 2.5s")
    cmd("wallpaper", "frame", {"path": ctx["f"]["video"], "t": 2.5})
    time.sleep(0.5)
    state_home = os.environ.get("XDG_STATE_HOME") or str(Path.home() / ".local/state")
    state_file = Path(state_home) / "yudae" / "wallpaper-videos.json"
    cache = state_file.read_text() if state_file.is_file() else ""
    check("still saved", ctx["f"]["video"] in cache and '"restFrame":2.5' in cache, "restFrame 2.5 in $XDG_STATE_HOME/yudae/wallpaper-videos.json")
    bench = sh_all("yudae bench wallpaper '" + ctx["f"]["video"] + "'")
    print(bench)
    if not ctx["guest"]:
        check("zero copy", "hw=yes zero_copy=yes" in bench, "VA-API frames reach GL without a copy")
    else:
        skip("zero copy", "guest without hardware video decode")
    check("still pick", "still pick" in bench, "the analyser picks a frame")
    check("audio", re.search(r"audio \d+ frames in 1s, 0 after cork", bench) is not None, "PipeWire stream plays and corks (inaudible volume)")


def section_outputs(ctx):
    apply(ctx["f"]["light"], "none")
    wait_for(4, lambda: inks().get(ctx["output"]) == "#000000")
    sh("hyprctl output create headless WALLCHECK")
    same = wait_for(6, lambda: inks().get("WALLCHECK") == "#000000")
    check("new output", same, "a hotplugged output gets the wallpaper and its own ink")
    apply(ctx["f"]["dark"], "fade", "WALLCHECK")
    split = wait_for(5, lambda: inks().get("WALLCHECK") == "#ffffff" and inks().get(ctx["output"]) == "#000000")
    check("per output ink", split, "different wallpapers keep separate inks")
    sh("hyprctl output remove WALLCHECK")
    check("output gone", wait_for(4, lambda: inks().get("WALLCHECK") is None), "a removed output drops its ink")


SECTIONS = {
    "daemon": section_daemon,
    "images": section_images,
    "video": section_video,
    "controls": section_controls,
    "fullscreen": section_fullscreen,
    "still": section_still,
    "outputs": section_outputs,
}
ORDER = ["daemon", "images", "video", "controls", "fullscreen", "still", "outputs"]


def main():
    repo = root()
    directory = xdg_cache_home() / "yudae" / "wallpaper-check"
    before = state()
    original = before.get("wallpaper", {}).get("active", "") if isinstance(before.get("wallpaper"), dict) else ""
    data = xdg_data_home() / "yudae" / "plugins" / "wallcheck-wipe"
    data.mkdir(parents=True, exist_ok=True)
    template = repo / "templates" / "_template-transition"
    manifest = (template / "plugin.toml").read_text().replace("_template-transition", "wallcheck-wipe")
    (data / "plugin.toml").write_text(manifest)
    shutil.copyfile(template / "transition.frag", data / "transition.frag")
    ctx = {
        "root": repo,
        "f": fixtures(directory),
        "output": focused(),
        "plugin": "wallcheck-wipe",
        "guest": stats().get("guest") is True,
    }
    print(f"output {ctx['output']}, fixtures in {directory}, original wallpaper {original}")
    wanted = sys.argv[1] if len(sys.argv) > 1 else ""
    names = [wanted] if wanted and wanted != "all" else ORDER
    for name in names:
        section = SECTIONS.get(name)
        if not section:
            raise SystemExit(f"unknown section {name}; one of: all " + " ".join(ORDER))
        print(f"== {name}")
        try:
            section(ctx)
        except Exception as error:
            fail(name, str(error))
    cmd("wallpaper", "pause", False)
    if original:
        apply(original, "fade")
    shutil.rmtree(data, ignore_errors=True)
    print(f"{passes} passed, {len(failures)} failed")
    if failures:
        raise SystemExit("wallpaper check failed: " + ", ".join(failures))


if __name__ == "__main__":
    main()
