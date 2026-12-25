//! The library of program banks: the factory banks in the user's programs file and any number
//! of banks imported from other `.syx` files.
//!
//! Every imported bank is a file of its own in the data folder (`banks/bank-<n>.syx`, plain
//! program dumps), with the names and the order of all banks in `banks/library.json`. The
//! programs file is only read: a factory bank taken out of the library can be put back.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};

use crate::engine;

/// The library's folder in the data folder, and its index there.
const FOLDER: &str = "banks";
const INDEX: &str = "library.json";

/// Banks of the instrument, and programs in each.
const BANKS: u8 = 4;
const PROGRAMS: u8 = 128;

/// Longest name of a bank, in characters.
pub const NAME_LEN: usize = 24;
/// The bank that collects programs imported one by one.
const SINGLES: &str = "SINGLES";

/// Four banks of programs and names are about 130 kB; anything far larger is not read.
const MAX_FILE_LEN: u64 = 8 << 20;

/// A program as a `.syx` file stores it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dump {
    pub bank: u8,
    pub prog: u8,
    pub params: [u8; 192],
    /// The name the file gives the program, if it carries name messages.
    pub name: Option<String>,
}

/// What a `.syx` file holds for Bluebox.
#[derive(Debug, Default)]
pub struct Contents {
    pub programs: Vec<Dump>,
    /// The last edit-buffer dump.
    pub edit_buffer: Option<[u8; 192]>,
}

/// The complete Evolver messages in `bytes`, from the status byte to the end mark.
fn messages(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    bytes
        .split_inclusive(|&b| b == 0xF7)
        .filter_map(|m| {
            // The last start: one before it began a message that was cut short.
            let start = m.iter().rposition(|&b| b == 0xF0)?;
            Some(&m[start..])
        })
        .filter(|m| m.len() >= 6 && m[1..4] == [0x01, 0x20, 0x01] && m[m.len() - 1] == 0xF7)
}

/// The 192 parameters packed in `data`.
fn unpack(data: &[u8]) -> Option<[u8; 192]> {
    bluebox_os::unpack_8to7(data).get(..192)?.try_into().ok()
}

/// Splits a `.syx` file into its programs, with the names of any program name messages in
/// the same file (command 0x11: bank, program, 16 ASCII characters), and its edit buffer.
pub fn parse(bytes: &[u8]) -> Contents {
    let mut names = HashMap::new();
    let mut out = Contents::default();
    for m in messages(bytes) {
        match (m[4], &m[5..m.len() - 1]) {
            (0x02, [bank, prog, data @ ..]) if *bank < BANKS && *prog < PROGRAMS => {
                if let Some(params) = unpack(data) {
                    out.programs.push(Dump {
                        bank: *bank,
                        prog: *prog,
                        params,
                        name: None,
                    });
                }
            }
            (0x03, data) => out.edit_buffer = unpack(data).or(out.edit_buffer),
            (0x11, [bank, prog, text @ ..]) => {
                if let Some(name) = name_text(text) {
                    names.insert((*bank, *prog), name);
                }
            }
            _ => {}
        }
    }
    for p in &mut out.programs {
        p.name = names.get(&(p.bank, p.prog)).cloned();
    }
    out
}

/// The programs of a programs file.
pub fn parse_programs(bytes: &[u8]) -> Vec<Dump> {
    parse(bytes).programs
}

/// The text of a program name message: printable ASCII, trailing blanks trimmed.
/// `None` for an empty name.
pub fn name_text(raw: &[u8]) -> Option<String> {
    let text: String = raw
        .iter()
        .map(|&c| {
            if (0x20..0x7F).contains(&c) {
                char::from(c)
            } else {
                ' '
            }
        })
        .collect();
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// `programs` in slot order; the last one for a slot is the one kept.
fn by_slot(programs: impl IntoIterator<Item = Dump>) -> Vec<Dump> {
    programs
        .into_iter()
        .map(|p| ((p.bank, p.prog), p))
        .collect::<BTreeMap<_, _>>()
        .into_values()
        .collect()
}

/// Which bank: it stays the same while banks are renamed and moved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Id {
    /// Bank 0–3 of the programs file.
    Factory(u8),
    /// The imported bank in `bank-<n>.syx`.
    Imported(u32),
}

/// A bank as the index lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Entry {
    id: Id,
    name: String,
    /// It collects programs imported one by one.
    #[serde(default)]
    singles: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Index {
    banks: Vec<Entry>,
    /// The factory banks taken out of the library.
    removed_factory: Vec<u8>,
    /// Above every imported bank there has been, so no number is used twice.
    next: u32,
}

/// A bank of up to 128 programs, in slot order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bank {
    pub id: Id,
    pub name: String,
    /// The instrument's bank (0–3) its programs came from.
    pub slot: u8,
    pub programs: Vec<Dump>,
    singles: bool,
}

/// Where the library is.
#[derive(Debug, Clone)]
pub struct Place {
    /// The user's programs file.
    pub programs_file: Option<PathBuf>,
    /// The data folder.
    pub data: PathBuf,
}

/// The banks, in the user's order.
#[derive(Debug, Default)]
pub struct Library {
    pub banks: Vec<Bank>,
    index: Index,
}

/// Held while the library changes: instances share it.
static LOCK: Mutex<()> = Mutex::new(());

/// How often this process has changed the library: every open editor watches it.
#[cfg(not(test))]
mod count {
    use std::sync::atomic::{AtomicU64, Ordering};

    static CHANGES: AtomicU64 = AtomicU64::new(0);

    pub fn changes() -> u64 {
        CHANGES.load(Ordering::Acquire)
    }

    pub fn changed() {
        CHANGES.fetch_add(1, Ordering::AcqRel);
    }
}

/// The same for this crate's tests, whose threads each have a data folder of their own.
#[cfg(test)]
mod count {
    use std::cell::Cell;

    thread_local!(static CHANGES: Cell<u64> = const { Cell::new(0) });

    pub fn changes() -> u64 {
        CHANGES.get()
    }

    pub fn changed() {
        CHANGES.set(CHANGES.get() + 1);
    }
}

pub use count::changes;

impl Place {
    fn folder(&self) -> PathBuf {
        self.data.join(FOLDER)
    }

    fn bank_file(&self, n: u32) -> PathBuf {
        self.folder().join(format!("bank-{n}.syx"))
    }

    /// The numbers of the imported banks' files, in order.
    fn bank_files(&self) -> Vec<u32> {
        let Ok(dir) = std::fs::read_dir(self.folder()) else {
            return Vec::new();
        };
        let mut found: Vec<u32> = dir
            .flatten()
            .filter_map(|e| {
                let name = e.file_name();
                let n = name.to_str()?.strip_prefix("bank-")?;
                n.strip_suffix(".syx")?.parse().ok()
            })
            .collect();
        found.sort_unstable();
        found
    }

    /// Reads the library.
    pub fn load(&self) -> Library {
        let mut index: Index = std::fs::read(self.folder().join(INDEX))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        // Factory banks not listed yet go after the ones before them, or first.
        let factory = self
            .programs_file
            .as_deref()
            .map(read_programs)
            .unwrap_or_default();
        for n in 0..BANKS {
            let listed = |e: &Entry| e.id == Id::Factory(n);
            if index.removed_factory.contains(&n)
                || index.banks.iter().any(listed)
                || !factory.iter().any(|p| p.bank == n)
            {
                continue;
            }
            let at = index
                .banks
                .iter()
                .rposition(|e| matches!(e.id, Id::Factory(k) if k < n))
                .map_or(0, |i| i + 1);
            index.banks.insert(
                at,
                Entry {
                    id: Id::Factory(n),
                    name: format!("FACTORY {}", n + 1),
                    singles: false,
                },
            );
        }
        // A bank whose place in the index was lost is still listed.
        for n in self.bank_files() {
            index.next = index.next.max(n + 1);
            if !index.banks.iter().any(|e| e.id == Id::Imported(n)) {
                index.banks.push(Entry {
                    id: Id::Imported(n),
                    name: format!("BANK {n}"),
                    singles: false,
                });
            }
        }
        let banks = index
            .banks
            .iter()
            .filter_map(|e| {
                let programs = match e.id {
                    Id::Factory(n) => by_slot(factory.iter().filter(|p| p.bank == n).cloned()),
                    Id::Imported(n) => by_slot(read_programs(&self.bank_file(n))),
                };
                Some(Bank {
                    id: e.id,
                    name: e.name.clone(),
                    slot: programs.first()?.bank,
                    programs,
                    singles: e.singles,
                })
            })
            .collect();
        Library { banks, index }
    }

    /// Reads the library, lets `change` work on it and saves its index.
    fn change<T>(
        &self,
        change: impl FnOnce(&mut Library) -> std::io::Result<T>,
    ) -> std::io::Result<T> {
        let _lock = LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        let mut library = self.load();
        let out = change(&mut library)?;
        let bytes = serde_json::to_vec_pretty(&library.index).map_err(std::io::Error::other)?;
        write(&self.folder().join(INDEX), &bytes)?;
        count::changed();
        Ok(out)
    }

    /// Adds the banks in `picked` to the library. Each bank of a file becomes a bank named
    /// after the file; a file with one program adds it to the singles. Banks and singles the
    /// library already has are left out.
    pub fn import(&self, picked: &[PathBuf]) -> Report {
        let mut report = Report::default();
        let mut files = Vec::new();
        for path in picked {
            let read = match std::fs::metadata(path) {
                Ok(m) if m.len() > MAX_FILE_LEN => Ok(Vec::new()),
                Ok(_) => std::fs::read(path),
                Err(e) => Err(e),
            };
            match read {
                Ok(bytes) => {
                    let found = parse(&bytes);
                    if found.programs.is_empty() && found.edit_buffer.is_none() {
                        report.unknown += 1;
                    }
                    report.edit_buffer = found.edit_buffer.or(report.edit_buffer);
                    if !found.programs.is_empty() {
                        files.push((file_name(path), by_slot(found.programs)));
                    }
                }
                Err(e) => report.error = Some(e.to_string()),
            }
        }
        if files.is_empty() {
            return report;
        }
        let done = self.change(|library| {
            for (name, programs) in files {
                let added = if programs.len() == 1 {
                    self.add_single(library, &programs[0], &mut report)
                } else {
                    self.add_banks(library, &name, &programs, &mut report)
                };
                // What was added before an error stays: its files are written.
                if let Err(e) = added {
                    report.error = Some(e.to_string());
                    break;
                }
            }
            Ok(())
        });
        if let Err(e) = done {
            report.error = Some(e.to_string());
        }
        report
    }

    fn add_banks(
        &self,
        library: &mut Library,
        name: &str,
        programs: &[Dump],
        report: &mut Report,
    ) -> std::io::Result<()> {
        let several = programs.iter().any(|p| p.bank != programs[0].bank);
        for slot in 0..BANKS {
            let of_slot: Vec<Dump> = programs
                .iter()
                .filter(|p| p.bank == slot)
                .cloned()
                .collect();
            if of_slot.is_empty() {
                continue;
            }
            let same = |b: &Bank| {
                let sound = |p: &Dump| (p.prog, p.params);
                b.programs.iter().map(sound).eq(of_slot.iter().map(sound))
            };
            if library.banks.iter().any(same) {
                report.known += 1;
                continue;
            }
            let name = if several {
                let cut: String = name.chars().take(NAME_LEN - 2).collect();
                format!("{} {}", cut.trim_end(), slot + 1)
            } else {
                name.to_owned()
            };
            let first = of_slot[0].prog;
            let bank = self.add(library, &name, of_slot, false)?;
            report.added.push(bank.name.clone());
            report.show.get_or_insert((bank.id, first));
        }
        Ok(())
    }

    /// Puts `program` into the first free slot of the singles, starting a bank when there is
    /// none.
    fn add_single(
        &self,
        library: &mut Library,
        program: &Dump,
        report: &mut Report,
    ) -> std::io::Result<()> {
        let singles = |b: &&Bank| b.singles;
        if let Some((bank, known)) = library.banks.iter().filter(singles).find_map(|b| {
            let p = b.programs.iter().find(|p| p.params == program.params)?;
            Some((b.id, p.prog))
        }) {
            report.known_singles += 1;
            report.show.get_or_insert((bank, known));
            return Ok(());
        }
        let free = |b: &Bank| (0..PROGRAMS).find(|n| b.programs.iter().all(|p| p.prog != *n));
        let room = library
            .banks
            .iter_mut()
            .filter(|b| b.singles)
            .find_map(|b| Some((free(b)?, b)));
        let slot = if let Some((prog, bank)) = room
            && let Id::Imported(n) = bank.id
        {
            let mut programs = bank.programs.clone();
            programs.push(Dump {
                bank: bank.slot,
                prog,
                ..program.clone()
            });
            let programs = by_slot(programs);
            write(&self.bank_file(n), &syx(&programs))?;
            bank.programs = programs;
            (bank.id, prog)
        } else {
            let first = Dump {
                bank: 0,
                prog: 0,
                ..program.clone()
            };
            (self.add(library, SINGLES, vec![first], true)?.id, 0)
        };
        report.singles += 1;
        report.show.get_or_insert(slot);
        Ok(())
    }

    /// Writes a new bank and lists it last, under `name` or the nearest free one.
    fn add<'a>(
        &self,
        library: &'a mut Library,
        name: &str,
        programs: Vec<Dump>,
        singles: bool,
    ) -> std::io::Result<&'a Bank> {
        let n = library.index.next;
        write(&self.bank_file(n), &syx(&programs))?;
        library.index.next = n + 1;
        let entry = Entry {
            id: Id::Imported(n),
            name: library.free_name(name, None),
            singles,
        };
        library.banks.push(Bank {
            id: entry.id,
            name: entry.name.clone(),
            slot: programs[0].bank,
            programs,
            singles,
        });
        library.index.banks.push(entry);
        Ok(&library.banks[library.banks.len() - 1])
    }

    /// Takes a bank out of the library. An imported bank's file is deleted; a factory bank
    /// can be put back ([`Place::restore_factory`]).
    pub fn remove(&self, id: Id) -> std::io::Result<()> {
        self.change(|library| {
            match id {
                Id::Factory(n) => library.index.removed_factory.push(n),
                Id::Imported(n) => match std::fs::remove_file(self.bank_file(n)) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
                    _ => {}
                },
            }
            library.index.banks.retain(|e| e.id != id);
            Ok(())
        })
    }

    /// Puts the factory banks taken out back.
    pub fn restore_factory(&self) -> std::io::Result<()> {
        self.change(|library| {
            library.index.removed_factory.clear();
            Ok(())
        })
    }

    /// Names a bank; a name another bank has gets a number. A blank name changes nothing.
    pub fn rename(&self, id: Id, name: &str) -> std::io::Result<()> {
        if name.trim().is_empty() {
            return Ok(());
        }
        self.change(|library| {
            let name = library.free_name(name, Some(id));
            if let Some(e) = library.index.banks.iter_mut().find(|e| e.id == id) {
                e.name = name;
            }
            Ok(())
        })
    }

    /// Moves a bank one place up or down the list.
    pub fn shift(&self, id: Id, up: bool) -> std::io::Result<()> {
        self.change(|library| {
            // Its neighbour on screen: the index may also hold banks that are not shown now.
            let Some(i) = library.banks.iter().position(|b| b.id == id) else {
                return Ok(());
            };
            let other = if up { i.checked_sub(1) } else { Some(i + 1) };
            let Some(other) = other.and_then(|j| library.banks.get(j)).map(|b| b.id) else {
                return Ok(());
            };
            let at = |id: Id| library.index.banks.iter().position(|e| e.id == id);
            if let (Some(a), Some(b)) = (at(id), at(other)) {
                library.index.banks.swap(a, b);
            }
            Ok(())
        })
    }
}

impl Library {
    /// How many factory banks were taken out.
    pub fn factory_removed(&self) -> usize {
        self.index.removed_factory.len()
    }

    /// `name`, cut to [`NAME_LEN`], with a number after it if a bank other than `own` has it.
    fn free_name(&self, name: &str, own: Option<Id>) -> String {
        let cut = |len: usize| -> String {
            let cut: String = name.trim().chars().take(len).collect();
            cut.trim_end().to_owned()
        };
        let taken = |n: &str| {
            let same = |e: &Entry| Some(e.id) != own && e.name.eq_ignore_ascii_case(n);
            self.index.banks.iter().any(same)
        };
        let plain = cut(NAME_LEN);
        if !taken(&plain) {
            return plain;
        }
        // One more number than there are banks, so one of them is free.
        (2..self.index.banks.len() + 3)
            .map(|k| {
                let k = format!(" {k}");
                format!("{}{k}", cut(NAME_LEN - k.len()))
            })
            .find(|n| !taken(n))
            .unwrap_or(plain)
    }
}

/// The bank name a file gives: its name without the ending.
fn file_name(path: &Path) -> String {
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned());
    let stem: String = stem
        .unwrap_or_default()
        .chars()
        .map(|c| if c == '_' || c.is_control() { ' ' } else { c })
        .collect();
    let stem = stem.trim();
    if stem.is_empty() { "BANK" } else { stem }.to_owned()
}

/// The programs in `path`; none when it cannot be read.
fn read_programs(path: &Path) -> Vec<Dump> {
    std::fs::read(path)
        .map(|b| parse_programs(&b))
        .unwrap_or_default()
}

/// `programs` as program dumps, each followed by its name.
fn syx(programs: &[Dump]) -> Vec<u8> {
    programs
        .iter()
        .flat_map(|p| {
            let mut m = engine::program_dump_message(p.bank, p.prog, &p.params);
            if let Some(name) = &p.name {
                m.extend(engine::program_name_message(p.bank, p.prog, name));
            }
            m
        })
        .collect()
}

/// Writes `path`, making its folder and replacing the file in one step.
fn write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::write(&tmp, bytes)
        .and_then(|()| std::fs::rename(&tmp, path))
        .inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })
}

/// The outcome of an import.
#[derive(Debug, Default)]
pub struct Report {
    /// The names of the banks added.
    added: Vec<String>,
    /// Programs added to the singles.
    singles: usize,
    /// Banks and singles the library already had.
    known: usize,
    known_singles: usize,
    /// The first program added: its bank and number.
    pub show: Option<(Id, u8)>,
    /// A dump for the edit buffer.
    pub edit_buffer: Option<[u8; 192]>,
    /// Files that hold no programs.
    unknown: usize,
    error: Option<String>,
}

impl Report {
    /// A one-line summary for the UI.
    pub fn summary(&self) -> String {
        let count = |n: usize, what: &str| format!("{n} {what}{}", if n == 1 { "" } else { "S" });
        let mut parts = Vec::new();
        if let Some(e) = &self.error {
            parts.push(format!("IMPORT FAILED: {e}"));
        }
        match &self.added[..] {
            [] => {}
            [name] => parts.push(format!("ADDED {name}")),
            all => parts.push(format!("ADDED {}", count(all.len(), "BANK"))),
        }
        if self.singles > 0 {
            parts.push(format!(
                "ADDED {} TO {SINGLES}",
                count(self.singles, "PROGRAM")
            ));
        }
        if self.edit_buffer.is_some() {
            parts.push("LOADED THE EDIT BUFFER".to_owned());
        }
        for (n, what) in [(self.known, "BANK"), (self.known_singles, "PROGRAM")] {
            if n > 0 {
                parts.push(format!("{} ALREADY HERE", count(n, what)));
            }
        }
        if self.unknown > 0 {
            parts.push(format!("{} WITHOUT PROGRAMS", count(self.unknown, "FILE")));
        }
        parts.join(" · ")
    }
}

