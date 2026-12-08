"""Tiny static server with HTTP Range support, for `vela fetch` tests.

    python tools/rangeserve.py <dir> <port>

Python's http.server ignores Range, which makes a resumed download look like a
server error; this one answers 206 correctly so resume can be tested offline.
"""

import os
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer


class RangeHandler(BaseHTTPRequestHandler):
    root = "."

    def log_message(self, *args):  # keep the test output clean
        pass

    def do_HEAD(self):
        self._serve(head_only=True)

    def do_GET(self):
        self._serve(head_only=False)

    def _serve(self, head_only):
        path = self.path.split("?")[0].lstrip("/")
        full = os.path.join(self.root, path)
        if not os.path.isfile(full):
            self.send_error(404)
            return
        size = os.path.getsize(full)
        start, end = 0, size - 1
        partial = False
        spec = self.headers.get("Range", "")
        if spec.startswith("bytes="):
            a, _, b = spec[6:].partition("-")
            start = int(a) if a else 0
            end = int(b) if b else size - 1
            end = min(end, size - 1)
            partial = True

        self.send_response(206 if partial else 200)
        self.send_header("Content-Type", "application/octet-stream")
        self.send_header("Content-Length", str(end - start + 1))
        if partial:
            self.send_header("Content-Range", f"bytes {start}-{end}/{size}")
        self.end_headers()
        if head_only:
            return
        with open(full, "rb") as f:
            f.seek(start)
            left = end - start + 1
            while left > 0:
                chunk = f.read(min(1 << 20, left))
                if not chunk:
                    break
                self.wfile.write(chunk)
                left -= len(chunk)


if __name__ == "__main__":
    RangeHandler.root = sys.argv[1]
    port = int(sys.argv[2])
    ThreadingHTTPServer(("127.0.0.1", port), RangeHandler).serve_forever()
