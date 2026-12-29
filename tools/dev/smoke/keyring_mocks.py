#!/usr/bin/env python3
"""keyring_mocks.py DIR: stand-ins for nexus-authd and nexus-faced, for the walk
through the PAM file. In DIR: authd-yes.sock (holds the password, read from
standard input), authd-no.sock (holds none), faced-yes.sock and faced-no.sock.
The PIN is 2468. `keyring_mocks.py DIR face` is a nexus-faced alone, for the
real nexus-authd: meena alone has a face."""
import os
import socketserver
import sys
import threading

where = sys.argv[1]
password = sys.stdin.buffer.read()


def serve(name, answer):
    class Handler(socketserver.BaseRequestHandler):
        def handle(self):
            got = b""
            while not (name.startswith("faced") and got.endswith(b"\0\n")):
                piece = self.request.recv(4096)
                if not piece:
                    break
                got += piece
            self.request.sendall(answer(got.split(b"\0")))

    class Server(socketserver.ThreadingUnixStreamServer):
        daemon_threads, request_queue_size = True, 128

    path = os.path.join(where, name + ".sock")
    if os.path.exists(path):
        os.unlink(path)
    server = Server(path, Handler)
    os.chmod(path, 0o666)
    threading.Thread(target=server.serve_forever, daemon=True).start()


def authd(holds):
    def answer(words):
        verb = words[0]
        if verb == b"check":
            return b"ok\n" if words[2] == b"2468" else b"no\n"
        if verb == b"used":
            return b"ok\n"
        if verb == b"keyring" and holds and (len(words) == 3 or words[2] == b"2468"):
            return b"password %d\n" % len(password) + password
        return b"no\n"

    return answer


if sys.argv[2:] == ["face"]:
    serve("faced", lambda words: b"status infrared %d 0\n" % (words[1] == b"meena") if words[0] == b"status" else b"yes\n")
else:
    serve("authd-yes", authd(True))
    serve("authd-no", authd(False))
    serve("faced-yes", lambda words: b"yes\n")
    serve("faced-no", lambda words: b"no\n")
print("ready", flush=True)
threading.Event().wait()
