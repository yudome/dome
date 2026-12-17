import argparse
import json
import sys


def load(d):
    out = {}
    for name in ("lupa_cmd_test", "libri_test_clean", "libri_test_other"):
        out[name] = json.load(open(f"{d}/{name}.json"))
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("stock")
    ap.add_argument("cand")
    a = ap.parse_args()
    s, c = load(a.stock), load(a.cand)
    rows = []
    ok = True
    cmd_s, cmd_c = s["lupa_cmd_test"], c["lupa_cmd_test"]
    up = cmd_c["exact_match"] > cmd_s["exact_match"]
    ok &= up
    rows.append(("cmd exact up", f"{cmd_s['exact_match']:.2f} -> {cmd_c['exact_match']:.2f}", up))
    for name in ("libri_test_clean", "libri_test_other"):
        d = c[name]["wer"] - s[name]["wer"]
        good = d <= 0.5 + 1e-9
        ok &= good
        rows.append((f"{name} WER no worse +0.5", f"{s[name]['wer']:.2f} -> {c[name]['wer']:.2f} ({d:+.2f})", good))
    ear = cmd_c["first_med_ms"] <= cmd_s["first_med_ms"]
    ok &= ear
    rows.append(("cmd median word emission earlier or equal", f"{cmd_s['first_med_ms']:+.0f} -> {cmd_c['first_med_ms']:+.0f} ms", ear))
    ear2 = cmd_c["stable_med_ms"] <= cmd_s["stable_med_ms"]
    ok &= ear2
    rows.append(("cmd stable median earlier or equal", f"{cmd_s['stable_med_ms']:+.0f} -> {cmd_c['stable_med_ms']:+.0f} ms", ear2))
    for name, val, good in rows:
        print(f"{'PASS' if good else 'FAIL'} {name}: {val}")
    print("GATE " + ("PASS" if ok else "FAIL"))
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
