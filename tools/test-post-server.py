#!/usr/bin/env python3
"""Loopback test server for form POST (acceptance step desktop-post).

GET serves files from tests/fixtures. POST /submit answers with a green page only if the
body is exactly the expected urlencoded form data and the request carries the right
Content-Type and Origin; otherwise it answers with the form page again (no visual change,
so the desktop smoke check fails)."""
import http.server
import os
import sys

ROOT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "tests", "fixtures")
PORT = int(sys.argv[1]) if len(sys.argv) > 1 else 18766


class H(http.server.SimpleHTTPRequestHandler):
    def __init__(self, *a, **k):
        super().__init__(*a, directory=ROOT, **k)

    def log_message(self, *a):
        pass

    def do_POST(self):
        n = int(self.headers.get("Content-Length", "0"))
        body = self.rfile.read(n)
        ok = (
            self.path == "/submit"
            and body == b"q=hello+world&n=%C3%A9"
            and self.headers.get("Content-Type") == "application/x-www-form-urlencoded"
            and self.headers.get("Origin") == f"http://127.0.0.1:{PORT}"
        )
        if ok:
            page = b"<!DOCTYPE html><title>posted</title><body style='margin:0;background:rgb(0,160,0)'>ok"
        else:
            with open(os.path.join(ROOT, "m6-post.html"), "rb") as f:
                page = f.read()
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(page)))
        self.end_headers()
        self.wfile.write(page)


http.server.HTTPServer(("127.0.0.1", PORT), H).serve_forever()
