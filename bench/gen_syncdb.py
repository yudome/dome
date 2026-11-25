#!/usr/bin/env python3
import base64, gzip, hashlib, io, os, random, sys, tarfile, time

out = sys.argv[1] if len(sys.argv) > 1 else "bench/db"
rnd = random.Random(42)
words = ("audio video lib python rust go qt gtk kde gnome font theme tool cli "
         "server client network crypto image codec data git docker kernel "
         "firmware shell editor browser game emulator sdk plugin daemon").split()

def name(i):
    w = rnd.sample(words, rnd.choice((1, 2, 2, 3)))
    return f"{'-'.join(w)}-{i}"

def pkg(repo, i, names):
    n = name(i)
    ver = f"{rnd.randint(0, 30)}.{rnd.randint(0, 20)}.{rnd.randint(0, 9)}-{rnd.randint(1, 4)}"
    deps = rnd.sample(names, min(len(names), rnd.randint(0, 8))) if names else []
    desc = " ".join(rnd.choice(words) for _ in range(rnd.randint(4, 14))).capitalize()
    fields = [
        ("FILENAME", f"{n}-{ver}-x86_64.pkg.tar.zst"), ("NAME", n), ("BASE", n),
        ("VERSION", ver), ("DESC", desc),
        ("CSIZE", str(rnd.randint(10_000, 90_000_000))),
        ("ISIZE", str(rnd.randint(30_000, 300_000_000))),
        ("SHA256SUM", hashlib.sha256(n.encode()).hexdigest()),
        ("PGPSIG", base64.b64encode(rnd.randbytes(566)).decode()),
        ("URL", f"https://example.org/{n}"), ("LICENSE", "MIT"), ("ARCH", "x86_64"),
        ("BUILDDATE", str(1_700_000_000 + i)), ("PACKAGER", "Bench Packager <bench@example.org>"),
    ]
    if deps: fields.append(("DEPENDS", "\n".join(deps)))
    if rnd.random() < 0.3: fields.append(("MAKEDEPENDS", "\n".join(rnd.sample(names or [n], 1))))
    if rnd.random() < 0.2: fields.append(("OPTDEPENDS", f"{rnd.choice(names or [n])}: optional support"))
    if rnd.random() < 0.15: fields.append(("PROVIDES", f"{n.split('-')[0]}-virtual-{i}"))
    body = "".join(f"%{k}%\n{v}\n\n" for k, v in fields)
    return n, ver, desc, deps, body

def write_db(path, entries):
    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode="w", format=tarfile.USTAR_FORMAT) as tf:
        for n, ver, _, _, body in entries:
            d = tarfile.TarInfo(f"{n}-{ver}"); d.type = tarfile.DIRTYPE; d.mode = 0o755; d.mtime = 1_700_000_000
            tf.addfile(d)
            data = body.encode()
            t = tarfile.TarInfo(f"{n}-{ver}/desc"); t.size = len(data); t.mtime = 1_700_000_000
            tf.addfile(t, io.BytesIO(data))
    with open(path, "wb") as f:
        f.write(gzip.compress(buf.getvalue(), 6, mtime=0))

os.makedirs(f"{out}/sync", exist_ok=True)
os.makedirs(f"{out}/local", exist_ok=True)
allnames, everything = [], []
for repo, count, start in (("core", 280, 0), ("extra", 14500, 1000)):
    entries = []
    for i in range(count):
        e = pkg(repo, start + i, allnames[-400:])
        entries.append(e); allnames.append(e[0])
    write_db(f"{out}/sync/{repo}.db", entries)
    everything += entries

with open(f"{out}/local/ALPM_DB_VERSION", "w") as f: f.write("9\n")
for idx, (n, ver, desc, deps, _) in enumerate(rnd.sample(everything, 1400)):
    if idx % 20 == 0:
        ver = "0.0.1-1"
    d = f"{out}/local/{n}-{ver}"
    os.makedirs(d, exist_ok=True)
    reason = "" if idx % 3 == 0 else "%REASON%\n1\n\n"
    dep = ("%DEPENDS%\n" + "\n".join(deps) + "\n\n") if deps else ""
    with open(f"{d}/desc", "w") as f:
        f.write(f"%NAME%\n{n}\n\n%VERSION%\n{ver}\n\n%BASE%\n{n}\n\n%DESC%\n{desc}\n\n"
                f"%URL%\nhttps://example.org/{n}\n\n%ARCH%\nx86_64\n\n%BUILDDATE%\n1700000000\n\n"
                f"%INSTALLDATE%\n{int(time.time())}\n\n%PACKAGER%\nBench\n\n%SIZE%\n12345\n\n"
                f"%LICENSE%\nMIT\n\n%VALIDATION%\npgp\n\n{reason}{dep}")
    with open(f"{d}/files", "w") as f:
        f.write(f"%FILES%\nusr/\nusr/bin/\nusr/bin/{n}\n\n")
    open(f"{d}/mtree", "wb").close()
print(f"wrote {out}: {len(everything)} sync packages, 1400 installed")
