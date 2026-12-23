#!/usr/bin/env python3
"""Make the NexusOS sound theme: one family of soft, rounded tones.

Run it from anywhere; it rewrites nexusos/stereo/*.wav beside itself and
prints each file's length, size, peak and average level. Only the Python
standard library is needed, and the output is the same on every run.
"""
import math
import pathlib
import random
import struct
import sys
import wave

RATE = 24000
HERE = pathlib.Path(__file__).resolve().parent / "nexusos"

# D major pentatonic over two octaves.
NOTE = {
    "D4": 293.66, "E4": 329.63, "F#4": 369.99, "A4": 440.00, "B4": 493.88,
    "D5": 587.33, "E5": 659.26, "F#5": 739.99, "A5": 880.00, "B5": 987.77,
    "D6": 1174.66,
}


def tone(freq, length, decay, attack=0.008):
    """A soft mallet: a sine with two quiet harmonics that fade sooner."""
    out = []
    for i in range(int(length * RATE)):
        t = i / RATE
        rise = min(1.0, t / attack)
        sample = 0.0
        for harmonic, level, faster in ((1, 1.0, 1.0), (2, 0.22, 1.8), (3, 0.07, 2.6)):
            sample += level * math.exp(-t * faster / decay) * math.sin(2 * math.pi * freq * harmonic * t)
        out.append(rise * sample)
    return out


def whoosh(length, start, end, seed):
    """Breath-like noise through a moving low-pass filter."""
    rng = random.Random(seed)
    out, low, n = [], 0.0, int(length * RATE)
    for i in range(n):
        x = i / n
        cutoff = start * (end / start) ** x
        a = 1 - math.exp(-2 * math.pi * cutoff / RATE)
        low += a * (rng.uniform(-1, 1) - low)
        out.append(low * math.sin(math.pi * x) ** 2)
    return out


def mix(*parts):
    """Each part is (delay in seconds, samples, gain)."""
    n = max(int(delay * RATE) + len(samples) for delay, samples, _ in parts)
    out = [0.0] * n
    for delay, samples, gain in parts:
        base = int(delay * RATE)
        for i, value in enumerate(samples):
            out[base + i] += gain * value
    return out


def notes(names, step, decay, tail):
    return mix(*((i * step, tone(NOTE[n], tail, decay), 1.0) for i, n in enumerate(names.split())))


def chord(names, spread, decay, length):
    return mix(*((i * spread, tone(NOTE[n], length, decay, 0.03), 1.0) for i, n in enumerate(names.split())))


# The screenshot sounds are built into a buffer of a fixed length.
def noise(buf, at, length, low, high, gain, seed, attack=0.0008):
    """A band-passed noise burst with a fast attack and an exponential fall."""
    rng = random.Random(seed)
    a = 1 - math.exp(-2 * math.pi * high / RATE)
    c = 1 - math.exp(-2 * math.pi * low / RATE)
    x = y = x2 = 0.0
    base = int(at * RATE)
    for i in range(min(int(length * 5 * RATE), len(buf) - base)):
        n = rng.uniform(-1, 1)
        x += a * (n - x)
        x2 += a * (x - x2)
        y += c * (x2 - y)
        t = i / RATE
        buf[base + i] += (x2 - y) * gain * min(1, t / attack) * math.exp(-t / length)


def chirp(buf, at, start, end, length, gain, attack=0.002):
    """A sine gliding from `start` to `end` hertz while it fades."""
    phase = 0.0
    base = int(at * RATE)
    for i in range(min(int(length * 5 * RATE), len(buf) - base)):
        t = i / RATE
        phase += 2 * math.pi * (end + (start - end) * math.exp(-t / (length * 0.6))) / RATE
        buf[base + i] += math.sin(phase) * gain * min(1, t / attack) * math.exp(-t / length)


def finish(buf, peak=0.36, fade=0.02):
    """Set the peak and fade the last moments to silence."""
    top = max(map(abs, buf))
    out = [v * peak / top for v in buf]
    for k in range(len(out) - int(fade * RATE), len(out)):
        out[k] *= (len(out) - k) / (fade * RATE)
    return out


def shot_camera():
    """A shutter opening, then closing."""
    buf = [0.0] * int(RATE * 0.32)
    noise(buf, 0.0, 0.009, 900, 6500, 1.5, 1)
    chirp(buf, 0, 420, 190, 0.014, 0.35)
    noise(buf, 0.012, 0.03, 1500, 5000, 0.22, 2)
    noise(buf, 0.095, 0.012, 700, 5000, 1.7, 3)
    chirp(buf, 0.095, 330, 140, 0.02, 0.45)
    noise(buf, 0.11, 0.03, 1200, 4000, 0.2, 4)
    return finish(buf)


def shot_click():
    """A soft click with a small bright note."""
    buf = [0.0] * int(RATE * 0.45)
    noise(buf, 0, 0.006, 1200, 6000, 1.0, 5)
    chirp(buf, 0.004, 700, 520, 0.012, 0.3)
    chirp(buf, 0.05, 1174.7, 1174.7, 0.07, 0.22, 0.004)
    chirp(buf, 0.05, 1760, 1760, 0.05, 0.10, 0.004)
    return finish(buf)


def shot_snip():
    """Paper snips: a quick rising swish and a snap."""
    buf = [0.0] * int(RATE * 0.34)
    rng = random.Random(6)
    x = y = 0.0
    for i in range(int(0.13 * RATE)):
        t = i / RATE / 0.13
        cutoff = 900 + 5200 * t * t
        x += (1 - math.exp(-2 * math.pi * cutoff / RATE)) * (rng.uniform(-1, 1) - x)
        y += 0.12 * (x - y)
        buf[i] += (x - y) * 0.5 * t ** 1.6
    noise(buf, 0.13, 0.008, 900, 6500, 1.5, 7)
    chirp(buf, 0.13, 500, 220, 0.016, 0.4)
    return finish(buf)


def shot_tap():
    """A wooden tock."""
    buf = [0.0] * int(RATE * 0.25)
    chirp(buf, 0, 980, 640, 0.022, 0.5, 0.001)
    chirp(buf, 0, 1900, 1500, 0.009, 0.2, 0.001)
    noise(buf, 0, 0.004, 1000, 6000, 0.6, 8)
    return finish(buf)


# name: (samples, peak). Peaks stay well below full scale, so nothing clips.
SOUNDS = {
    "desktop-login": (notes("D5 F#5 A5 D6", 0.11, 0.22, 0.7), 0.42),
    "desktop-logout": (notes("D6 A5 F#5 D5", 0.11, 0.22, 0.7), 0.38),
    "desktop-screen-lock": (notes("A5 D5", 0.08, 0.10, 0.3), 0.30),
    "desktop-screen-unlock": (notes("D5 A5", 0.08, 0.10, 0.3), 0.30),
    "message": (notes("F#5 B5", 0.09, 0.16, 0.45), 0.40),
    "message-new-instant": (notes("A5 D6", 0.07, 0.14, 0.4), 0.40),
    "appointment-reminder": (notes("A5 F#5 A5 F#5", 0.2, 0.18, 0.5), 0.42),
    "alarm-clock-elapsed": (notes("D6 A5 D6 A5 D6 A5 D6 A5", 0.22, 0.14, 0.4), 0.55),
    "dialog-error": (notes("E4 D4", 0.13, 0.16, 0.45), 0.50),
    "dialog-warning": (notes("B4 B4", 0.14, 0.12, 0.35), 0.45),
    "dialog-question": (notes("E5 A5", 0.12, 0.14, 0.4), 0.38),
    "device-added": (notes("D5 A5", 0.07, 0.09, 0.28), 0.34),
    "device-removed": (notes("A5 D5", 0.07, 0.09, 0.28), 0.34),
    "power-plug": (notes("D4 D5", 0.06, 0.12, 0.35), 0.38),
    "power-unplug": (notes("D5 D4", 0.06, 0.12, 0.35), 0.34),
    "battery-low": (notes("F#4 D4", 0.18, 0.18, 0.5), 0.50),
    "battery-caution": (notes("F#4 D4 F#4 D4", 0.17, 0.14, 0.4), 0.55),
    # "Click and bright note" for screenshots, and three others to choose from.
    "screen-capture": (shot_click(), None),
    "screen-capture-camera": (shot_camera(), None),
    "screen-capture-snip": (shot_snip(), None),
    "screen-capture-tap": (shot_tap(), None),
    "device-added-media": (notes("D5 D6", 0.09, 0.08, 0.25), 0.32),
    "device-removed-media": (notes("D6 D5", 0.09, 0.08, 0.25), 0.32),
    "audio-volume-change": (tone(NOTE["A5"], 0.09, 0.025, 0.004), 0.28),
    "trash-empty": (whoosh(0.55, 5000, 300, 3), 0.40),
    # Moving to the trash: shorter and softer than emptying it.
    "item-deleted": (whoosh(0.18, 2200, 400, 8), 0.22),
    "complete": (notes("A4 D5 A5", 0.07, 0.14, 0.45), 0.38),
    "complete-media-burn": (notes("D5 A5 F#5", 0.1, 0.16, 0.5), 0.38),
    "network-connectivity-lost": (notes("B4 E4", 0.11, 0.13, 0.38), 0.34),
    "network-connectivity-established": (notes("E4 B4", 0.11, 0.13, 0.38), 0.34),
    "window-new": (whoosh(0.12, 900, 3000, 4), 0.18),
    "window-close": (whoosh(0.12, 3000, 900, 5), 0.18),
    "window-minimized": (whoosh(0.16, 2500, 500, 6), 0.18),
    "window-unminimized": (whoosh(0.16, 500, 2500, 7), 0.18),
    "button-pressed": (tone(NOTE["D6"], 0.035, 0.008, 0.002), 0.14),
}


def write(name, samples, peak):
    """With no peak, the samples are finished and written as they are."""
    if peak is None:
        data = [int(max(-1.0, min(1.0, s)) * 32767) for s in samples]
    else:
        top = max(abs(s) for s in samples)
        fade = int(0.01 * RATE)
        data = []
        for i, s in enumerate(samples):
            ramp = min(1.0, (len(samples) - 1 - i) / fade)
            data.append(round(s / top * peak * ramp * 32767))
    path = HERE / "stereo" / f"{name}.wav"
    with wave.open(str(path), "wb") as out:
        out.setnchannels(1)
        out.setsampwidth(2)
        out.setframerate(RATE)
        out.writeframes(struct.pack(f"<{len(data)}h", *data))
    loud = max(abs(v) for v in data) / 32768
    rms = math.sqrt(sum(v * v for v in data) / len(data)) / 32768
    size = path.stat().st_size
    print(f"{name:34} {len(data) / RATE:5.2f} s {size:7} B  peak {20 * math.log10(loud):6.1f} dBFS"
          f"  rms {20 * math.log10(rms):6.1f} dBFS  ends {data[0]} {data[-1]}")
    return size, loud


def main():
    (HERE / "stereo").mkdir(parents=True, exist_ok=True)
    results = [write(name, *made) for name, made in SOUNDS.items()]
    (HERE / "index.theme").write_text(
        "[Sound Theme]\nName=NexusOS\nComment=Soft tones made for NexusOS\n"
        "Directories=stereo\n\n[stereo]\nOutputProfile=stereo\n"
    )
    print(f"{len(results)} sounds, {sum(r[0] for r in results)} bytes, "
          f"loudest peak {20 * math.log10(max(r[1] for r in results)):.1f} dBFS")


if __name__ == "__main__":
    sys.exit(main())
