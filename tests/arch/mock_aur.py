#!/usr/bin/env python3
import io
import json
import re
import sys
import tarfile
import urllib.parse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(sys.argv[1])
PORT = int(sys.argv[2])
PKGS = {p["Name"]: p for p in json.loads((ROOT / "index.json").read_text())}


def reply(h, code, body, ctype="application/json"):
    h.send_response(code)
    h.send_header("Content-Type", ctype)
    h.send_header("Content-Length", str(len(body)))
    h.end_headers()
    h.wfile.write(body)


def rpc(results, kind):
    return json.dumps({"version": 5, "type": kind, "resultcount": len(results), "results": results}).encode()


def snapshot(base):
    pkg = next((p for p in PKGS.values() if p["PackageBase"] == base), None)
    src = ROOT / base / "PKGBUILD"
    if pkg is None or not src.exists():
        return None
    ver, rel = pkg["Version"].rsplit("-", 1)
    text = src.read_text()
    text = re.sub(r"^pkgver=.*$", f"pkgver={ver}", text, flags=re.M)
    text = re.sub(r"^pkgrel=.*$", f"pkgrel={rel}", text, flags=re.M)
    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode="w:gz") as tar:
        d = tarfile.TarInfo(base)
        d.type = tarfile.DIRTYPE
        d.mode = 0o755
        tar.addfile(d)
        data = text.encode()
        f = tarfile.TarInfo(f"{base}/PKGBUILD")
        f.size = len(data)
        f.mode = 0o644
        tar.addfile(f, io.BytesIO(data))
    return buf.getvalue()


class H(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def do_GET(self):
        u = urllib.parse.urlsplit(self.path)
        q = urllib.parse.parse_qs(u.query)
        if u.path == "/rpc/v5/info":
            names = q.get("arg[]", [])
            reply(self, 200, rpc([PKGS[n] for n in names if n in PKGS], "multiinfo"))
        elif u.path.startswith("/rpc/v5/search/"):
            term = urllib.parse.unquote(u.path[len("/rpc/v5/search/"):]).lower()
            by = q.get("by", ["name-desc"])[0]
            if by == "provides":
                hits = [p for p in PKGS.values() if term in [x.split("=")[0] for x in p.get("Provides", [])] or p["Name"] == term]
            else:
                hits = [p for p in PKGS.values() if term in p["Name"].lower() or term in (p.get("Description") or "").lower()]
            reply(self, 200, rpc(hits, "search"))
        elif u.path.startswith("/cgit/aur.git/snapshot/") and u.path.endswith(".tar.gz"):
            base = u.path[len("/cgit/aur.git/snapshot/"):-len(".tar.gz")]
            data = snapshot(base)
            if data is None:
                reply(self, 404, b"not found", "text/plain")
            else:
                reply(self, 200, data, "application/x-gzip")
        elif u.path == "/_set":
            PKGS[q["name"][0]]["Version"] = q["version"][0]
            reply(self, 200, b"ok", "text/plain")
        else:
            reply(self, 404, b"not found", "text/plain")


ThreadingHTTPServer(("0.0.0.0", PORT), H).serve_forever()
