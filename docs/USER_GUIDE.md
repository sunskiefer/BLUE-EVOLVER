# BLUE-EVOLVER user guide

BLUE-EVOLVER is Bluebox, Zerosize Audio's emulation of the Dave Smith Instruments Evolver, on Gen 2 MPCs. Port by L'Cronx.

**Start here:** BLUE-EVOLVER makes no sound until you give it the synth's own operating system (the "ROM"). You load it once. Part 1 shows how.

1. [Load the OS (ROM)](#1-load-the-os-rom)
2. [Load the factory programs](#2-load-the-factory-programs)
3. [The quick way: drop the files in one folder](#3-the-quick-way-drop-the-files-in-one-folder)
4. [Save your own presets](#4-save-your-own-presets)
5. [Bring in presets from other people](#5-bring-in-presets-from-other-people)
6. [Back up and share](#6-back-up-and-share)
7. [The sequencer](#7-the-sequencer)
8. [The pages](#8-the-pages)
9. [SETUP](#9-setup)
10. [If something goes wrong](#10-if-something-goes-wrong)

## What you need

Sequential (formerly Dave Smith Instruments) publishes the files for free, in two downloads:

| Download | What BLUE-EVOLVER takes from it | Needed? | Where |
|---|---|---|---|
| `Evolver Desktop Service Documentation.zip` | `Evolver_Main_3.0.hex`, the main OS | **Yes** | [Sequential support](https://support.sequential.com/hc/en-gb/articles/25146994469394-Evolver-Desktop-Service-Documentation) |
| `Evolver_OS+ReadMes.zip` | `Evolver_DSP_3.5.syx`, the DSP OS | **Yes** | [Updating Evolver OS](https://sequential.com/updating-evolver-os/) |
| the same zip | `Evolver_Programs_All_3-0.syx` and `Key_Programs_1.01.syx`, 512 factory programs each | No, but you want them | |

They belong to Sequential, so they are **not** in BLUE-EVOLVER.

**Leave them zipped.** BLUE-EVOLVER opens the zips itself and takes what it needs. Single files work too, and names don't matter: it looks inside.

Copy the two zips to an SD card, a USB drive, or the MPC's internal drive.

## 1. Load the OS (ROM)

1. Put BLUE-EVOLVER on a track and open it.
2. Go to the **SETUP** page (the last tab).
3. Press **CHOOSE OS FILES**.
4. Pick the drive, then the folder. Press a row to choose it, or turn the **data wheel** to move, and press **OPEN**. **UP** goes back.
5. Choose the first zip and press **LOAD**. It says what is still missing.
6. Press **CHOOSE OS FILES** again and load the second zip.
7. Wait a few seconds. SETUP shows `MAIN 3.0 · DSP 3.5` and **RUNNING**.

BLUE-EVOLVER keeps its own copy, so you can take the card or drive out. You never have to do this again, not for new tracks or new projects either.

## 2. Load the factory programs

If you loaded `Evolver_OS+ReadMes.zip` in part 1, **they are already in.** Otherwise press **IMPORT PRESETS** on SETUP and choose the zip or the `.syx` file.

To play them:

1. Go to **PROGRAMS**.
2. Press the arrows on the **bank** box at the top right.
3. Move through the list with the data wheel, or press a name. Drag up or down to turn a page.
4. Press **LOAD**, or press the name twice.

The two factory banks:

- **Key Programs 1 01** has names.
- **Evolver Programs All 3-0** has none, because the file has none. BLUE-EVOLVER describes them instead: `ANA+DIG SEQ` uses analog and digital oscillators and the sequencer. NAME and STORE give them your own names.

Slots read as on the instrument: `2·015` is bank 2, program 15.

## 3. The quick way: drop the files in one folder

If you copy files to the MPC from a computer, you can skip the buttons.

1. Find BLUE-EVOLVER's folder. It is where the plugin was installed:
   - MPC OS 3.10.1 and later: `VST2 Plugins/L'Cronx - VST - BLUE-EVOLVER/data/user/`
   - Before that: `Synths/L'Cronx - VST - BLUE-EVOLVER/data/user/`
2. Put both zips in that `user` folder.
3. Start the MPC, or load the project again.

BLUE-EVOLVER finds each file, works out what it is, and imports it once.

What the `user` folder holds afterwards:

| Name | What it is |
|---|---|
| `main.hex`, `dsp.syx` | Your OS |
| `banks/` | Every preset bank, one `.syx` file each |
| `export/` | What you exported |
| `imported.txt` | The list of dropped files already taken in |

## 4. Save your own presets

1. Make a sound.
2. On **PROGRAMS**, press **NAME**, type a name (up to 16 characters) and press **DONE**.
3. Press **STORE**.
4. Choose:
   - **ADD TO MY PRESETS**: keeps it as a new preset.
   - **REPLACE ... IN ...**: writes over the preset chosen in the list. This is only offered for banks you can change, not for the built-in bank.

There is no limit. When MY PRESETS holds 512 sounds, BLUE-EVOLVER starts **MY PRESETS 2** by itself.

- The sequence and the filter model are saved with the sound.
- **REVERT** goes back to the sound as it was stored.
- **INIT** starts from a plain sound.
- Your MPC project also keeps the sound as you left it, stored or not.

## 5. Bring in presets from other people

BLUE-EVOLVER reads Evolver program dumps as `.syx` or `.zip`: single sounds or whole banks.

- **With the buttons:** PROGRAMS or SETUP, **IMPORT**, choose the file. A bank becomes its own bank, named after the file. A single sound goes into MY PRESETS.
- **By hand:** put the file in `data/user/` and start the MPC or reload the project.

To remove a bank, select it on PROGRAMS, press **EXPORT**, then **DELETE BANK**. It asks once more, and the deletion is for good. The built-in bank can't be deleted.

## 6. Back up and share

- **One sound:** PROGRAMS, **EXPORT**, **SAVE THIS SOUND AS .SYX**. It goes to `data/user/export/`.
- **For a real Evolver:** **SAVE FOR A REAL EVOLVER**. Sending that file replaces the sound the instrument is playing and stores nothing. Routings only Bluebox has are switched off, and the filter model is always the instrument's own low-pass.
- **A bank:** copy its file from `data/user/banks/`.
- **Everything:** copy the whole `data/user` folder. The installer keeps this folder when you update.

Please don't share Sequential's OS files or programs.

## 7. The sequencer

Four tracks of 16 steps. Each track moves one destination.

1. Choose the **track** (1 to 4) and where it goes (**TO ...**).
2. **Draw** across the bars with a finger. Or press a number to choose a step and turn the data wheel.
3. **RST** sets the end: the track starts again there. **OFF** (track 1 only) makes a rest. Press again to undo it. **RND** fills the track with random steps.
4. Choose when it runs:
   - **NOTE**: while you hold a note, from step 1.
   - **OFF**: never.
   - **ON**: with the MPC's transport.

For pitch destinations, 2 is a semitone and 24 is an octave. **TRIGGER** says what starts the envelopes: `MIDI` is your notes only, `ALL` is notes and steps.

The tempo follows the MPC. To use the sound's own TEMPO, set **SEQ CLOCK** on SETUP to OWN TEMPO.

## 8. The pages

They follow the original's order. A page that didn't fit on the MPC's screen continues on the next tab.

| Page | What is on it |
|---|---|
| HOME | Program, name, RANDOM and UNDO, the signal path, eight main knobs, PANIC |
| PROGRAMS | All presets |
| OSC 1-2 | The two analog oscillators. PW is the pulse width |
| OSC 3-4 | The two digital oscillators: waves, shape modulation, FM, ring modulation |
| MIX | Noise, slop, bend range, key mode, voices |
| FILTER | Twelve filter models. HIPASS: O is on the output, I on the input |
| F.ENV, AMP, ENV 3 | The three envelopes |
| LFO | Four LFOs. FREQ above 150 follows the sequencer: `1/8` is one cycle every 8 steps, `x2` is two cycles a step |
| MOD, CTRL | Modulation slots, and what velocity, wheel, pressure and pedals do |
| SEQ | The sequencer |
| FX | Three delays, feedback, distortion, hack, grunge |
| ANALYZER | Spectrum, scope, level |
| SETUP | OS, presets, extras, credits |

**Boxes with arrows:** press the left or right side to step, hold to run. After you press one, the data wheel turns it.
**Q-Links:** they turn the knobs of the page you are on.
**RANDOM** (HOME): SCOPE sets which part changes, AMOUNT how far. UNDO takes it back.
**GLIDE:** F means it only glides between held notes.
**EXT IN, PEAK and FOLLOW** belong to the instrument's audio input, which the MPC plugin doesn't have.

## 9. SETUP

| Setting | What it does |
|---|---|
| VOICES | 1 as on the instrument, or 4 whole Evolvers at once. Four need far more of the MPC |
| QUALITY | 2X is normal. 4X is finer and heavier |
| EFFECTS | STOCK is the instrument's, HQ is Bluebox's cleaner version |
| OSC 3/4 | MATH: Bluebox's own band-limited waves. Leave it on MATH: on STOCK, waves that are not in the OS files are silent |
| SEQ CLOCK | The MPC's tempo, or the sound's own |
| MIDI CH | OMNI hears everything |
| THRU-ZERO FM | How the FM destinations with a * behave |

These belong to the project, not to the preset. The first four and THRU-ZERO FM restart the synth, which takes a few seconds.

**SPEED** is how fast the synth runs on your MPC: 100% is just enough, so it must stay above that.

## 10. If something goes wrong

| What you see or hear | What to do |
|---|---|
| BLUE-EVOLVER NEEDS THE SYNTH'S OS | Load both zips (part 1). SETUP shows which one is MISSING |
| DSP OS 3.4 IS FOR EARLY HARDWARE | Take `Evolver_DSP_3.5.syx` or the whole zip instead |
| THIS OS DOESN'T START | A file is damaged. Download it again |
| NOTHING FOR BLUE-EVOLVER IN THIS FILE | Not an Evolver file |
| A dropped file isn't imported | It must be directly in `data/user/`, not in a folder inside it. A file listed in `imported.txt` isn't read again: delete its line there |
| No sound, and SETUP says RUNNING | Check MIDI CH on SETUP (OMNI hears all), then VOL on HOME |
| Only one note at a time | That's the instrument. Set VOICES to 4 |
| It plays a pattern by itself | The sound uses the sequencer. Set it to OFF on the SEQ page |
| Notes hang | PANIC on HOME |
| Crackling | Look at SPEED on SETUP. Use 1 voice, QUALITY 2X and fewer BLUE-EVOLVER tracks |
| It went silent for a few seconds, once | It measured this MPC and moved the synth onto more cores. It remembers that |
