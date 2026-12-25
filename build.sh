#!/usr/bin/env bash
# BLUE-EVOLVER for Gen 2 MPCs (aarch64, MPC OS 3.x). Needs: Rust 1.97+, python3 with Pillow, aarch64-linux-gnu-gcc (glibc 2.39 or older).  ./build.sh -> build/package
set -euo pipefail
cd "$(dirname "$0")"; W=third_party/mpc-vst-plugins; NAME="L'Cronx - VST - BLUE-EVOLVER"; VER="$(cat VERSION)"; BD=build/arm64; T=aarch64-unknown-linux-gnu; CC="${CC_ARM64:-aarch64-linux-gnu-gcc}"; GMAX=2.39
mkdir -p build/tools "$BD"; python3 tools/gen.py
[ -x build/tools/shadow_art ] || gcc -O2 -w -I$W/tools/vendor/force-shadow/tools -x c -o build/tools/shadow_art $W/tools/shadow_art.c -lm
rm -rf build/skin; SHADOW_ART="$PWD/build/tools/shadow_art" python3 $W/tools/gen_vst.py vst.json 2>&1 | grep -vE "filmstrip is over|QLINK Q-Link" || true
[ -f build/params.h ] && [ -f "build/skin/$NAME/Plugin Skins/sh_none.png" ]
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER="$CC" CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/build/cargo}" RUSTFLAGS="-C target-cpu=cortex-a76 --remap-path-prefix=$PWD=/blueevolver --remap-path-prefix=$HOME=/home --remap-path-prefix=$(dirname "$PWD")=/src"
cargo build ${CARGO_EXTRA:-} --release -p blueevolver --lib --target $T
CO="-O2 -fPIC -fvisibility=hidden -ffunction-sections -fdata-sections -mcpu=cortex-a76 -DNDEBUG=1 -D_FILE_OFFSET_BITS=64 -Isrc-c -Ibuild -I$W/wrapper"
for f in src-c/screen.c src-c/frame_hook.c src-c/log.c $W/wrapper/vst2_wrap.c; do $CC $CO -std=gnu11 -w -c "$f" -o "$BD/$(basename "$f").o"; done
printf '{\n  global: VSTPluginMain;\n  local: *;\n};\n' > "$BD/exports.map"
$CC -shared -fPIC -Wl,--no-undefined -Wl,--version-script="$BD/exports.map" -Wl,--gc-sections -Wl,-s "$BD"/{vst2_wrap,screen,frame_hook,log}.c.o "$CARGO_TARGET_DIR/$T/release/libblueevolver.a" -lm -ldl -lpthread -lgcc_s -lc -o "$BD/blueevolver.so"
MAXV="$(readelf -V "$BD/blueevolver.so" | grep -o 'GLIBC_[0-9.]*' | sed 's/GLIBC_//' | sort -uV | tail -1)"; [ "$(printf '%s\n%s\n' "$MAXV" "$GMAX" | sort -V | tail -1)" = "$GMAX" ] || { echo "needs glibc $MAXV"; exit 1; }
readelf -d "$BD/blueevolver.so" | grep NEEDED; echo "highest glibc symbol: $MAXV"
for s in "BLUE-EVOLVER's page found" "frame mode: painted" "NEEDS THE SYNTH"; do grep -qaF "$s" "$BD/blueevolver.so" || { echo "missing in blueevolver.so: $s"; exit 1; }; done
P="build/package/$NAME"; rm -rf build/package; mkdir -p "$P/data/user/banks"; cp -r "build/skin/$NAME/." "$P/"; cp "$BD/blueevolver.so" "$P/"; cp layout/layout.txt "$P/data/"; cp docs/user-readme.txt "$P/data/user/README.txt"
echo "-> $P ($(du -sh build/package | cut -f1))"
