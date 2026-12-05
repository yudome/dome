#!/usr/bin/env python3
import os
import socketserver
import sys
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

root, socket_path, port = sys.argv[1], sys.argv[2], int(sys.argv[3])


class LocalApi(socketserver.StreamRequestHandler):
    def handle(self):
        while self.rfile.readline() not in (b"\r\n", b"\n", b""):
            pass

        with open(os.path.join(root, "status.json"), "rb") as status:
            body = status.read()

        self.wfile.write(b"HTTP/1.1 200 OK\r\ncontent-length: " + str(len(body)).encode() + b"\r\nconnection: close\r\n\r\n" + body)


class Avatar(BaseHTTPRequestHandler):
    def do_GET(self):
        with open(os.path.join(root, "avatar.png"), "rb") as picture:
            body = picture.read()

        self.send_response(200)
        self.send_header("content-type", "image/png")
        self.send_header("content-length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, format, *args):
        pass


class Unix(socketserver.ThreadingUnixStreamServer):
    daemon_threads = True


if os.path.exists(socket_path):
    os.unlink(socket_path)

avatar = ThreadingHTTPServer(("127.0.0.1", port), Avatar)
threading.Thread(target=avatar.serve_forever, daemon=True).start()
Unix(socket_path, LocalApi).serve_forever()
