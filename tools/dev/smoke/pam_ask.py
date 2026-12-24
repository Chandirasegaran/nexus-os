#!/usr/bin/env python3
"""pam_ask.py SERVICE USER ANSWER: answer PAM's first hidden prompt, as polkit's
helper does with one line; a second prompt ends it. Prints YES or NO."""
import ctypes as c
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


asked = []


@CALL
def talk(count, messages, responses, _):
    memory = libc.calloc(count, c.sizeof(Response))
    replies = c.cast(memory, c.POINTER(Response))
    for i in range(count):
        m = messages[i].contents
        print(m.style, m.text, file=sys.stderr)
        if m.style in (1, 2):
            if asked:
                return 19
            asked.append(1)
            replies[i].text = libc.strdup(sys.argv[3].encode())
    responses[0] = memory
    return 0


handle = c.c_void_p()
conversation = Conversation(talk, None)
lib.pam_start(sys.argv[1].encode(), sys.argv[2].encode(), c.byref(conversation), c.byref(handle))
status = lib.pam_authenticate(handle, 0) or lib.pam_acct_mgmt(handle, 0)
lib.pam_end(handle, status)
print(status, file=sys.stderr)
print("NO" if status else "YES")
