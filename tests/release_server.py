"""Serves a folder like GitHub serves the files of a release: with ranges.

    python tests/release_server.py <folder> <port>
"""

import re
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path


class Release(BaseHTTPRequestHandler):
    def do_GET(self):
        file = Path(sys.argv[1]) / Path(self.path).name
        if not file.is_file():
            return self.send_error(404)
        body, size = file.read_bytes(), file.stat().st_size
        part = re.fullmatch(r"bytes=(\d+)-(\d+)", self.headers.get("Range", ""))
        self.send_response(206 if part else 200)
        if part:
            first, last = map(int, part.groups())
            body = body[first : last + 1]
            self.send_header("Content-Range", f"bytes {first}-{last}/{size}")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


ThreadingHTTPServer(("0.0.0.0", int(sys.argv[2])), Release).serve_forever()
