#!/usr/bin/env python3
"""A web server for the download tests: the files of one folder, with ranges and
ETags, as attachments. get-server.py DIR PORT [--host H] [--pace MS per 16 kB]

/signin          sets a cookie and goes to /private-big.iso
/private-NAME    NAME, only with that cookie
/noranges-NAME   NAME, ignoring ranges
Each request is printed: the asking address, the path, the range and whether a
cookie came, never the cookie."""
import argparse
import http.server
import os
import sys
import time

parser = argparse.ArgumentParser()
parser.add_argument("folder")
parser.add_argument("port", type=int)
parser.add_argument("--host", default="127.0.0.1")
parser.add_argument("--pace", type=float, default=0)
args = parser.parse_args()
COOKIE = "session=good"


class Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *_):
        pass

    def answer(self, status, headers):
        self.send_response(status)
        for name, value in headers:
            self.send_header(name, value)
        self.send_header("Connection", "close")
        self.end_headers()
        self.close_connection = True

    def do_GET(self):
        name = self.path.split("?")[0].lstrip("/")
        cookie = COOKIE in self.headers.get("Cookie", "")
        asked = self.headers.get("Range")
        print(self.client_address[0], "/" + name, asked or "-", "cookie" if cookie else "-", flush=True)
        if name == "signin":
            return self.answer(302, [("Set-Cookie", COOKIE + "; Path=/"),
                                     ("Location", "/private-big.iso"), ("Content-Length", "0")])
        ranges = True
        if name.startswith("private-"):
            if not cookie:
                return self.answer(403, [("Content-Length", "0")])
            name = name[len("private-"):]
        elif name.startswith("noranges-"):
            name, ranges = name[len("noranges-"):], False
        path = os.path.join(args.folder, os.path.basename(name))
        if not os.path.isfile(path):
            return self.answer(404, [("Content-Length", "0")])
        size = os.path.getsize(path)
        etag = '"%x-%x"' % (size, int(os.path.getmtime(path)))
        first, last, status = 0, size - 1, 200
        headers = [("ETag", etag), ("Content-Type", "application/octet-stream"),
                   ("Content-Disposition", 'attachment; filename="%s"' % os.path.basename(path))]
        if ranges and asked and asked.startswith("bytes=") and self.headers.get("If-Range", etag) == etag:
            a, _, b = asked[len("bytes="):].partition("-")
            first, last, status = int(a), min(int(b) if b else size - 1, size - 1), 206
            headers.append(("Content-Range", "bytes %d-%d/%d" % (first, last, size)))
        if ranges:
            headers.append(("Accept-Ranges", "bytes"))
        headers.append(("Content-Length", str(last - first + 1)))
        self.answer(status, headers)
        try:
            with open(path, "rb") as file:
                file.seek(first)
                left = last - first + 1
                while left > 0:
                    chunk = file.read(min(left, 16384))
                    if not chunk:
                        break
                    if args.pace:
                        time.sleep(args.pace / 1000)
                    self.wfile.write(chunk)
                    left -= len(chunk)
        except (BrokenPipeError, ConnectionResetError):
            pass


class Server(http.server.ThreadingHTTPServer):
    daemon_threads = True
    request_queue_size = 64


print("ready", file=sys.stderr, flush=True)
Server((args.host, args.port), Handler).serve_forever()
