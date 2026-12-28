#!/usr/bin/env python3
import os
import shutil
import subprocess
import tempfile
from pathlib import Path

import sys
sys.path.insert(0, str(Path(__file__).resolve().parent))
from common import root


def ffmpeg(args):
    subprocess.run(["ffmpeg", "-loglevel", "error", "-y", *args], check=True)


def media(directory):
    directory.mkdir(parents=True, exist_ok=True)
    video, music, plain = directory / "video", directory / "music", directory / "plain"
    video.mkdir(exist_ok=True)
    music.mkdir(exist_ok=True)
    plain.mkdir(exist_ok=True)
    (video / "en.srt").write_text("1\n00:00:01,000 --> 00:00:20,000\nHello from English subs\n")
    (video / "fr.srt").write_text("1\n00:00:01,000 --> 00:00:20,000\nBonjour sous-titres\n")
    ffmpeg([
        "-f", "lavfi", "-i", "testsrc2=size=1280x720:rate=30:duration=40",
        "-f", "lavfi", "-i", "sine=frequency=440:duration=40",
        "-i", str(video / "en.srt"), "-i", str(video / "fr.srt"),
        "-map", "0", "-map", "1", "-map", "2", "-map", "3",
        "-c:v", "libx264", "-pix_fmt", "yuv420p", "-g", "30", "-c:a", "aac", "-c:s", "srt",
        "-metadata:s:s:0", "language=eng", "-metadata:s:s:0", "title=English",
        "-metadata:s:s:1", "language=fra", str(video / "ep1.mkv"),
    ])
    ffmpeg([
        "-f", "lavfi", "-i", "testsrc=size=1920x1080:rate=24:duration=20",
        "-f", "lavfi", "-i", "sine=frequency=330:duration=20",
        "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", str(video / "ep2.mp4"),
    ])
    ffmpeg([
        "-f", "lavfi", "-i", "sine=frequency=520:duration=60",
        "-metadata", "title=Plain Song", "-c:a", "libmp3lame", str(plain / "song.mp3"),
    ])
    cover = directory / "cover.png"
    ffmpeg(["-f", "lavfi", "-i", "mandelbrot=size=600x600:rate=1", "-frames:v", "1", str(cover)])
    ffmpeg([
        "-f", "lavfi", "-i", "sine=frequency=260:duration=90", "-i", str(cover),
        "-map", "0", "-map", "1", "-c:a", "libmp3lame", "-c:v", "mjpeg",
        "-disposition:v", "attached_pic", "-metadata", "title=Cover Song", str(music / "cover_song.mp3"),
    ])
    images = directory / "images"
    images.mkdir(exist_ok=True)
    shutil.move(str(cover), str(images / "still.png"))
    return directory


def stage(workspace):
    srcdir = os.environ.get("TEST_SRCDIR")
    ws = os.environ.get("TEST_WORKSPACE")
    dirs = []
    if srcdir and ws:
        dirs.append(Path(srcdir) / ws)
    dirs.append(workspace)
    for base in dirs:
        binary = base / "apps/oculus/oculus"
        scripts = base / "apps/oculus/tests/ui"
        if binary.is_file() and scripts.is_dir():
            return binary, scripts
    return workspace / "target/bin/apps/oculus/oculus", workspace / "apps/oculus/tests/ui"


def main():
    workspace = root()
    binary, scripts = stage(workspace)
    tmp = Path(tempfile.mkdtemp(prefix="oculus-ui-"))
    try:
        media_dir = media(tmp / "testmedia")
        shots = tmp / "shots"
        shots.mkdir()
        env = os.environ.copy()
        env["MEDIA"] = str(media_dir)
        env["SHOTS"] = str(shots)
        env.setdefault("SDL_VIDEODRIVER", "offscreen")
        env.setdefault("SDL_AUDIODRIVER", "dummy")
        failed = []
        scripts = sorted(scripts.glob("*.txt"))
        for script in scripts:
            print("ui " + script.name)
            result = subprocess.run([binary, "--drive", script], env=env)
            if result.returncode != 0:
                failed.append(script.name)
        print("shots in " + str(shots))
        if failed:
            raise SystemExit("ui scenarios failed: " + " ".join(failed))
    finally:
        if os.environ.get("KEEP_SHOTS") is None:
            shutil.rmtree(tmp, ignore_errors=True)


if __name__ == "__main__":
    main()
