#!/usr/bin/env python3
import json, sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

script = [l.rstrip("\n") for l in open(sys.argv[2]) if l.strip()]
log = open(sys.argv[3] if len(sys.argv) > 3 else "requests.jsonl", "a")

class H(BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def do_POST(self):
        body = self.rfile.read(int(self.headers["content-length"]))
        log.write(body.decode() + "\n"); log.flush()
        line = script.pop(0) if script else "done"
        if line.startswith("call "):
            _, name, args = line.split(" ", 2)
            delta = {"tool_calls": [{"index": 0, "id": "c%d" % len(script), "type": "function",
                                     "function": {"name": name, "arguments": args}}]}
            fin = "tool_calls"
        else:
            delta, fin = {"content": line}, "stop"
        chunks = [{"choices": [{"index": 0, "delta": delta}]}, {"choices": [{"index": 0, "delta": {}, "finish_reason": fin}]}]
        out = "".join("data: %s\n\n" % json.dumps(c) for c in chunks) + "data: [DONE]\n\n"
        self.send_response(200)
        self.send_header("content-type", "text/event-stream")
        self.send_header("content-length", str(len(out)))
        self.end_headers()
        self.wfile.write(out.encode())

ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1])), H).serve_forever()
