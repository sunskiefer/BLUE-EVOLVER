"""the pretend MPC's pages: MPC's own picture of each BLUE-EVOLVER page from the packaged skin"""
import os, sys
import numpy as np
from PIL import Image
sk, out = sys.argv[1] + "/Plugin Skins/", sys.argv[2]; os.makedirs(out, exist_ok=True); rng = np.random.default_rng(3)
for pg in range(16):
    land = np.zeros((800, 1280, 3), np.uint8) + 24; land[:86] = rng.integers(0, 90, (86, 1280, 3)); p = np.array(Image.open(sk + "sh_bg_%d.png" % pg).convert("RGB")); p[0:8, 4:12] = np.array(Image.open(sk + "sh_id_0.png").convert("RGB")); land[86:714] = p
    b = np.zeros((800, 1280, 4), np.uint8) + 255; b[..., 0], b[..., 1], b[..., 2] = land[..., 2], land[..., 1], land[..., 0]; b.tofile(out + "/page%d.raw" % pg)
