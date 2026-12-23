#!/usr/bin/env python3
"""The demo program inside the test user's session, seen as a local one."""
import json
import os
import socket
import sys
import threading

connection = socket.socket(socket.AF_UNIX)
connection.connect("/tmp/session.sock")
connection.sendall((json.dumps({"demo": ["/t/bin/nexus-system-demo", *sys.argv[1:]]}) + "\n").encode())


def forward():
    for line in sys.stdin:
        connection.sendall(line.encode())
    connection.shutdown(socket.SHUT_WR)


threading.Thread(target=forward, daemon=True).start()
while data := connection.recv(65536):
    os.write(1, data)
