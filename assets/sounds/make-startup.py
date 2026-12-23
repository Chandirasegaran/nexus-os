#!/usr/bin/env python3
"""The start-up sounds, synthesised: 48 kHz stereo, peak 0.5, stored as Vorbis.

"Dawn" is the default (system-ready); the others can be chosen in Settings.
Needs oggenc (vorbis-tools). Seeded and with a fixed stream serial, so the same
tools give the same files. `--wav DIR` also writes the unencoded sound there.
"""

import array
import math
import pathlib
import random
import subprocess
import sys
import tempfile
import wave

RATE = R = 48000
TAU = 2 * math.pi
N={n:i for i,n in enumerate("C C# D D# E F F# G G# A A# B".split())}
def hz(s): return 440*2**((N[s[:-1]]+12*(int(s[-1])+1)-69)/12)
def new(s): return [[0.0]*int(R*s),[0.0]*int(R*s)]
def add(b,at,f,g,pan,att,dec,parts,hold=0,det=0,vib=0):
    # parts: (ratio, level, fall speed); pan -1 left to 1 right
    l=math.cos((pan+1)*math.pi/4)*g;r=math.sin((pan+1)*math.pi/4)*g;i0=int(at*R);n=min(len(b[0])-i0,int((att+hold+dec*6)*R))
    for ra,lv,sp in parts:
        for d in ((0,) if not det else (-det,det)):
            w=TAU*f*ra*(1+d)/R;ph=0.7*ra
            for i in range(n):
                t=i/R;e=math.sin(min(1,t/att)*math.pi/2)**2
                if t>att+hold: e*=math.exp(-(t-att-hold)*sp/dec)
                v=math.sin(w*i+ph+(vib*math.sin(TAU*4.5*t) if vib else 0))*lv*e
                b[0][i0+i]+=v*l;b[1][i0+i]+=v*r
BELL=((1,1,1),(2,.35,1.7),(3,.12,2.6),(4.2,.07,4))
WOOD=((1,1,1),(3.93,.25,4),(9.2,.06,9))
PLUCK=((1,1,1),(2,.5,1.8),(3,.28,2.6),(4,.15,3.6),(5,.08,5))
PAD=((1,1,1),(2,.22,1.2),(3,.07,1.5))
def room(b,mix,size=1.0,fall=.72):
    out=[]
    for c,ds in ((0,(1557,1617,1491,1422)),(1,(1580,1640,1514,1445))):
        x=b[c];y=[0.0]*len(x)
        for d in ds:
            d=int(d*2*size);q=[0.0]*d;lp=0;k=0
            for i,v in enumerate(x):
                o=q[k];lp+=.35*(o-lp);q[k]=v+lp*fall;k=(k+1)%d;y[i]+=o*.25
        for d in (225*2,556*2):
            q=[0.0]*d;k=0
            for i,v in enumerate(y):
                o=q[k];s=v+o*.5;q[k]=s;y[i]=o-.5*s;k=(k+1)%d
        out.append([a*(1-mix)+w*mix for a,w in zip(x,y)])
    return out
def ring():   # follows the logo: notes climb round the ring, then the dot rings
    b=new(3.0)
    for i,n in enumerate("D4 F#4 A4 C#5".split()): add(b,.0+i*.13,hz(n),.42,-.6+i*.35,.006,.42,BELL)
    add(b,0,hz("D3"),.32,0,.25,.6,PAD,.5,.0015);add(b,.62,hz("F#5"),.55,.45,.005,.6,BELL);return room(b,.3)
def dawn():   # a warm chord opens slowly, no clear start
    b=new(3.4)
    for n,p,a in (("G2",0,.5),("D3",-.4,.6),("B3",.4,.75),("F#4",-.6,.9),("A4",.6,1.05)): add(b,0,hz(n),.4,p,a,.5,PAD,1.25-a+.2,.002,.03)
    add(b,1.1,hz("D5"),.28,.1,.01,.55,BELL);return room(b,.38,1.15,.78)
def drop():   # three round water-like notes and a deep one
    b=new(2.4)
    for t,n,p in ((0,"E5",-.4),(.16,"B4",.4),(.36,"G#5",0)): add(b,t,hz(n),.5,p,.004,.2,((1,1,1),(2.01,.12,3)))
    add(b,.36,hz("E3"),.5,0,.02,.6,PAD);return room(b,.36,.9,.7)
def veena():  # plucked strings, a small rise in the colour of Mohanam (S R G P D)
    b=new(3.2)
    for t,n,p,g in ((0,"C4",-.3,.5),(.17,"E4",-.1,.45),(.34,"G4",.15,.45),(.51,"A4",.3,.4),(.74,"C5",0,.6)): add(b,t,hz(n),g,p,.003,.42,PLUCK,0,.0008)
    add(b,0,hz("C3"),.2,0,.3,.7,PAD,.9,.0015);add(b,0,hz("G3"),.13,0,.3,.7,PAD,.9,.0015);return room(b,.24)
def tap():    # very short: two wooden taps, for people who like quiet
    b=new(1.2);add(b,0,hz("A4"),.6,-.2,.002,.11,WOOD);add(b,.13,hz("E5"),.7,.2,.002,.15,WOOD);return room(b,.22,.7,.6)
GLASS=((1,1,1),(2.76,.22,2.2),(5.4,.09,4),(2,.3,1.4))
STR=((1,1,1),(2,.4,1.1),(3,.22,1.3),(4,.1,1.6),(5,.05,2))
def air(b,at,up,down,g,seed):   # a soft breath of filtered noise that swells and goes
    r=random.Random(seed)
    for c in (0,1):
        x=y=0;i0=int(at*R)
        for i in range(int((up+down)*R)):
            t=i/R;e=math.sin(min(1,t/up)*math.pi/2)**2*(1 if t<up else math.cos((t-up)/down*math.pi/2)**2)
            x+=(.08+.22*e)*(r.uniform(-1,1)-x);y+=.05*(x-y);b[c][i0+i]+=(x-y)*g*e
def chord(b,at,ns,g,att,hold,dec):
    for i,n in enumerate(ns): add(b,at,hz(n),g,-.7+1.4*i/max(1,len(ns)-1),att,dec,STR,hold,.0022,.04)
def bells(b,seq,g):
    for t,n,p in seq: add(b,t,hz(n),g,p,.004,.7,GLASS)
def one():   # sunrise: one chord turns into a brighter one, glass notes on top
    b=new(4.6);air(b,0,.9,1.6,.5,1);chord(b,0,"D3 A3 E4 F#4".split(),.2,.7,.35,.45);chord(b,1.05,"G3 D4 A4 B4".split(),.22,.35,.7,.6)
    bells(b,((.25,"A5",-.5),(.6,"F#5",.4),(1.1,"D6",0),(1.45,"B5",.6)),.2);add(b,1.05,hz("G2"),.3,0,.2,.8,PAD,.6);return room(b,.42,1.25,.8)
def two():   # sparkle: a quick run of glass, then a warm wide chord
    b=new(4.2);air(b,0,.5,1.8,.45,2)
    bells(b,((0,"E5",-.7),(.11,"A5",-.3),(.22,"B5",.1),(.33,"E6",.5),(.8,"C#6",-.2)),.2)
    chord(b,.3,"A3 E4 B4 C#5".split(),.24,.3,.9,.6);add(b,.33,hz("A2"),.34,0,.12,.8,PAD,.8);return room(b,.4,1.2,.79)
def three(): # our ring in glass: the four climbing notes and the dot, over soft strings
    b=new(4.4);air(b,0,.8,1.7,.45,3);chord(b,0,"D3 A3 F#4 C#5".split(),.2,.6,1.0,.6)
    bells(b,((.1,"D5",-.6),(.32,"F#5",-.25),(.54,"A5",.1),(.76,"C#6",.45)),.18);bells(b,((1.2,"F#6",.1),),.2);add(b,1.2,hz("D3"),.3,0,.1,.8,PAD,.4);return room(b,.42,1.25,.8)

def finish_stereo(b, fade):
    """Peak 0.5, fading out over the last `fade` seconds."""
    top = max(max(map(abs, c)) for c in b)
    n = len(b[0])
    k = int(fade * R)
    return [[v * .5 / top * min(1, (n - j) / k) for j, v in enumerate(c)] for c in b]


def write_wav(path, b):
    data = array.array("h")
    for left, right in zip(*b):
        data.append(int(left * 32767))
        data.append(int(right * 32767))
    with wave.open(str(path), "wb") as out:
        out.setnchannels(2)
        out.setsampwidth(2)
        out.setframerate(R)
        out.writeframes(data.tobytes())


# file name: (synthesis, fade out in seconds)
STARTUP = {
    "system-ready": (dawn, .25),
    "startup-ring": (ring, .25),
    "startup-drop": (drop, .25),
    "startup-veena": (veena, .25),
    "startup-tap": (tap, .25),
    "startup-sunrise": (one, .7),
    "startup-sparkle": (two, .7),
    "startup-ring-in-glass": (three, .7),
}


def main():
    keep = pathlib.Path(sys.argv[2]) if sys.argv[1:2] == ["--wav"] else None
    stereo = pathlib.Path(__file__).resolve().parent / "nexusos" / "stereo"
    stereo.mkdir(parents=True, exist_ok=True)
    total = 0
    with tempfile.TemporaryDirectory() as tmp:
        for serial, (name, (make, fade)) in enumerate(STARTUP.items(), 1):
            raw = (keep or pathlib.Path(tmp)) / f"{name}.wav"
            sound = finish_stereo(make(), fade)
            write_wav(raw, sound)
            path = stereo / f"{name}.ogg"
            subprocess.run(["oggenc", "-Q", "-q", "5", "--serial", str(serial), "-o", str(path), str(raw)], check=True)
            total += path.stat().st_size
            print(f"{name:24} {len(sound[0]) / R:4.1f} s {path.stat().st_size:7} B")
    print(f"{len(STARTUP)} start-up sounds, {total} bytes")


if __name__ == "__main__":
    main()
