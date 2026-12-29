#!/usr/bin/python3
"""The pointer's shape as the X display $DISPLAY shows it: "W H XHOT YHOT SUM",
where SUM stands for its pixels."""
import ctypes
import hashlib


class Image(ctypes.Structure):
    _fields_ = [("x", ctypes.c_short), ("y", ctypes.c_short),
                ("width", ctypes.c_ushort), ("height", ctypes.c_ushort),
                ("xhot", ctypes.c_ushort), ("yhot", ctypes.c_ushort),
                ("serial", ctypes.c_ulong), ("pixels", ctypes.POINTER(ctypes.c_ulong))]


x11 = ctypes.CDLL("libX11.so.6")
fixes = ctypes.CDLL("libXfixes.so.3")
x11.XOpenDisplay.restype = ctypes.c_void_p
fixes.XFixesGetCursorImage.restype = ctypes.POINTER(Image)
fixes.XFixesGetCursorImage.argtypes = [ctypes.c_void_p]
image = fixes.XFixesGetCursorImage(x11.XOpenDisplay(None)).contents
pixels = bytes(b for i in range(image.width * image.height)
               for b in image.pixels[i].to_bytes(8, "little")[:4])
print(image.width, image.height, image.xhot, image.yhot, hashlib.sha256(pixels).hexdigest()[:16])
