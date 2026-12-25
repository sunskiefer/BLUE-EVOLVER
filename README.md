# BLUE-EVOLVER

**Bluebox, Zerosize Audio's emulation of the Dave Smith Instruments Evolver, running on Gen 2 MPCs.**

> **This is Zerosize Audio's instrument.** The emulation, the sound and the whole look are theirs: <https://github.com/zerosize-audio/bluebox>.
> L'Cronx made the MPC OS port. If you like it, thank them first.

> **Pre-release, untested on hardware.** 0.1.0 has only run in an ARM emulator. It is out for testers, and we are waiting to hear back from them. Expect faults.

![HOME](docs/img/01_HOME.png)

| | |
|---|---|
| **Version** | 0.1.0 pre-release, a port of Bluebox 0.2.4 |
| **Kind** | Instrument, VST2, mono like the original, or 4 voices |
| **Runs on** | Gen 2 MPCs only (64-bit). Not the Akai Force or first-generation MPCs |
| **Tested** | **Untested on a real device**, waiting for testers. Checked in an ARM emulator only |
| **Licence** | MIT or Apache-2.0, the same as Bluebox |

## You need the synth's OS

BLUE-EVOLVER runs the Evolver's real operating system. It belongs to Sequential, who publish it for free, and it is not included. **Without it there is no sound.**

1. Download `Evolver Desktop Service Documentation.zip` from [Sequential support](https://support.sequential.com/hc/en-gb/articles/25146994469394-Evolver-Desktop-Service-Documentation) and `Evolver_OS+ReadMes.zip` from [Updating Evolver OS](https://sequential.com/updating-evolver-os/).
2. Copy both zips, as they are, to an SD card, USB drive or the internal drive.
3. In BLUE-EVOLVER, open the **SETUP** page, press **CHOOSE OS FILES** and load the first zip. Then do the same with the second.

That also brings in the 1,024 factory programs. You do this once. The **[user guide](docs/USER_GUIDE.md)** goes through every step, including saving your own presets and importing other people's.

## Presets

- **128 built in**, made for this port.
- **Sequential's two factory sets of 512**, from your own download.
- **Your own, without a limit.** STORE adds to MY PRESETS. Banks are plain Evolver `.syx` dumps.

## For testers

Please open an [issue](https://github.com/sunskiefer/BLUE-EVOLVER-/issues) with your MPC model and MPC OS version, and tell us:

1. Does the page show, and are all 16 page tabs there?
2. Do both OS zips load, and does SETUP say RUNNING?
3. What does SPEED on the SETUP page say, with 1 voice and with 4? Any crackling?
4. Do the Q-Links, touch and the data wheel work on every page?
5. Does the sequencer follow the MPC's transport and tempo?
6. Does a saved project come back the same?

## The pages

| | |
|---|---|
| ![PROGRAMS](docs/img/02_PROGRAMS.png) | ![OSC 1-2](docs/img/03_OSC_1-2.png) |
| ![FILTER](docs/img/06_FILTER.png) | ![AMP](docs/img/08_AMP.png) |
| ![MOD](docs/img/11_MOD.png) | ![SEQ](docs/img/13_SEQ.png) |

All 16 are in [docs/img](docs/img).

## Install

On **MPC OS 3.10.1 and later**, no script is needed:

1. On the MPC, turn on Preferences, Enhancements, **External Plugin Support**.
2. Unzip `BLUE-EVOLVER-0.1.0-mpc-sdk.zip` and copy the folder `L'Cronx - VST - BLUE-EVOLVER` into `VST2 Plugins` at the top of a drive. Create `VST2 Plugins` if it isn't there.
3. Restart the MPC and add BLUE-EVOLVER to a plugin track.

For older 3.x versions and the scripted install, `BLUE-EVOLVER-0.1.0-mpc-aarch64.zip` has `install.sh` and `uninstall.sh`. Its `INSTALL.md` has the steps, by script and by hand.

The installer keeps `data/user` (your OS and presets). When you update by hand, copy the new folder over the old one; don't delete the old one first.

## What the port changes

- The original's window is spread over 16 pages, in the original's order, with touch, Q-Links and the data wheel.
- Bluebox's engine runs a shorter time ahead of the MPC than its 32 ms, so pads answer sooner.
- A mono voice runs on one core. If a machine is too slow for that, it moves to several, which is Bluebox's own way.
- Added: the built-in bank, MY PRESETS, a folder browser, reading the zips, and import by dropping files in a folder.
- The page is painted into MPC's own picture, so it also shows on late MPC OS versions.

The changed files are listed in [THIRD-PARTY.txt](THIRD-PARTY.txt).

## Build it

Rust 1.97 or later, Python 3 with Pillow, and `aarch64-linux-gnu-gcc` with glibc 2.39 or older: `./build.sh`, then `./release.sh`. Control positions are in `layout/layout.txt`.

## Credits

- **Zerosize Audio:** Bluebox, cb-spmp, and the design
- **L'Cronx:** the MPC OS port and the built-in presets
- **open-mpc / sd88me and contributors:** the MPC plugin wrapper and release tools
- **Vercel and basement.studio:** the Geist typefaces

Evolver, Sequential, Dave Smith Instruments, Akai and MPC are trademarks of their owners. This project is not affiliated with or endorsed by them.
