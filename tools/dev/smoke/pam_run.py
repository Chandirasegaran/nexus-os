#!/usr/bin/env python3
"""pam_run.py SERVICE USER [COMMAND]: what greetd does with an answer read from
standard input: authenticate, account, credentials, and with a COMMAND a
session in which it runs. The answer is never an argument. Prints the results."""
import ctypes as c
import os
import subprocess
import sys

lib, libc = c.CDLL("libpam.so.0"), c.CDLL(None)
libc.calloc.restype, libc.calloc.argtypes = c.c_void_p, [c.c_size_t, c.c_size_t]
libc.strdup.restype, libc.strdup.argtypes = c.c_void_p, [c.c_char_p]


class Message(c.Structure):
    _fields_ = [("style", c.c_int), ("text", c.c_char_p)]


class Response(c.Structure):
    _fields_ = [("text", c.c_void_p), ("code", c.c_int)]


CALL = c.CFUNCTYPE(c.c_int, c.c_int, c.POINTER(c.POINTER(Message)), c.POINTER(c.c_void_p), c.c_void_p)


class Conversation(c.Structure):
    _fields_ = [("call", CALL), ("data", c.c_void_p)]


answer = sys.stdin.buffer.read()
asked = []


@CALL
def talk(count, messages, responses, _):
    memory = libc.calloc(count, c.sizeof(Response))
    replies = c.cast(memory, c.POINTER(Response))
    for i in range(count):
        if messages[i].contents.style in (1, 2):
            if asked:
                return 19
            asked.append(1)
            replies[i].text = libc.strdup(answer)
    responses[0] = memory
    return 0


handle = c.c_void_p()
conversation = Conversation(talk, None)
lib.pam_start(sys.argv[1].encode(), sys.argv[2].encode(), c.byref(conversation), c.byref(handle))
auth = lib.pam_authenticate(handle, 0)
account = cred = -1
if auth == 0:
    account = lib.pam_acct_mgmt(handle, 0)
    cred = lib.pam_setcred(handle, 2)  # PAM_ESTABLISH_CRED
print(f"pid={os.getpid()} auth={auth} account={account} cred={cred}", flush=True)
if auth == 0 and len(sys.argv) > 3:
    lib.pam_putenv(handle, f"XDG_RUNTIME_DIR={os.environ['XDG_RUNTIME_DIR']}".encode())
    print(f"session={lib.pam_open_session(handle, 0)}", flush=True)
    subprocess.run(sys.argv[3], shell=True, stdin=subprocess.DEVNULL)
    lib.pam_close_session(handle, 0)
lib.pam_end(handle, auth)
