#!/usr/bin/env python3
"""BLUE-EVOLVER's own 128 presets -> art/blue-bank.syx (program dumps with names, the bank built into the plugin).
A line: name | what differs from its family. Settings by short name (KEY) or number; s1..s4: a track's steps."""
import os, re
R = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
T = open(R + "/upstream/bluebox/src/table.rs").read(); T = T[T.index("pub const PROGRAM"):]; SP = [(int(a), int(b), f) for a, b, f in re.findall(r'p\("[^"]+", "[^"]+", (\d+), (\d+), (\w+)\)', T)]; assert len(SP) == 128
KEY = {k: i for i, k in enumerate("f1 t1 w1 l1 f2 t2 w2 l2 f3 t3 w3 l3 f4 t4 w4 l4 cut fenv fa fd fs fr res fkey vlev venv a d s r pan vol fbf fbl grg dt1 dl1 dfb dfl hack lf1 lw1 la1 lt1 lf2 lw2 la2 lt2 e3a e3t e3at e3d e3s e3r trg trn sd1 sd2 sd3 sd4 noi ext exm ihk g1 sync bpm div g2 slop bend kmod g3 fm43 sm3 rg43 g4 fm34 sm4 rg34 pol fvel aud spl hp m1s m1a m1d crv vvel m2s m2a m2d m3s m3a m3d m4s m4a m4d dt2 dl2 dt3 dl3 dist lf3 lw3 la3 lt3 lf4 lw4 la4 lt4 e3dl e3v".split())}; assert KEY["e3v"] == 113
KEY.update(vela=118, velt=119, mwa=120, mwt=121, pra=122, prt=123); BI = {i for i, s in enumerate(SP) if s[2] == "Bipolar"}; FI = {i for i, s in enumerate(SP) if s[2] == "Fine"}
def init():
    p = [0] * 192
    for o in range(4): p[o * 4] = 24; p[o * 4 + 1] = 50
    for i, v in {3: 80, 7: 80, 5: 53, 16: 120, 20: 100, 25: 100, 28: 100, 29: 20, 30: 3, 31: 80, 54: 2, 55: 37, 66: 120, 67: 6, 70: 2, 80: 1}.items(): p[i] = v
    for i in BI: p[i] = 99
    return p
FAM = {
 "BASS": "f1=12 f2=12 kmod=5 cut=50 fenv=+30 fd=40 fs=20 fr=20 d=60 s=80 r=18 vvel=30 fkey=30 m1s=15 m1a=+40 m1d=20",
 "LEAD": "kmod=5 cut=90 fenv=+15 fd=50 fs=60 r=30 g1=20 g2=20 fkey=50 m1s=15 m1a=+12 m1d=5 lf1=95 dt1=60 dl1=30 dfb=25 vvel=20",
 "PAD": "l1=60 l2=60 l3=50 l4=50 cut=70 fa=60 fd=70 fs=60 fr=70 fenv=+20 a=62 s=100 r=72 slop=2 lf1=20 la1=6 lt1=20 lf2=14 la2=8 lt2=25 pan=1 dt1=90 dl1=35 dt2=120 dl2=25 dfb=30",
 "KEYS": "cut=80 fenv=+25 fd=52 fs=30 fr=40 a=0 d=66 s=40 r=42 vvel=50 fvel=30 fkey=50 pan=2 dt1=70 dl1=20 dfb=15",
 "PLUCK": "cut=60 fenv=+45 fd=36 fs=0 fr=34 a=0 d=46 s=0 r=40 vvel=50 fvel=40 fkey=50 dt1=66 dl1=40 dfb=40 pan=2",
 "SEQ": "trg=0 div=6 bpm=120 kmod=5 cut=60 fenv=+35 fd=34 fs=0 fr=24 d=44 s=30 r=24 dt1=80 dl1=30 dfb=35 pan=2",
 "DIGI": "l1=0 l2=0 l3=80 l4=60 cut=130 res=5 d=70 s=70 r=40 vvel=40 fkey=60 dt1=74 dl1=25 dfb=25 pan=2",
 "DRONE": "a=80 s=100 r=95 cut=60 fa=80 fs=80 fr=90 slop=3 pan=1 l3=60 l4=60 lf1=6 la1=30 lt1=20 lf2=9 la2=20 lt2=22 dt1=140 dl1=50 dt2=110 dl2=40 dfb=55 fbl=20",
 "PERC": "kmod=5 a=0 d=36 s=0 r=30 cut=100 fenv=+30 fd=30 fs=0 fr=24 vvel=60 trn=37",
 "FX": "d=80 s=80 r=60 dt1=90 dl1=45 dfb=50 pan=1"}
SETS = """
[BASS]
Croydon Sub | l2=0 w1=1 cut=45 fenv=+15
Blue Rubber | w1=53 w2=2 t2=56 cut=36 res=45 fenv=+48 fd=36
Evolved Acid | l2=0 cut=28 res=80 fenv=+58 fd=38 fs=0 g1=130 g2=130
Ladder It Over | f2=0 cut=42 res=25 model=5 fenv=+38 fd=46
Growl Plate | aud=60 cut=44 res=35 fenv=+25 dist=30
Hollow Bass | w1=53 w2=53 t2=55 hp=20 cut=60 res=30
Reese Bus | t1=42 t2=60 cut=55 fs=100 fenv=0 lf1=30 la1=10 lt1=20 r=30
Wire Bass | w1=23 w2=83 t2=54 cut=58 res=40 fenv=+40
FM Boot | l2=0 l3=70 f3=12 w3=1 l4=0 f4=24 fm43=40 cut=90 d=50 s=40
Dirty Tape | grg=1 cut=50 fbl=12 fbf=12 res=20
Dub Weight | l1=90 l2=40 f2=24 w1=1 w2=1 cut=40 fenv=+12 dt1=100 dl1=25 dfb=40
Square Root | w1=53 l2=0 cut=52 fenv=+20
Sync Bass | sync=1 f2=19 cut=70 e3a=+30 e3t=2 e3d=44 res=15
Diode Bite | model=9 l2=0 cut=34 res=75 fenv=+52 fd=34 fs=0
Low Comet | l3=50 l4=50 f3=12 f4=12 w3=20 w4=33 cut=48 fenv=+28 res=20
[LEAD]
Blue Solo | t1=46 t2=55 g1=30 g2=30
Sync Flare | sync=1 f2=31 e3a=+45 e3t=2 e3d=60 e3s=30 cut=120
Thin Wire | w1=13 w2=93 f2=36 t2=54 cut=110 hp=30
Mono Reed | w1=53 l2=0 cut=74 res=30 fenv=+20 la1=2 lt1=5
Ladder Lead | model=5 cut=70 res=40 fenv=+35 fs=50
Ring Siren | l1=30 l2=0 l3=70 l4=30 f4=31 rg43=60 cut=130
Fifth Column | f2=31 cut=84 res=20
Glass Horn | l1=50 l2=0 l3=60 l4=40 w3=40 w4=60 cut=88 fa=20
Octave Run | f2=36 w2=53 cut=86 res=15
Screamer | dist=60 res=35 fbl=30 fbf=24 cut=80
PWM Lead | w1=40 w2=60 lf1=40 la1=30 lt1=15 cut=100
Soft Flute | w1=1 l2=0 noi=6 cut=78 fenv=+5 a=18 r=34 lf1=96 la1=2 lt1=5
Vowel Lead | model=11 pol=1 cut=70 res=50 fenv=+40 fa=20 fd=60
Hard Trance | t1=42 t2=60 l3=50 l4=50 w3=2 w4=2 t3=44 t4=57 cut=125 dl1=45
Comb Violin | model=10 cut=70 res=60 fenv=+4 a=16 lf1=96 la1=2 lt1=5
Blue Theremin | w1=1 l2=0 g1=60 g2=60 cut=90 lf1=96 la1=3 lt1=5 a=20 r=40
[PAD]
Blue Hour | t2=56
Slow Glacier | fa=90 a=85 r=90 cut=58 fenv=+35
Warm Room | w1=2 w2=2 t2=56 cut=64 l3=30 l4=30
Digital Mist | l1=20 l2=20 l3=70 l4=70 w3=30 w4=75 t4=56 cut=100
Night Train | w1=43 w2=63 lf1=22 la1=30 lt1=15 cut=66
High Wire | hp=40 cut=110 f2=36 l3=60 f3=36
Choir Of Two | model=11 cut=60 res=45 lf1=10 la1=40 lt1=20
Phase Garden | model=4 cut=70 res=40 lf1=12 la1=60 lt1=20 fenv=0
Fifth Dawn | f2=31 f4=31 t2=54
Soft Strings | t1=43 t2=57 cut=84 a=48 r=60 l3=20 l4=20
Notch Drift | model=3 lf1=9 la1=70 lt1=20 cut=80 res=30
Ring Halo | rg43=30 rg34=30 f3=31 f4=43 cut=110 l1=30 l2=30
Wide Split | spl=40 cut=70 res=20
Air Lift | noi=20 hp=30 cut=90 fenv=+40 fa=80
Deep Freeze | dfb=70 dl1=60 dl2=50 cut=54
Velvet Sun | w1=1 w2=2 f2=36 l3=40 w3=1 cut=76 r=80
[KEYS]
Blue Piano | w1=1 w2=1 f2=36 l2=40 l3=40 w3=10 cut=84
Tine Bell | l1=0 l2=0 l3=70 l4=0 f4=60 fm43=25 w3=1 w4=1 cut=140
Clav Attack | w1=23 l2=0 cut=74 res=30 fenv=+40 fd=40 d=56 s=30
Organ Room | w1=1 w2=1 f2=36 l3=40 f3=43 w3=1 d=0 s=100 r=16 cut=120 vvel=0
Dusty Keys | grg=1 w1=2 l2=30 cut=66 slop=4
Wurly Dub | w1=53 w2=1 cut=64 fenv=+30 dl1=45 dfb=50
Hollow Keys | w1=53 w2=53 f2=36 l2=40 cut=70
Stab City | f2=31 l3=50 f3=36 cut=66 fenv=+45 fd=44 d=50 s=0 dl1=45 dfb=45
House Chord | f2=28 l3=60 f3=31 l4=50 f4=36 w3=2 w4=2 cut=68 fenv=+30 d=52 s=0
Music Box | l1=0 l2=30 w2=1 f2=48 l3=60 f3=60 w3=5 cut=140 d=54 s=0 r=54
Toy Organ | w1=33 w2=33 f2=48 cut=96 s=90 r=12 lf1=92 la1=3 lt1=5
Harpsi Wire | w1=8 w2=95 f2=36 hp=25 cut=130 d=60 s=0
Tape Piano | w1=2 l2=0 l3=50 w3=1 slop=5 cut=70 lf1=60 la1=1 lt1=5
[PLUCK]
Kalimba Blue | w1=1 l2=0 l3=40 f3=52 w3=1 cut=80
Rain Drops | l1=0 l2=0 l3=70 l4=40 f3=48 f4=55 w3=9 w4=17 cut=120 dfb=65 dl1=60
Rubber Band | w1=53 l2=0 cut=40 res=60 fenv=+60 fd=30
Harp Machine | w1=2 w2=2 f2=36 l2=30 cut=70 d=56 r=56
Muted Wire | w1=23 cut=46 fd=26 d=34 r=26
Comb String | model=10 cut=70 res=80 noi=40 l1=40 l2=0 d=50 r=50 fenv=0
Bell Tree | l1=0 l2=0 l3=70 l4=0 w3=1 w4=1 f4=67 fm43=40 cut=150 d=64 r=64
Dub Pluck | cut=52 res=30 dl1=60 dfb=65 dt1=100
Trance Pick | t1=43 t2=58 l3=40 cut=74 fenv=+50 dl1=50
Marimbo | w1=1 l2=20 w2=1 f2=60 cut=90 d=42 r=40
Pizz Unit | t2=56 cut=66 d=38 r=34 noi=6
Glass Pick | l1=20 l2=0 l3=70 w3=60 f3=36 cut=120
Ice Harp | w1=1 l2=0 l3=50 f3=48 w3=30 cut=100 d=54 dl1=55 dfb=60
[SEQ]
Step One | sd1=20 s1=20,80,10,60,30,90,5,50,20,80,10,70,40,90,15,60
Bass Runner | f1=12 f2=12 sd1=5 s1=0,0,24,0,0,14,0,24,0,0,24,0,6,0,14,24
Sixteen Eyes | sd1=20 sd2=22 s1=60,10,40,90,20,70,30,80,60,10,40,90,20,70,50,100 s2=10,20,30,40,50,60,70,60,50,40,30,20,10,5,0,0
Acid Loop | l2=0 cut=30 res=78 fenv=+55 f1=12 sd1=1 sd2=20 s1=0,0,24,0,6,0,0,20,0,24,0,0,14,0,6,24 s2=10,40,0,60,20,80,0,30,50,0,70,20,0,90,10,40
Broken Clock | sd1=5 s1=0,102,14,0,102,24,102,14,0,0,102,28,102,24,14,102
Wave Walker | l1=0 l2=0 l3=80 sm3=1 sd1=0 s1=0,8,16,24,32,40,48,56,64,72,80,88,96,80,60,40 s=80 cut=120
Pan Dancer | sd1=25 sd2=20 s1=0,100,0,100,20,80,20,80,40,60,40,60,0,100,50,50 s2=70,20,60,10,80,30,50,0,70,20,60,10,90,40,50,0
Gate Keeper | s=100 d=0 sd1=24 s1=100,0,100,100,0,100,0,0,100,0,100,100,0,100,100,0 vlev=0 cut=90 fenv=0
Slow Machine | div=2 sd1=5 s1=0,14,24,28,0,24,10,20,0,14,24,28,34,28,24,14 r=60 d=70
Triplet Dub | div=9 sd1=20 s1=80,20,50,10,70,30,60,0,90,20,40,10,101,0,0,0 dl1=60 dfb=65
Fast Bubble | div=10 sd1=5 s1=0,24,48,24,14,38,62,38,0,24,48,24,10,34,58,34 d=30 cut=80
Techno Tool | f1=12 f2=12 sd1=20 sd2=68 s1=30,70,20,90,40,60,10,80,30,70,20,100,40,60,10,50 s2=0,0,60,0,0,40,0,0,0,0,80,0,0,0,40,0 res=45
[DIGI]
Wave Forty | w3=39 w4=43 t4=54
FM Twins | w3=1 w4=1 f4=36 fm43=35 fm34=15
Cold Metal | w3=1 w4=1 f3=24 f4=43 rg43=70 d=80 s=30 r=60
Bit Ghost | hack=6 w3=20 w4=88 cut=100
Chip Lead | w3=2 l4=0 hack=9 s=100 cut=150 pan=3
Vector Bell | w3=12 w4=70 f4=48 fm43=20 d=72 s=0 r=70
Buzz Choir | w3=100 w4=104 t3=44 t4=56 a=40 s=100 r=60 cut=90
Data Pulse | w3=60 w4=61 rg43=30 rg34=30 lf1=80 la1=40 lt1=18
Shape Mover | w3=5 w4=90 lf1=18 la1=60 lt1=15 s=100 a=30 r=56
Digi Brass | w3=2 w4=2 t4=56 cut=60 fenv=+45 fa=26 fd=60 fs=60 s=90
TZ Orbit | w3=1 w4=1 l3=40 l4=0 l1=80 w1=1 m1s=23 m1a=+50 m1d=69 cut=130 s=90
TZ Breaker | w1=1 w2=1 l1=70 l2=50 l3=0 l4=0 m1s=24 m1a=+70 m1d=70 f4=36 w4=1 cut=120 s=80
Spectral Reed | w3=33 w4=34 t3=47 t4=54 cut=110 a=14 s=90
[DRONE]
Blue Whale | f1=0 f2=0 f3=12 f4=12
Engine Room | f1=0 f2=0 w1=53 grg=1 noi=20 cut=44 fbl=35 fbf=6
Deep Signal | w1=1 w2=1 f3=12 w3=40 w4=41 cut=70 lf3=4 la3=60 lt3=26 fbl=40
Solar Static | noi=60 l1=20 l2=20 model=2 cut=70 res=60 la1=70
Monk Tunnel | model=11 f1=0 f2=7 cut=50 res=60 la1=50
Feedback Sea | fbl=70 fbf=18 l1=30 l2=0 l3=20 l4=0 dfl=30 cut=60
Rust Cathedral | rg43=60 rg34=40 f3=7 f4=19 cut=80 res=30 dist=20
Two Moons | f1=0 f2=7 l3=0 l4=0 spl=50 res=40 lf1=5 la1=60
Comb Cavern | model=10 res=85 noi=30 l1=30 l2=0 l3=0 l4=0 la1=70 cut=60
[PERC]
Evolver Kick | f1=0 w1=1 l2=0 cut=90 fenv=0 e3a=+70 e3t=1 e3d=26 e3s=0 d=44 kmod=5
Hard Kick | f1=0 w1=1 l2=0 cut=100 fenv=0 e3a=+90 e3t=1 e3d=20 d=48 dist=50
Blue Snare | w1=1 f1=36 l1=50 l2=0 noi=70 cut=120 hp=20 fenv=0 e3a=+30 e3t=1 e3d=18 d=36
Clap Trap | l1=0 l2=0 noi=90 model=2 cut=90 res=35 fenv=0 lf1=140 lw1=1 la1=60 lt1=24 d=38
Closed Hat | l1=0 l2=0 noi=80 l3=20 l4=0 f3=100 f4=107 rg43=80 hp=80 cut=164 fenv=0 d=20 r=16
Open Hat | l1=0 l2=0 noi=70 l3=30 l4=0 f3=100 f4=107 rg43=80 hp=80 cut=164 fenv=0 d=50 r=44
Tom Orbit | w1=1 l2=0 f1=24 cut=100 fenv=0 e3a=+35 e3t=1 e3d=36 d=46
Zap Gun | w1=0 l2=0 f1=36 e3a=+99 e3t=5 e3d=24 cut=120 fenv=+30 res=40 d=34
Metal Tick | l1=0 l2=0 l3=70 l4=0 f3=84 f4=91 rg43=90 cut=160 hp=50 fenv=0 d=26
Wood Block | w1=1 l2=0 f1=60 cut=110 fenv=0 d=24 r=20 e3a=+15 e3t=1 e3d=14
Rim Blue | w1=53 l2=0 f1=67 noi=20 hp=40 cut=140 d=18 r=14 fenv=0
[FX]
Laser Rain | lf1=60 lw1=1 la1=120 lt1=5 cut=120 res=30
Falling Star | e3a=-80 e3t=5 e3d=90 e3s=0 f1=60 f2=60 cut=140 r=80
Radio Ghost | hack=8 noi=20 lf1=88 lw1=4 la1=80 lt1=20 model=2 res=50 cut=80
Rising Tide | e3a=+70 e3t=20 e3at=95 e3s=100 noi=60 l1=20 l2=20 cut=20 res=40 fenv=0 a=60
Helicopter | noi=80 l1=20 l2=0 lf1=62 lw1=3 la1=100 lt1=24 vlev=0 cut=60 fenv=0
Robot Talk | model=11 lf1=70 lw1=4 la1=90 lt1=20 res=70 w1=23
Random Lab | lf1=84 lw1=4 la1=60 lt1=5 lf2=76 lw2=4 la2=80 lt2=20 cut=80 res=40
Tape Crash | grg=1 dfb=85 dl1=70 lf1=20 la1=30 lt1=31 noi=30
Alarm Blue | lf1=70 lw1=3 la1=24 lt1=5 w1=53 l2=0 cut=120
"""
def pack(d): return [x for i in range(0, len(d), 7) for x in [sum((b >> 7) << j for j, b in enumerate(d[i:i + 7]))] + [b & 127 for b in d[i:i + 7]]]
out, fam, names, L = [], "", set(), []
for l in SETS.strip().splitlines():
    if l.startswith("["): F = l[1:-1]; fam = FAM[F]; continue
    n, s = (x.strip() for x in l.split("|")); L.append((n, F, fam + " " + s))
L.append(("Init", "KEYS", ""))
assert len(L) == 128, len(L)
# levels, from measuring every preset (plugin/examples/levels.rs)
LEV = {"Growl Plate": "dist=8 vol=50", "Rust Cathedral": "dist=4 vol=45", "Hard Kick": "dist=16 vol=50", "Screamer": "dist=25 vol=55", "Two Moons": "vol=60", "Toy Organ": "vol=65", "Evolved Acid": "cut=38 vol=100", "Diode Bite": "cut=44 vol=100", "Croydon Sub": "l1=100 vol=100 cut=54", "Dub Weight": "vol=100 cut=50", "Ladder It Over": "vol=100", "Ladder Lead": "vol=100", "Vowel Lead": "vol=100 l1=100 l2=100",
 "Blue Snare": "l1=100 noi=100 vol=100 cut=150", "Closed Hat": "noi=100 l3=60 hp=50 vol=100 d=28", "Open Hat": "noi=100 hp=60 vol=95", "Metal Tick": "l3=100 hp=25 vol=100 d=34", "Rim Blue": "l1=100 noi=60 hp=15 vol=100 d=28", "Wood Block": "l1=100 vol=100 d=30", "Helicopter": "noi=100 l1=60 cut=120 vlev=30 vol=100", "Tom Orbit": "vol=100", "Deep Signal": "vol=100 l1=100 l2=100", "Engine Room": "vol=100", "Solar Static": "vol=100 cut=90", "Radio Ghost": "vol=100", "Clap Trap": "vol=100"}
L = [(n, F, s + (" vol=100 l1=85 l2=85" if F == "PAD" and "l1=" not in s.split("e3")[0][len(FAM["PAD"]):] else " vol=100" if F in ("PAD", "DIGI") else "") + " " + LEV.pop(n, "")) for n, F, s in L]; assert not LEV, LEV
for i, (n, F, s) in enumerate(L):
    assert len(n) <= 15 and n not in names, n; names.add(n); p = init(); f = 0
    for kv in s.split():
        k, v = kv.split("=")
        if k == "model": f = int(v); continue
        if re.fullmatch("s[1-4]", k): st = list(map(int, v.split(","))); assert len(st) == 16, n; p[112 + int(k[1]) * 16:128 + int(k[1]) * 16] = st; continue
        j = KEY[k]; x = int(v); x += 99 if j in BI else 0; assert SP[j][0] <= x <= SP[j][1], (n, kv); p[j] = x
    if F == "SEQ" or any(p[56:60]): pass
    h = [0xF0, 1, 32, 1]; out += h + [2, 0, i] + pack(p) + [0xF7] + h + [17, 0, i] + list(n.ljust(16).encode()) + [0xF7]
    if f: out += [0xF0, 0x7D, 0x42, 0x45, 0, i, f, 0xF7]
os.makedirs(R + "/art", exist_ok=True); open(R + "/art/blue-bank.syx", "wb").write(bytes(out)); print(len(L), "presets,", len(out), "bytes")
