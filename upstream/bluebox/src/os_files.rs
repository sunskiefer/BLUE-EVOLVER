//! Importing the user's own OS files.
//!
//! Bluebox ships no part of the instrument's operating system: the user supplies the official
//! update files. The files the user picks are recognised by their content, not their names
//! (downloads get renamed), and copied under the standard names into the data folder, where
//! every instance finds them.

use std::path::{Path, PathBuf};

use bluebox_board::files;

/// What an OS file is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The main (PIC) firmware, Intel HEX.
    Main,
    /// The DSP operating system, a `SysEx` file.
    Dsp,
    /// The factory program banks, a `SysEx` file (optional).
    Programs,
}

impl Kind {
    /// The standard file name the engine loads.
    #[must_use]
    pub const fn file_name(self) -> &'static str {
        match self {
            Self::Main => files::PIC_HEX,
            Self::Dsp => files::DSP_SYX,
            Self::Programs => files::PROGRAMS_SYX,
        }
    }
}

/// How an OS file fits the emulator.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fit {
    /// The version Bluebox is made for: main firmware 3.0, DSP OS 3.5.
    Supported,
    /// A version Bluebox has never been tried with.
    Untested,
    /// DSP OS 3.4, for instruments up to serial number 1607. Their hardware differs from the
    /// one emulated here, where this version plays loud noise.
    Wrong,
}

/// Fingerprints of the decoded files, so that line ends and the like do not matter.
const MAIN_3_0: u64 = 0x8882_5256_A21D_6BEB;
const DSP_3_5: u64 = 0x9880_74CC_C51C_D2ED;
const DSP_3_4: u64 = 0x894B_D34D_61B4_BC37;

/// The 64-bit FNV-1a hash of `bytes`.
fn fingerprint(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xCBF2_9CE4_8422_2325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01B3)
    })
}

/// How the main firmware fits.
#[must_use]
pub fn main_fit(image: &pic18::FirmwareImage) -> Fit {
    match fingerprint(&image.flash) {
        MAIN_3_0 => Fit::Supported,
        _ => Fit::Untested,
    }
}

/// How the DSP operating system fits.
#[must_use]
pub fn dsp_fit(os: &bluebox_os::DspOs) -> Fit {
    match fingerprint(&os.image) {
        DSP_3_5 => Fit::Supported,
        DSP_3_4 => Fit::Wrong,
        _ => Fit::Untested,
    }
}

/// How the file `bytes`, recognised as `kind`, fits. Program banks always do.
pub fn fit(kind: Kind, bytes: &[u8]) -> Fit {
    match kind {
        Kind::Main => pic18::FirmwareImage::from_hex(&String::from_utf8_lossy(bytes))
            .map_or(Fit::Untested, |image| main_fit(&image)),
        Kind::Dsp => bluebox_os::DspOs::parse(bytes).map_or(Fit::Untested, |os| dsp_fit(&os)),
        Kind::Programs => Fit::Supported,
    }
}

/// Recognises an OS file by parsing it.
#[must_use]
pub fn classify(bytes: &[u8]) -> Option<Kind> {
    if bytes.first() == Some(&b':')
        && pic18::FirmwareImage::from_hex(&String::from_utf8_lossy(bytes)).is_ok()
    {
        Some(Kind::Main)
    } else if bluebox_os::DspOs::parse(bytes).is_ok() {
        Some(Kind::Dsp)
    } else if !crate::banks::parse_programs(bytes).is_empty() {
        Some(Kind::Programs)
    } else {
        None
    }
}

/// The result of an import.
#[derive(Debug, Default)]
pub struct Report {
    /// The kinds written.
    pub imported: Vec<Kind>,
    /// DSP OS 3.4 was among the files, and no better one: it was not taken.
    pub wrong_dsp: bool,
    /// Files that are not OS files.
    pub unknown: Vec<PathBuf>,
    /// Errors reading or writing.
    pub errors: Vec<String>,
}

impl Report {
    /// A one-line summary for the UI.
    #[must_use]
    pub fn summary(&self, dest: &Path) -> String {
        let mut parts = Vec::new();
        if self.wrong_dsp {
            parts.push("DSP OS 3.4 NOT TAKEN, CHOOSE 3.5".to_owned());
        }
        if holds_wrong_dsp(dest) {
            parts.push("STILL MISSING: DSP OS 3.5".to_owned());
        } else if crate::engine::firmware_in(dest) {
            parts.push("OS FILES READY".to_owned());
        } else {
            let missing: Vec<&str> = [Kind::Main, Kind::Dsp]
                .into_iter()
                .filter(|k| !dest.join(k.file_name()).is_file())
                .map(|k| match k {
                    Kind::Main => "MAIN FIRMWARE (.HEX)",
                    _ => "DSP OS (.SYX)",
                })
                .collect();
            parts.push(format!("STILL MISSING: {}", missing.join(", ")));
        }
        if !self.unknown.is_empty() {
            parts.push(format!("{} FILE(S) NOT RECOGNISED", self.unknown.len()));
        }
        if let Some(e) = self.errors.first() {
            parts.push(e.to_uppercase());
        }
        parts.join(" · ")
    }
}

/// Whether the DSP OS in `dir` is the wrong one.
fn holds_wrong_dsp(dir: &Path) -> bool {
    std::fs::read(dir.join(files::DSP_SYX)).is_ok_and(|b| fit(Kind::Dsp, &b) == Fit::Wrong)
}

/// Imports `picked` (files, or folders whose files are all considered) into `dest`. Of
/// several files of a kind, the one that fits best is taken.
#[must_use]
pub fn import(picked: &[PathBuf], dest: &Path) -> Report {
    let mut report = Report::default();
    let candidates = picked.iter().flat_map(|p| {
        if p.is_dir() {
            std::fs::read_dir(p)
                .map(|rd| {
                    rd.flatten()
                        .map(|e| e.path())
                        .filter(|f| f.is_file())
                        .collect()
                })
                .unwrap_or_default()
        } else {
            vec![p.clone()]
        }
    });
    if let Err(e) = std::fs::create_dir_all(dest) {
        report
            .errors
            .push(format!("cannot create {}: {e}", dest.display()));
        return report;
    }
    let mut found: Vec<(Kind, Fit, Vec<u8>)> = Vec::new();
    for path in candidates {
        // The OS files are well under a megabyte; skip anything far larger unread.
        if std::fs::metadata(&path).is_ok_and(|m| m.len() > 8 << 20) {
            report.unknown.push(path);
            continue;
        }
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(e) => {
                report
                    .errors
                    .push(format!("cannot read {}: {e}", path.display()));
                continue;
            }
        };
        match classify(&bytes) {
            Some(kind) => {
                let fit = fit(kind, &bytes);
                match found.iter_mut().find(|(k, ..)| *k == kind) {
                    Some((_, best, _)) if *best < fit => {}
                    Some(slot) => *slot = (kind, fit, bytes),
                    None => found.push((kind, fit, bytes)),
                }
            }
            None => report.unknown.push(path),
        }
    }
    for (kind, fit, bytes) in found {
        if fit == Fit::Wrong {
            report.wrong_dsp = true;
            continue;
        }
        match std::fs::write(dest.join(kind.file_name()), &bytes) {
            Ok(()) => report.imported.push(kind),
            Err(e) => report.errors.push(format!("cannot write: {e}")),
        }
    }
    report
}

