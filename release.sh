#!/usr/bin/env bash
# BLUE-EVOLVER: the zips.  ./release.sh        aarch64 + sdk (NOBUILD=1: pack what is already built)
set -euo pipefail
cd "$(dirname "$0")"; VER="$(cat VERSION)"; REL=third_party/mpc-release-tools; mkdir -p dist; rm -rf dist/*
for A in aarch64; do
  [ -n "${NOBUILD:-}" ] || ./build.sh; BD=build/arm; [ $A = aarch64 ] && BD=build/arm64
  P="build/package"; [ $A = aarch64 ] && P=build/package
  python3 $REL/release.py --so $BD/blueevolver.so --id blue-evolver --repo sunskiefer/BLUE-EVOLVER- --skin "build/skin/L'Cronx - VST - BLUE-EVOLVER" --extra "$P/L'Cronx - VST - BLUE-EVOLVER/data:data" --user-data data/user \
    --entry build/pluginlist-entry.xml --version "$VER" --license "MIT OR Apache-2.0" --about "BLUE-EVOLVER: Bluebox, the DSI Evolver emulation by Zerosize Audio, on Gen 2 MPCs. Port by L'Cronx." -o dist/tmp
  Z="BLUE-EVOLVER-$VER-mpc-$A.zip"; S="$(mktemp -d)"; unzip -q "dist/tmp/$Z" -d "$S"; T="$S/BLUE-EVOLVER-$VER"; mkdir -p "$T/docs"
  cp README.md CHANGELOG.md LICENSE LICENSE-MIT LICENSE-APACHE THIRD-PARTY.txt "$T/"; cp docs/USER_GUIDE.md "$T/docs/"
  python3 - "$T" <<'PY'
import hashlib, os, sys
t = sys.argv[1]; r = []
for d, _, f in os.walk(t):
    for x in sorted(f):
        p = os.path.join(d, x); q = os.path.relpath(p, t)
        if q != "SHA256SUMS": r.append((q, hashlib.sha256(open(p, "rb").read()).hexdigest()))
open(os.path.join(t, "SHA256SUMS"), "w").write("".join("%s  %s\n" % (h, q) for q, h in sorted(r)))
PY
  for f in install.sh uninstall.sh; do sh -n "$T/$f"; done; (cd "$T" && sha256sum -c SHA256SUMS >/dev/null)
  (cd "$S" && find "BLUE-EVOLVER-$VER" -type f | LC_ALL=C sort | zip -q -9 -X "$OLDPWD/dist/$Z" -@); rm -rf "$S"; echo "sh -n and SHA256SUMS fine: $Z"
done
python3 $REL/sdk_zip.py "dist/BLUE-EVOLVER-$VER-mpc-sdk.zip" "dist/BLUE-EVOLVER-$VER-mpc-aarch64.zip"
rm -rf dist/tmp; ls -l dist
