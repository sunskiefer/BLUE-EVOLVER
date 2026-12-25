#!/usr/bin/env python3
"""BLUE-EVOLVER skin step (vst.json "skin_post"): MPC draws nothing of its own on the pages: every page is the key colour the screen code
paints over, with the marker pixels that say which page it is, and one small patch per instance number. The knobs MPC handles
(touch, focus, data wheel, Q-Links) stay, with an empty picture. Colours and places as in src/marks.h."""
import json, os, re, sys
from PIL import Image
sk = os.path.join(sys.argv[1], "Plugin Skins"); sk = sk if os.path.isdir(sk) else sys.argv[1]
H = open(os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "src-c", "marks.h")).read()
D = lambda n: int(re.search(r"#define %s (\d+)" % n, H).group(1))
marks = lambda n: [tuple(map(int, c.split(","))) for c in re.findall(r"\{(\d+, \d+, \d+)\}", re.search(n + r"\[3\]\[3\] = (.+);", H).group(1))]
TL, BR, KEY = marks("MARK_TL"), marks("MARK_BR"), (6, 14, 4)
t = json.load(open(os.path.join(sk, "TUI.json"))); defs = t["pageData"]["componentDefinitions"]["localComponentDefinitions"]
Image.new("RGBA", (62, 62 * 128), (0, 0, 0, 0)).save(os.path.join(sk, "sh_none.png"))
for i in range(8): Image.new("RGB", (8, 8), (D("ID_R"), D("ID_G0") + i * D("ID_STEP"), D("ID_B"))).save(os.path.join(sk, "sh_id_%d.png" % i))
page = 0; used = set(); knobs = 0
for d in defs:
    v = d["value"]; comps = v.get("componentsData", [])
    if comps and comps[0]["componentData"]["name"] == "Background":
        bg = comps[0]; im = Image.new("RGB", (1280, 628), KEY); fourth = (D("PAGE_MARK_R0") + page * D("PAGE_MARK_STEP"), D("PAGE_MARK_G"), D("PAGE_MARK_B"))
        for (x0, y0, m) in ((0, 0, TL), (1278, 626, BR)):
            for k, c in enumerate(m + [fourth]): im.putpixel((x0 + k % 2, y0 + k // 2), c)
        n = "sh_bg_%d.png" % page; im.save(os.path.join(sk, n)); bg["componentData"]["data"]["image"] = n; used.add(n); page += 1
        ids = []
        for i in range(8):
            c = json.loads(json.dumps(bg)); c["componentData"]["name"] = "id"; c["componentData"]["data"]["image"] = "sh_id_%d.png" % i
            c["bounds"]["bounds"] = "%d %d 8 8" % (D("ID_X"), D("ID_Y")); c["bounds"]["additionalInvalidatingHandles"] = ["IndexedEnabling/%d/8/Parameter 0" % i]; ids.append(c)
        comps[1:1] = ids
    for c in comps:
        if c["componentData"].get("type") == "Knob": c["componentData"]["data"]["filmStrip"] = "sh_none.png"; knobs += 1
    if re.match(r"shKnob(26|28|32|34|240|250)_", d["key"]):   # the small ones under tiles and names: a quick double tap there is two taps, not MPC's value pop-up
        v["actions"] = [a for a in v["actions"] if a["onAction"] == "Mouse Down"]
assert page == 16, page
json.dump(t, open(os.path.join(sk, "TUI.json"), "w"), indent=1)
for f in os.listdir(sk):
    if re.match(r"sh_(knob|bg).*\.png$", f) and f not in used: os.remove(os.path.join(sk, f))
print("skin_post: %d pages marked, %d knob kinds without a picture" % (page, knobs))
