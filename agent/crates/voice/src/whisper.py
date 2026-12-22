import ctypes
import json
import sys
from pathlib import Path

for library in Path(sys.prefix).glob("lib/python*/site-packages/nvidia/cublas/lib/libcublas.so.12"):
    ctypes.CDLL(str(library), ctypes.RTLD_GLOBAL)

import ctranslate2
import numpy as np
from faster_whisper import WhisperModel
from faster_whisper.vad import get_speech_timestamps

RATE = 16000


class Model(WhisperModel):
    tags = []

    def get_prompt(self, tokenizer, previous_tokens, **rest):
        return self.tags + super().get_prompt(tokenizer, [] if self.tags else previous_tokens, **rest)


def load(path):
    if not ctranslate2.get_cuda_device_count():
        raise RuntimeError("no NVIDIA GPU for the speech model")
    model = Model(path, device="cuda", compute_type="int8_float16", local_files_only=True)
    tags = [model.hf_tokenizer.token_to_id(f"[intended_{i}]") for i in range(1, 6)]
    model.tags = tags if None not in tags else []
    return model


def language(model, audio, ask):
    if ask["lang"] not in ("", "auto"):
        return ask["lang"]
    best, _, odds = model.detect_language(audio)
    return max((o for o in odds if o[0] in ask["langs"]), key=lambda o: o[1], default=(best, 0))[0]


def answer(model, ask, audio):
    if ask["do"] == "spans":
        return {"spans": [[s["start"] / RATE, s["end"] / RATE] for s in get_speech_timestamps(audio)]}
    lang = language(model, audio, ask)
    parts, _ = model.transcribe(audio, language=lang, beam_size=1, without_timestamps=True, condition_on_previous_text=False, initial_prompt=ask["words"] or None)
    return {"text": " ".join(" ".join(p.text for p in parts if p.no_speech_prob < 0.7).split()), "lang": lang}


def main():
    def say(value):
        print(json.dumps(value), flush=True)

    try:
        model = load(sys.argv[1])
        model.detect_language(np.zeros(RATE, "<f4"))
    except Exception as error:
        return say({"error": str(error)})
    say({})
    while line := sys.stdin.buffer.readline():
        ask = json.loads(line)
        audio = np.frombuffer(sys.stdin.buffer.read(ask["n"] * 4), "<f4")
        try:
            say(answer(model, ask, audio))
        except Exception as error:
            say({"error": str(error)})


main()
