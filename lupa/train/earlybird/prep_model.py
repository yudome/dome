import argparse
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("out")
    ap.add_argument("--repo", default="sahilmahendrakar/Earlybird-29M")
    a = ap.parse_args()
    if os.path.exists(f"{a.out}/config.json"):
        print(f"stock model already at {a.out}")
        return
    from earlybird import Earlybird
    eb = Earlybird.from_pretrained(a.repo)
    os.makedirs(a.out, exist_ok=True)
    eb.model.save_pretrained(a.out)
    eb.tok.save_pretrained(a.out)
    print(f"unpacked {sum(p.numel() for p in eb.model.parameters()):,} parameters to {a.out}")


if __name__ == "__main__":
    main()
