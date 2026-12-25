#!/usr/bin/env python3
"""BLUE-EVOLVER: layout/layout.txt (where every control sits: the one placement file) + the lists below (what they are)
-> params.json, layout.conf, vst.json (the MPC side: invisible knobs under the drawn ones) and plugin/src/gen.rs (what is drawn and touched)."""
import json, os, re
R = os.path.dirname(os.path.dirname(os.path.abspath(__file__))); J = lambda *a: os.path.join(R, *a); os.makedirs(J("build"), exist_ok=True)
VER = open(J("VERSION")).read().strip()
PAGES = ["HOME", "PROGRAMS", "OSC 1-2", "OSC 3-4", "MIX", "FILTER", "F.ENV", "AMP", "ENV 3", "LFO", "MOD", "CTRL", "SEQ", "FX", "ANALYZER", "SETUP"]
N = lambda k, n, lo=0, hi=127, d=0: dict(key=k, name=n, min=lo, max=hi, default=d, display="int", dynamic_display=True)
O = lambda k, n, o, d=0: dict(key=k, name=n, options=o, default=d, qlink_ticks=3)
# ---- host parameters. Never reorder (params.lock). The 128 program settings are the instrument's own, in its order (upstream/bluebox/src/table.rs); then the 64 steps
T = open(J("upstream", "bluebox", "src", "table.rs")).read(); T = T[T.index("pub const PROGRAM"):]; SPEC = [(n, s, int(a), int(b), f) for n, s, a, b, f in re.findall(r'p\("([^"]+)", "([^"]+)", (\d+), (\d+), (\w+)\)', T)]; assert len(SPEC) == 128
INIT = [0] * 192
for o in range(4): INIT[o * 4] = 24; INIT[o * 4 + 1] = 50
for i, v in {3: 100, 7: 100, 5: 53, 16: 120, 17: 99, 20: 100, 25: 100, 28: 100, 29: 20, 30: 3, 31: 75, 54: 2, 55: 37, 66: 120, 67: 6, 70: 2, 80: 1}.items(): INIT[i] = v
for i in (48, 86, 91, 94, 97, 114, 116, 118, 120, 122, 124, 126): INIT[i] = 99
SMALL = {"Switch": ["OFF", "ON"], "Poles": ["2-POLE", "4-POLE"], "EnvCurve": ["EXP", "LIN"], "LfoShape": ["TRI", "REV SAW", "SAW", "SQUARE", "RANDOM"], "Pan": ["L/R FULL", "L/R MOST", "L/R SOME", "MONO", "R/L SOME", "R/L MOST", "R/L FULL"], "KeyMode": ["LOW", "LOW RETRIG", "HIGH", "HIGH RETRIG", "LAST", "LAST RETRIG"], "ExtMode": ["STEREO", "LEFT", "RIGHT", "L AUD R CTL"], "ShapeMod": ["OFF", "SEQ 1", "SEQ 2", "SEQ 3", "SEQ 4"]}
P = [O("inst", "BLUE-EVOLVER", [str(i) for i in range(1, 9)]), O("view", "VIEW", ["Main", "List"]), dict(key="wheel", name="LIST", min=0, max=100, default=50, dynamic_display=True), dict(N("preset", "PRESET", 0, 511), nudge_pct=2)]
for i, (n, s, lo, hi, f) in enumerate(SPEC): P.append(O("p%d" % i, n.upper(), SMALL[f], INIT[i]) if f in SMALL else N("p%d" % i, n.upper(), lo, hi, INIT[i]))
for t in range(4): P += [N("s%d" % (t * 16 + i), "SEQ %d STEP %d" % (t + 1, i + 1), 0, 102 if t == 0 else 101) for i in range(16)]
MODELS = ["CEM LOW", "CEM HIGH", "CEM BAND", "CEM NOTCH", "CEM PHASER", "LADDER", "SVF LOW/HI", "SVF BP/NTCH", "SALLEN-KEY", "DIODE", "COMB", "FORMANT"]
P.append(O("model", "FILTER MODEL", MODELS))
IX = {p["key"]: i for i, p in enumerate(P)}
# ---- controls: page, id, type, label, key. Places are in layout/layout.txt
col = lambda i, n: int(28 + 1224 * (i + .5) / n + .5)
C = []; D = {}   # D: first places, used only when layout.txt has none
def add(pg, i, t, l, key, *at): C.append((pg, i, t, l, key)); D[pg, i] = at
def row(pg, ks, y, r):
    for n, (k, l) in enumerate(ks): add(pg, k, "knob", l, k, col(n, len(ks)) - r, y - r, 2 * r, 2 * r + 52)
mw = lambda s: int(len(s) * 18)
def pills(pg, x, y, ks, g=12):
    for (k, l) in ks: w = mw(l) + 76; add(pg, k.replace("=", "_"), "pill", l, k, x, y, w, 56); x += w + g
add("HOME", "init", "btn", "INIT", "", 744, 12, 116, 56); add("HOME", "seq", "pill", "SEQ START", "", 872, 12, 228, 56); add("HOME", "panic", "btn", "PANIC", "", 1112, 12, 140, 56)
add("HOME", "prev", "chev", "<", "", 20, 98, 72, 110); add("HOME", "next", "chev", ">", "", 360, 98, 72, 110); add("HOME", "amount", "slider", "AMOUNT", "", 590, 176, 200, 52)
add("HOME", "scope", "step", "", "@scope", 896, 102, 356, 60); add("HOME", "random", "btn1", "RANDOM", "", 896, 174, 200, 56); add("HOME", "undo", "btn", "UNDO", "", 1108, 174, 144, 56)
row("HOME", [("p16", "CUTOFF"), ("p17", "ENV"), ("p22", "RES"), ("p26", "ATTACK"), ("p27", "DECAY"), ("p29", "REL"), ("p36", "DELAY"), ("p31", "VOL")], 452, 66)
for k, l, x, y, w, t in (("load", "LOAD", 892, 258, 360, "btn1"), ("store", "STORE", 892, 346, 174, "btn"), ("revert", "REVERT", 1078, 346, 174, "btn"), ("import", "IMPORT", 892, 434, 174, "btn"), ("export", "EXPORT", 1078, 434, 174, "btn"), ("name", "NAME", 892, 522, 174, "btn"), ("init2", "INIT", 1078, 522, 174, "btn")): add("PROGRAMS", k, t, l, "", x, y, w, 72)
add("PROGRAMS", "bank", "step", "", "@bank", 620, 8, 632, 56); add("PROGRAMS", "list", "list", "", "", 28, 80, 822, 540)
def cells(pg, ks, y, r, x0, x1):
    for n, (k, l) in enumerate(ks): cx = int(x0 + (x1 - x0) * (n + .5) / len(ks)); add(pg, k, "knob", l, k, cx - r, y - r, 2 * r, 2 * r + 52)
for o, y in ((0, 186), (1, 452)): b = o * 4; cells("OSC 1-2", [("p%d" % b, "FREQ"), ("p%d" % (b + 1), "FINE"), ("p%d" % (b + 2), "SHAPE"), ("p%d" % (b + 3), "LEVEL"), ("p%d" % (64, 68)[o], "GLIDE")], y, 80, 200, 1252)
add("OSC 1-2", "p65", "pill", "SYNC", "p65", 28, 470, 148, 56)
for o, y, g in ((2, 190, (72, 74, 73, 75)), (3, 466, (76, 78, 77, 79))): b = o * 4; cells("OSC 3-4", [("p%d" % b, "FREQ"), ("p%d" % (b + 1), "FINE"), ("p%d" % (b + 2), "WAVE"), ("p%d" % (b + 3), "LEVEL"), ("p%d" % g[0], "GLIDE"), ("p%d" % g[1], "S.MOD"), ("p%d" % g[2], "FM"), ("p%d" % g[3], "RING")], y, 60, 28, 1252)
add("MIX", "p71", "step", "KEY MODE", "p71", 28, 120, 390, 60); add("MIX", "p62", "step", "EXT MODE", "p62", 446, 120, 390, 60); add("MIX", "p31b", "step", "VOICES", "@voices", 862, 120, 390, 60)
row("MIX", [("p60", "NOISE"), ("p61", "EXT IN"), ("p63", "IN HACK"), ("p69", "SLOP"), ("p70", "BEND")], 400, 92)
add("FILTER", "p80", "seg", "", "p80", 28, 86, 330, 60); add("FILTER", "model", "step", "", "model", 862, 86, 390, 60)
row("FILTER", [("p16", "CUTOFF"), ("p22", "RES"), ("p17", "ENV"), ("p23", "KEY")], 250, 72); row("FILTER", [("p81", "VELO"), ("p82", "AUDIO"), ("p83", "SPLIT"), ("p84", "HIPASS")], 494, 72)
row("F.ENV", [("p18", "ATTACK"), ("p19", "DECAY"), ("p20", "SUSTAIN"), ("p21", "RELEASE"), ("p17", "AMOUNT"), ("p81", "VELO")], 440, 84)
add("AMP", "p30", "step", "PAN", "p30", 690, 120, 270, 60); add("AMP", "gate", "step", "VCA GATE", "@gate", 982, 120, 270, 60); add("AMP", "p88", "seg", "", "p88", 910, 214, 300, 60)
row("AMP", [("p26", "ATTACK"), ("p27", "DECAY"), ("p28", "SUS"), ("p29", "REL"), ("p24", "VCA"), ("p25", "ENV"), ("p89", "VELO"), ("p31", "VOL")], 440, 66)
add("ENV 3", "p49", "step", "DESTINATION", "p49", 690, 152, 562, 72); row("ENV 3", [("p112", "DELAY"), ("p50", "ATTACK"), ("p51", "DECAY"), ("p52", "SUSTAIN"), ("p53", "RELEASE"), ("p48", "AMOUNT"), ("p113", "VELO")], 440, 78)
for i, b in enumerate((40, 44, 104, 108)):
    y = 122 + i * 125; add("LFO", "p%d" % (b + 1), "step", "", "p%d" % (b + 1), 130, y + 28, 270, 60); add("LFO", "p%d" % b, "knobv", "", "p%d" % b, 456, y + 8, 100, 100); add("LFO", "p%d" % (b + 2), "knobv", "", "p%d" % (b + 2), 636, y + 8, 100, 100); add("LFO", "p%d" % (b + 3), "step", "", "p%d" % (b + 3), 800, y + 28, 430, 60)
for i, b in enumerate((85, 90, 93, 96)):
    y = 122 + i * 125; add("MOD", "p%d" % b, "step", "", "p%d" % b, 130, y + 28, 390, 60); add("MOD", "p%d" % (b + 1), "knobv", "", "p%d" % (b + 1), 600, y + 8, 100, 100); add("MOD", "p%d" % (b + 2), "step", "", "p%d" % (b + 2), 800, y + 28, 430, 60)
for i, b in enumerate((118, 120, 122, 124, 126, 114, 116)):
    x, y = 28 + i % 2 * 618, 86 + (i >> 1) * 133; add("CTRL", "p%d" % b, "knobv", "", "p%d" % b, x + 156, y + 10, 100, 100); add("CTRL", "p%d" % (b + 1), "step", "", "p%d" % (b + 1), x + 280, y + 30, 312, 60)
add("SEQ", "track", "seg", "", "@track", 130, 84, 300, 56); add("SEQ", "tdst", "step", "", "@tdst", 446, 82, 390, 60); add("SEQ", "seqm", "seg", "", "@seqm", 862, 84, 230, 56); add("SEQ", "seq", "pill", "RUN", "", 1106, 84, 146, 56)
add("SEQ", "bars", "bars", "", "", 28, 156, 1224, 292)
add("SEQ", "p67", "step", "CLOCK DIV", "p67", 28, 552, 190, 60); add("SEQ", "p54", "step", "TRIGGER", "p54", 230, 552, 300, 60); add("SEQ", "p55", "step", "TRANSPOSE", "p55", 542, 552, 190, 60); add("SEQ", "p66", "step", "TEMPO", "p66", 744, 552, 180, 60)
add("SEQ", "rst", "btn", "RST", "", 940, 552, 92, 60); add("SEQ", "rest", "btn", "OFF", "", 1040, 552, 92, 60); add("SEQ", "srnd", "btn1", "RND", "", 1140, 552, 112, 60)
row("FX", [("p35", "TIME 1"), ("p36", "TAP 1"), ("p99", "TIME 2"), ("p100", "TAP 2"), ("p101", "TIME 3"), ("p102", "TAP 3"), ("p37", "FB DLY"), ("p38", "FB FLT")], 190, 62)
cells("FX", [("p32", "FB FREQ"), ("p33", "FB LEV"), ("p103", "DIST"), ("p39", "HACK"), ("p31", "VOL")], 462, 62, 28, 900); add("FX", "p34", "pill", "GRUNGE", "p34", 940, 400, 190, 56); add("FX", "p30", "step", "PAN", "p30", 940, 520, 312, 60)
add("ANALYZER", "hold", "btn", "HOLD", "", 864, 452, 186, 72); add("ANALYZER", "reset", "btn", "RESET", "", 1066, 452, 186, 72); add("ANALYZER", "fft", "step", "", "@fft", 864, 540, 388, 68)
add("SETUP", "osfile", "btn1", "CHOOSE OS FILES", "", 852, 90, 400, 72); add("SETUP", "import2", "btn", "IMPORT PRESETS", "", 852, 200, 400, 72)
for i, (k, l) in enumerate((("voices", "VOICES"), ("qual", "QUALITY"), ("hq", "EFFECTS"), ("math", "OSC 3/4"), ("sync", "SEQ CLOCK"), ("midich", "MIDI CH"), ("tz", "THRU-ZERO FM"), ("bg3d", "3D MODEL"))): add("SETUP", k, "step", l, "@" + k, 28 + i % 4 * 311, 344 + i // 4 * 106, 291, 60)
# ---- the placement file
LF = J("layout", "layout.txt"); pos, pg = {}, None
if os.path.exists(LF):
    for l in open(LF):
        m = re.match(r"\[(.+)\]", l)
        if m: pg = m.group(1)
        m = re.match(r"(\w+) (-?\d+),(-?\d+),(\d+),(\d+)\s*$", l)
        if m: pos[pg, m.group(1)] = tuple(map(int, m.groups()[1:]))
for k, v in D.items(): pos.setdefault(k, v)
with open(LF, "w") as f:
    f.write("# BLUE-EVOLVER: where every control sits on its page: id x,y,w,h in page pixels (1280 x 628). Change a line and build again: only that control moves.\n")
    for p in PAGES:
        f.write("\n[%s]\n" % p)
        for (q, i, *_ ) in C:
            if q == p: f.write("%s %d,%d,%d,%d\n" % ((i,) + tuple(pos[p, i])))
# ---- the MPC side
L = ["# BLUE-EVOLVER: generated by tools/gen.py. MPC's own part of the pages: invisible knobs under the drawn ones", "label_scale=1.7", "theme_bg=060e04", "theme_panel=060e04", "theme_line=060e04", "theme_ink=f4f7ff", "theme_accent=ff7a3d"]
Q = {p: [k[4] for k in C if k[0] == p and k[2] in ("knob", "knobv")] for p in PAGES}
Q["PROGRAMS"] = ["wheel"]; Q["SEQ"] = ["p66", "p67", "p54", "p55", "p56", "p57", "p58", "p59"]; Q["ANALYZER"] = ["p31"]; Q["SETUP"] = ["p31"]
L += ["qlinks_track = " + ",".join(Q["HOME"]), ""]
for p in PAGES:
    L.append("[tab %s]" % p)
    for (q, i, t, l, key) in C:
        if q != p: continue
        x, y, w, h = pos[p, i]
        if t in ("knob", "knobv"): r = w // 2; L.append('knob cx=%d cy=%d r=%d ns=0 vs=0 bw=%d label="" key=%s when=view:Main' % (x + r, y + r + 86, r, 2 * r, key))
        if t in ("step", "seg", "list", "bars"): L.append('knob cx=%d cy=%d r=%d ns=0 vs=0 bw=%d label="" key=wheel when=view:Main' % (x + w // 2, y + h // 2 + 86, min(h // 2 - 2, 240), min(w, 960)))
    L += ['knob cx=500 cy=432 r=250 ns=0 vs=0 bw=960 label="" key=wheel when=view:List', 'qlinks "%s" = %s' % (p, ",".join(Q[p])), ""]
open(J("layout.conf"), "w").write("\n".join(L)); json.dump(dict(params=P), open(J("params.json"), "w"), indent=1)
json.dump(dict(name="BLUE-EVOLVER", vendor="L'Cronx", uid="LcBE", version=int("%d%02d%02d" % tuple(map(int, VER.split(".")))), so="blueevolver.so", params="params.json", layout="layout.conf", skin_post="tools/skin_post.py", tile="art/tile.png", programs=dict(param="preset"), targets=["aarch64"],
     defines=dict(SAMPLE_ACCURATE=1, HAS_SONG_POS=1, PARAM_TEXT_MAX=48, MODULE_SUBDIR='"data"')), open(J("vst.json"), "w"), indent=1)
# ---- the plugin side
q = lambda s: json.dumps(s, ensure_ascii=False)
G = ["// Generated by tools/gen.py: do not edit.", "pub const VERSION: &str = %s;" % q(VER), "pub const PAGES: [&str; %d] = %s;" % (len(PAGES), q(PAGES)), "#[derive(Clone, Copy, PartialEq, Eq, Debug)] #[allow(non_camel_case_types, dead_code)] #[repr(usize)] pub enum K { %s }" % ", ".join(p["key"] for p in P),
     "pub const N: usize = %d;" % len(P), "pub struct Prm { pub key: &'static str, pub name: &'static str, pub min: i32, pub max: i32, pub def: i32, pub opts: &'static [&'static str] }", "pub static PRM: [Prm; N] = ["]
for p in P: o = p.get("options"); G.append("  Prm { key: %s, name: %s, min: %d, max: %d, def: %d, opts: &%s }," % (q(p["key"]), q(p["name"]), 0 if o else p["min"], len(o) - 1 if o else p["max"], p["default"], q(o or [])))
G += ["];", "#[derive(Clone, Copy, PartialEq, Eq, Debug)] pub enum T { Knob, KnobV, Pill, Step, Seg, Btn, Btn1, Chev, Slider, Bars, List }", "/// key: a parameter (n >= 0), one value of it (val >= 0), or something of the pages' own (own)",
      "pub struct Ctl { pub page: usize, pub id: &'static str, pub t: T, pub label: &'static str, pub n: i32, pub val: i32, pub own: &'static str, pub x: i32, pub y: i32, pub w: i32, pub h: i32 }", "pub static CTL: [Ctl; %d] = [" % len(C)]
TN = dict(knob="Knob", knobv="KnobV", pill="Pill", step="Step", seg="Seg", btn="Btn", btn1="Btn1", chev="Chev", slider="Slider", bars="Bars", list="List")
for (p, i, t, l, key) in C:
    own = key[1:] if key.startswith("@") else ""; k, _, v = ("" if own else key).partition("="); n = IX[k] if k else -1
    G.append("  Ctl { page: %d, id: %s, t: T::%s, label: %s, n: %d, val: %s, own: %s, x: %d, y: %d, w: %d, h: %d }," % ((PAGES.index(p), q(i), TN[t], q(l), n, v or "-1", q(own)) + tuple(pos[p, i])))
open(J("plugin", "src", "gen.rs"), "w").write("\n".join(G) + "\n];\n")
print("gen: %d controls, %d parameters" % (len(C), len(P)))
