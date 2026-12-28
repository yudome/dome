#!/usr/bin/env python3
import re
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
from common import root


def scan(files):
    words = {}
    declared = {}
    decls = []
    fn_re = re.compile(r"^(\s*[\w_\s-]*?)\s*fn\s+([A-Za-z_][\w]*)\s*[=:(]")
    const_re = re.compile(r"^(\s*[\w_\s-]*?)\s*const\s+([A-Za-z_][\w]*)\s*[=:]")
    var_re = re.compile(r"^(\s*[\w_\s-]*?)\s*var\s+([A-Za-z_][\w]*)\s*[=:]")
    for path, body in files:
        for number, line in enumerate(body.split("\n"), 1):
            name = None
            prefix = ""
            for regex in (fn_re, const_re, var_re):
                match = regex.match(line)
                if match:
                    prefix, name = match.group(1), match.group(2)
                    break
            if name and "export" not in prefix:
                declared[name] = declared.get(name, 0) + 1
                decls.append((name, path, number))
        for word in re.findall(r"[A-Za-z_][\w]*", body):
            words[word] = words.get(word, 0) + 1
    unused = []
    for name, path, line in decls:
        if name != "main" and words.get(name, 0) == declared[name]:
            unused.append((name, path, line))
    return unused


def self_check():
    unused = scan([("a.zig", "pub fn used() void {}\npub fn dead() void {}\nfn caller() void { used(); }\npub fn main() void { caller(); }\n")])
    assert len(unused) == 1 and unused[0][0] == "dead", "dead code scan self-check failed"


def main():
    strict = "--strict" in sys.argv[1:]
    self_check()
    repo = root()
    files = []
    for path in sorted((repo / "daemon" / "src").rglob("*.zig")):
        files.append((str(path.relative_to(repo)), path.read_text()))
    unused = scan(files)
    for name, path, line in unused:
        print(f"{path}:{line}: {name}")
    if unused:
        print(f"{len(unused)} unused declaration{'s' if len(unused) != 1 else ''}")
        if strict:
            raise SystemExit("unused declarations found")
    else:
        print("dead code clean")


if __name__ == "__main__":
    main()
