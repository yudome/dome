import json
import os
import sys

import transcribe_cpp

RATE = 16000


def load(path):
    transcribe_cpp.set_log_callback(None)
    model = transcribe_cpp.Model(path)
    if model.device.device_type == "cpu":
        raise RuntimeError("no GPU for the speech model")
    voice = transcribe_cpp.Model(os.path.join(os.path.dirname(path), "silero-vad-v6.2-F32.gguf"), backend="cpu")
    return model.session(n_threads=2), voice.vad_session(n_threads=1)


def answer(model, voice, ask, audio):
    if ask["do"] == "spans":
        return {"spans": [[s.start_sample / RATE, s.end_sample / RATE] for s in voice.run(audio).segments]}
    words = [w for w in ask["words"].split(", ") if w]
    said = model.run(audio, timestamps="none", vocabulary=words or None).text
    return {"text": " ".join(said.split()), "lang": "" if ask["lang"] == "auto" else ask["lang"]}


def main():
    def say(value):
        print(json.dumps(value), flush=True)

    try:
        model, voice = load(sys.argv[1])
        model.run(bytes(RATE * 4), timestamps="none")
    except Exception as error:
        return say({"error": str(error)})
    say({})
    while line := sys.stdin.buffer.readline():
        ask = json.loads(line)
        audio = sys.stdin.buffer.read(ask["n"] * 4)
        try:
            say(answer(model, voice, ask, audio))
        except Exception as error:
            say({"error": str(error)})


main()
