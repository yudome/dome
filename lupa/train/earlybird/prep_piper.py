import argparse
import os
import sys
from pathlib import Path

HERE = os.path.dirname(os.path.abspath(__file__))
LUPA_DATA = Path(os.environ.get("LUPA_DATA", str(Path.home() / "lupa-data")))

VOICES = ["en_GB-vctk-medium", "en_US-libritts_r-medium"]
SHARED = {
    "en_GB-vctk-medium": str(LUPA_DATA / "train" / "piper" / "en" / "en_GB" / "vctk" / "medium" / "en_GB-vctk-medium"),
    "en_US-libritts_r-medium": str(LUPA_DATA / "train" / "piper" / "en" / "en_US" / "libritts_r" / "medium" / "en_US-libritts_r-medium"),
}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("out", default=os.path.join(HERE, "piper_voices"), nargs="?")
    a = ap.parse_args()
    import shutil
    from piper_tts.download_voices import download_voice
    import onnx
    from piper_tts.patch_voice_with_alignment import add_alignment_output
    os.makedirs(a.out, exist_ok=True)
    for name in VOICES:
        dst = os.path.join(a.out, name)
        if not os.path.exists(dst + ".onnx"):
            src = SHARED[name]
            if os.path.exists(src + ".onnx") and os.path.exists(src + ".onnx.json"):
                shutil.copy(src + ".onnx", dst + ".onnx")
                shutil.copy(src + ".onnx.json", dst + ".onnx.json")
            else:
                download_voice(name, a.out)
        patched = False
        try:
            m = onnx.load(dst + ".onnx")
            outs = {o.name for o in m.graph.output}
            patched = any("Ceil" in o for o in outs)
        except Exception:
            pass
        if not patched:
            m = onnx.load(dst + ".onnx")
            t = add_alignment_output(m)
            onnx.save(m, dst + ".onnx")
            print(f"{name}: patched alignment output {t}")
        print(f"{name}: ready")


if __name__ == "__main__":
    main()
