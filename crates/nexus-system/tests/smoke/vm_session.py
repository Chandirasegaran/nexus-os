"""Started by the test user's login on tty2: an active local session. Lets the
test (root) run programs inside it through a socket."""
import json
import os
import socket
import subprocess

server = socket.socket(socket.AF_UNIX)
try:
    os.unlink("/tmp/session.sock")
except FileNotFoundError:
    pass
server.bind("/tmp/session.sock")
os.chmod("/tmp/session.sock", 0o666)
server.listen()
while True:
    connection, _ = server.accept()
    request = json.loads(connection.makefile("r", buffering=1).readline())
    if "run" in request:
        done = subprocess.run(request["run"], capture_output=True, text=True)
        connection.sendall(json.dumps({"rc": done.returncode, "out": done.stdout + done.stderr}).encode())
    else:
        subprocess.Popen(request["demo"], stdin=connection.fileno(), stdout=connection.fileno())
    connection.close()
