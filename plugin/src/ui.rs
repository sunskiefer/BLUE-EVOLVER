//! The sixteen pages, after Bluebox's own editor (Zerosize Audio), drawn in software and touched directly. Knobs are touched,
//! turned and followed through MPC itself (invisible knobs in the skin at the same places); everything else is here.
use crate::canvas::{A, Canvas, F, FIELD, GROUND, H, INK, INK2, LINE, P, RED, W, Wd}; use crate::engine::{self, Inst, M, MODEL, OPT, Ov, P0, S0, Ui, job, now, reg, show}; use crate::gen_::{CTL, Ctl, K, N, PAGES, PRM, T}; use crate::store::{self, Prog};
use bluebox::{engine::Control, os_files::Fit, table}; use std::ffi::{c_char, c_int}; use std::sync::{Arc, Mutex, atomic::Ordering::*};

#[repr(C)] #[derive(Clone, Copy)] pub struct Rect { pub x: c_int, pub y: c_int, pub w: c_int, pub h: c_int }
#[derive(Clone, Copy, PartialEq, Debug)] pub enum Act { No, Set(usize, i32), Flip(usize), Step(usize, i32), Own(&'static str), Seg(usize), Slide, Bars, Preset(usize), Row(usize), Key(char), Opt(u8), Up }
#[derive(Clone, Copy)] struct Hit { r: [i32; 4], a: Act }
#[derive(Clone, Copy, Default)] struct Finger { down: bool, hit: Option<Hit>, sx: f32, sy: f32, on: bool, since: f64, rep: f64, reps: u32, moved: bool }
struct Screen { cv: Canvas, bg: Vec<Vec<u32>>, bg_on: Option<(usize, bool)>, cur: Option<Arc<Inst>>, page: i32, list: Vec<Wd>, hits: Vec<Hit>, f: [Finger; 10], peaks: Vec<f32>, spec: Vec<f32>, sp_t: f64, tap: Vec<(f32, f32)>, lv: [f32; 3], last_row: (usize, f64), model: bool }
unsafe impl Send for Screen {}
static S: Mutex<Option<Screen>> = Mutex::new(None);
static ART: &[u8] = include_bytes!("../../art/wire.z"); // per view: the line art's strength and the lamps' strength, 1280 x 628 each
const SCOPES: [&str; 7] = ["ALL", "OSC", "FILTER", "AMP", "MOD", "SEQ", "FX"];

impl Screen {
    fn new() -> Self { Self { cv: Canvas::new(), bg: vec![], bg_on: None, cur: None, page: -1, list: vec![], hits: vec![], f: [Finger::default(); 10], peaks: vec![], spec: vec![], sp_t: 0.0, tap: vec![(0.0, 0.0); 4096], lv: [0.0; 3], last_row: (usize::MAX, 0.0), model: true } }
    fn ground(&mut self, page: usize) {
        let v = [0, 1, 2, 2, 2, 3, 3, 4, 4, 5, 5, 5, 6, 7, 9, 8][page]; if self.bg_on == Some((v, self.model)) { return; } self.bg_on = Some((v, self.model)); self.bg = vec![vec![GROUND; (W * H) as usize]]; if !self.model { return; }
        let n = u32::from_le_bytes(ART[v * 4..][..4].try_into().unwrap()) as usize; let a = 40 + (0..v).map(|i| u32::from_le_bytes(ART[i * 4..][..4].try_into().unwrap()) as usize).sum::<usize>();
        if let Ok(d) = miniz_oxide::inflate::decompress_to_vec(&ART[a..a + n]) { let px = (W * H) as usize; let blend = |g: u32, c: u32, t: u32| { let mut o = 0; for s in [0, 8, 16] { let (x, y) = ((g >> s & 255) as i32, (c >> s & 255) as i32); o |= ((x + (y - x) * t as i32 / 255) as u32) << s; } o }; for (i, p) in self.bg[0].iter_mut().enumerate() { *p = blend(blend(*p, INK, u32::from(d[i]) * 36 / 100), RED, u32::from(d[px + i]) * 60 / 100); } }
    }
}
fn t(x: f32, y: f32, s: impl Into<String>, f: F, z: f32, c: u32, a: A) -> P { P::Text(x, y, s.into(), f, z, c, a) }
fn tx(x: f32, y: f32, s: impl Into<String>) -> P { t(x, y, s, F::M, 30.0, INK, A::L) } fn lab(x: f32, y: f32, s: &str) -> P { t(x, y, s, F::M, 30.0, INK2, A::L) } fn bold(x: f32, y: f32, s: &str) -> P { t(x, y, s, F::MB, 30.0, INK, A::L) }
fn rule(y: f32) -> P { P::Line(28.0, y, 1252.0, y, LINE, 1.5) }
fn knob(cx: f32, cy: f32, r: f32, v: &str, n: f32, bi: bool, z: f32) -> Vec<P> {
    let a = -2.356; let b = a + 4.712 * n.clamp(0.0, 1.0); let (s, e) = if bi { (b.min(0.0), b.max(0.0)) } else { (a, b) }; let mut p = vec![P::Arc(cx, cy, r, 0.0, 6.3, INK2, 1.6)];
    if e - s > 0.01 { p.push(P::Arc(cx, cy, r, s, e, INK, 5.0)); } p.push(P::Disc(cx + r * b.sin(), cy - r * b.cos(), 9.0, INK)); if !v.is_empty() { p.push(t(cx, cy + z * 0.35, v, F::M, z, INK, A::C)); } p
}
/// A button's own text and state on the page.
fn own_value(u: &Ui, m: &M, o: &str) -> (i32, i32, i32, String) { // min, max, value, text
    let of = |l: &[&str], v: i32| (0, l.len() as i32 - 1, v, l[v.clamp(0, l.len() as i32 - 1) as usize].to_string());
    if let Some(i) = OPT.iter().position(|x| x.0 == o) { let v = m.opt[i]; return match o { "voices" => of(&["1 (MONO)", "4"], v), "qual" => of(&["2X", "4X (FINE)"], v), "hq" => of(&["STOCK", "HQ"], v), "math" => of(&["STOCK", "MATH"], v), "sync" => of(&["OWN TEMPO", "MPC"], v), "tz" => of(&["OFF", "ON"], v), "gate" => of(&["OFF", "ZERO-X", "X-GATE"], v), "seqm" => of(&["NOTE", "OFF", "ON"], v), _ => (0, 16, v, if v == 0 { "OMNI".into() } else { format!("CH {v}") }) }; }
    match o { "scope" => (0, 6, u.scope, format!("SCOPE {}", SCOPES[u.scope as usize])), "bank" => { let l = store::lib(); let i = l.banks.iter().position(|b| b.name == u.bank).unwrap_or(0); (0, l.banks.len() as i32 - 1, i as i32, u.bank.clone()) } "track" => (0, 3, u.track, String::new()), "bg3d" => of(&["OFF", "SHOWN"], i32::from(MODEL3D.load(Relaxed))),
        "tdst" => { let k = P0 + 56 + u.track as usize; let v = m.get(k); (0, 80, v, format!("TO {}", show(k, v))) } _ => (0, 2, u.fft, format!("FFT {}", 1024 << u.fft)) }
}
fn own_set(s: &Inst, o: &str, v: i32) {
    if let Some(i) = OPT.iter().position(|x| x.0 == o) { if i < 4 || i == 6 { s.say("STARTING THE OS AGAIN", 2.5); } return s.set_opt(i, v); } if o == "bg3d" { return MODEL3D.store(v == 1, Relaxed); }
    let tr = { let mut u = s.ui(); match o { "scope" => u.scope = v, "track" => { u.track = v; u.sel = None; } "fft" => u.fft = v, "bank" => { if let Some(b) = store::lib().banks.get(v as usize) { u.bank = b.name.clone(); u.cur = 0; } } _ => {} } u.track as usize }; if o == "tdst" { s.set(P0 + 56 + tr, v, true); }
}
fn step(s: &Inst, c: usize, d: i32) {
    let c = &CTL[c]; if c.n >= 0 { let k = c.n as usize; let v = s.m().get(k); let p = &PRM[k]; let mut n = v + d; if p.opts.len() > 1 && d.abs() == 1 { let l = p.opts.len() as i32; n = (v + d + l) % l; } s.set(k, n, true); return; }
    let (lo, hi, v) = { let u = s.ui(); let m = s.m(); let (a, b, v, _) = own_value(&u, &m, c.own); (a, b, v) }; let n = if hi < 9 && c.own != "bank" { (v - lo + d).rem_euclid(hi - lo + 1) + lo } else { (v + d).clamp(lo, hi) }; own_set(s, c.own, n);
}
/// One step of the shown track.
fn set_step(s: &Inst, i: usize, v: i32) { let t = { let mut u = s.ui(); u.step = i; u.sel = None; u.track as usize }; let k = S0 + t * 16 + i; s.set(k, v.min(PRM[k].max), true); }

// ---------------------------------------------------------------- the pages
struct B<'a> { s: &'a Inst, m: &'a M, u: &'a Ui, cv: &'a Canvas, w: Vec<Wd>, h: Vec<Hit>, press: Vec<[i32; 4]> }
impl B<'_> {
    fn add(&mut self, p: Vec<P>) { let w = self.cv.wd(p); self.w.push(w); }
    fn hit(&mut self, r: [i32; 4], a: Act) { self.h.push(Hit { r, a }); }
    fn down(&self, r: [i32; 4]) -> bool { self.press.contains(&r) }
    fn btn(&mut self, r: [i32; 4], l: &str, strong: bool, a: Act) { let [x, y, w, h] = r.map(|v| v as f32); let d = self.down(r); let mut p = vec![]; if d { p.push(P::Box(x, y, w, h, 6.0, FIELD, 0.0)); } p.push(P::Box(x, y, w, h, 6.0, if strong || d { INK } else { LINE }, 2.0)); p.push(t(x + w / 2.0, y + h / 2.0 + 10.0, l, F::M, 30.0, INK, A::C)); self.add(p); self.hit(r, a); }
    fn pill(&mut self, r: [i32; 4], l: &str, on: bool, a: Act) { let [x, y, w, h] = r.map(|v| v as f32); let mut p = vec![]; if on { p.push(P::Box(x, y, w, h, h / 2.0, FIELD, 0.0)); } p.push(P::Box(x, y, w, h, h / 2.0, if on { INK } else { LINE }, 2.0)); p.push(if on { P::Disc(x + 30.0, y + h / 2.0, 9.0, RED) } else { P::Arc(x + 30.0, y + h / 2.0, 9.0, 0.0, 6.3, INK2, 2.0) }); p.push(t(x + 52.0, y + h / 2.0 + 10.0, l, F::M, 30.0, if on { INK } else { INK2 }, A::L)); self.add(p); self.hit(r, a); }
    fn stepper(&mut self, r: [i32; 4], v: &str, sel: bool, i: usize) { let [x, y, w, h] = r.map(|v| v as f32); let c = y + h / 2.0; let z = if self.cv.width(v, F::M, 30.0) > w - 72.0 { 26.0 } else { 30.0 };
        self.add(vec![P::Box(x, y, w, h, 6.0, FIELD, 0.0), P::Box(x, y, w, h, 6.0, if sel { INK } else { LINE }, if sel { 4.0 } else { 2.0 }), P::Line(x + 26.0, c - 11.0, x + 16.0, c, INK, 3.0), P::Line(x + 16.0, c, x + 26.0, c + 11.0, INK, 3.0), P::Line(x + w - 26.0, c - 11.0, x + w - 16.0, c, INK, 3.0), P::Line(x + w - 16.0, c, x + w - 26.0, c + 11.0, INK, 3.0), t(x + w / 2.0, c + z * 0.34, v, F::M, z, INK, A::C)]);
        self.hit([r[0], r[1], r[2] / 2, r[3]], Act::Step(i, -1)); self.hit([r[0] + r[2] / 2, r[1], r[2] - r[2] / 2, r[3]], Act::Step(i, 1)); }
    fn seg(&mut self, r: [i32; 4], o: &[&str], v: i32, sel: bool, i: usize) { let w: Vec<f32> = o.iter().map(|s| self.cv.width(s, F::M, 30.0)).collect(); let sum: f32 = w.iter().sum(); let gap = ((r[2] as f32 - sum) / o.len() as f32).clamp(14.0, 56.0); let mut x = r[0] as f32; let y = r[1] as f32 + 38.0; let mut p = vec![];
        for (j, s) in o.iter().enumerate() { let on = j as i32 == v; p.push(t(x, y, *s, if on { F::MB } else { F::M }, 30.0, if on { INK } else { INK2 }, A::L)); if on { p.push(P::Line(x, y + 12.0, x + w[j], y + 12.0, RED, if sel { 7.0 } else { 4.0 })); } let c = &CTL[i]; self.h.push(Hit { r: [(x - gap / 2.0) as i32, r[1], (w[j] + gap) as i32, r[3]], a: if c.n >= 0 { Act::Set(c.n as usize, j as i32) } else { Act::Seg(i * 16 + j) } }); x += w[j] + gap; } self.add(p); }
    fn control(&mut self, i: usize, c: &Ctl) {
        let r = [c.x, c.y, c.w, c.h]; let (m, u) = (self.m, self.u); let sel = u.sel == Some(i);
        match c.t {
            T::Knob | T::KnobV => { let k = c.n as usize; let v = m.get(k); let q = &PRM[k]; let rr = c.w as f32 / 2.0; let (cx, cy) = (c.x as f32 + rr, c.y as f32 + rr); let small = c.t == T::KnobV; let bi = k < S0 && matches!(table::PROGRAM[k - P0].fmt, table::Fmt::Bipolar | table::Fmt::Fine); let s = show(k, v); let z = if small { 28.0 } else if s.len() > 4 && rr < 70.0 { 32.0 } else if s.len() > 5 { 34.0 } else { 37.4 }; let mut p = knob(cx, cy, rr, &s, (v - q.min) as f32 / (q.max - q.min) as f32, bi, z); if !small { p.push(t(cx, cy + rr + 44.0, c.label, F::M, 35.7, INK, A::C)); } self.add(p); }
            T::Pill if c.id == "seq" => { let on = self.s.sh.seq_running.load(Relaxed); self.pill(r, c.label, on, Act::Own("seq")); }
            T::Pill => { let k = c.n as usize; self.pill(r, c.label, m.get(k) == 1, Act::Flip(k)); }
            T::Step => { let v = if c.n >= 0 { show(c.n as usize, m.get(c.n as usize)) } else { own_value(u, m, c.own).3 }; self.stepper(r, &v, sel, i); }
            T::Seg => { let (o, v): (&[&str], i32) = if c.n >= 0 { (PRM[c.n as usize].opts, m.get(c.n as usize)) } else if c.own == "track" { (&["1", "2", "3", "4"], u.track) } else { (&["NOTE", "OFF", "ON"], m.opt[8]) }; self.seg(r, o, v, sel, i); }
            T::Btn | T::Btn1 => self.btn(r, if c.id == "hold" && u.hold { "HELD" } else { c.label }, c.t == T::Btn1, Act::Own(c.id)),
            T::Chev => { let (x, y, d) = ((c.x + c.w / 2) as f32, (c.y + c.h / 2) as f32, if c.label == "<" { -1.0 } else { 1.0 }); let col = if self.down(r) { RED } else { INK }; self.add(vec![P::Line(x - 10.0 * d, y - 26.0, x + 10.0 * d, y, col, 5.0), P::Line(x + 10.0 * d, y, x - 10.0 * d, y + 26.0, col, 5.0)]); self.hit(r, Act::Own(c.id)); }
            T::Slider => { let (x, y, w) = (c.x as f32, (c.y + c.h / 2) as f32, c.w as f32); let v = x + w * u.amount as f32 / 100.0; self.add(vec![P::Line(x, y, x + w, y, INK2, 2.0), P::Line(x, y, v, y, RED, 5.0), P::Disc(v, y, 13.0, INK), tx(x + w + 22.0, y + 10.0, format!("{}%", u.amount))]); self.hit([c.x - 16, c.y, c.w + 32, c.h], Act::Slide); }
            T::Bars => { let w = c.w as f32 / 16.0; let (y0, h) = (c.y as f32 + 38.0, c.h as f32 - 72.0); for j in 0..16 { let k = S0 + u.track as usize * 16 + j; let v = m.get(k); let x = c.x as f32 + w * j as f32; let on = u.step == j; let mut p = vec![P::Box(x + 3.0, y0, w - 6.0, h, 4.0, if on { RED } else { LINE }, if on { 4.0 } else { 2.0 })]; if v > 0 && v <= 100 { let bh = (h - 10.0) * v as f32 / 100.0; p.push(P::Fill((x + 8.0).round(), (y0 + h - 5.0 - bh).round(), (w - 16.0).round(), bh.round(), INK2)); } p.push(t(x + w / 2.0, y0 - 9.0, show(k, v), F::M, 28.0, if v > 100 { RED } else { INK }, A::C)); p.push(t(x + w / 2.0, y0 + h + 30.0, format!("{}", j + 1), if on { F::MB } else { F::M }, 28.0, if on { RED } else { INK2 }, A::C)); self.add(p); } self.hit(r, Act::Bars); }
            T::List => self.presets(c),
        }
        if !c.label.is_empty() && c.t == T::Step { self.add(vec![lab(c.x as f32, c.y as f32 - 12.0, c.label)]); }
    }
    fn presets(&mut self, c: &Ctl) {
        let Some(b) = store::bank(&self.u.bank) else { return }; let n = b.singles.len(); let first = self.u.cur / 14 * 14; let playing = self.m.bank.name == b.name;
        for i in 0..14 { let j = first + i; if j >= n { break; } let (x, y) = (c.x + (i / 7) as i32 * 418, c.y + 4 + (i % 7) as i32 * 76); let nm: String = b.singles[j].label().chars().take(15).collect(); let on = j == self.u.cur; let (fx, fy) = (x as f32, y as f32); let mut p = vec![]; if on { p.push(P::Fill(fx, fy, 404.0, 74.0, FIELD)); } if playing && self.m.prog == j { p.push(P::Disc(fx + 110.0, fy + 38.0, 6.0, RED)); } p.push(t(fx + 12.0, fy + 48.0, slot(j), F::M, 30.0, if on { RED } else { INK2 }, A::L)); p.push(t(fx + 126.0, fy + 48.0, nm, if on { F::MB } else { F::M }, 30.0, INK, A::L)); p.push(P::Line(fx, fy + 75.0, fx + 404.0, fy + 75.0, LINE, 1.5)); self.add(p); self.hit([x, y, 404, 76], Act::Preset(j)); }
        if n == 0 { self.add(vec![lab(40.0, 140.0, "THIS BANK IS EMPTY")]); }
    }
    fn title(&mut self, s: &str) { let n = format!("{} {}", slot(self.m.prog), self.m.name()); self.add(vec![t(28.0, 52.0, s, F::S, 42.0, INK, A::L), rule(72.0)]); self.add(vec![t(1252.0, 50.0, n, F::M, 30.0, INK, A::R)]); }
}
fn slot(p: usize) -> String { format!("{}·{:03}", p / 128 + 1, p % 128 + 1) }
static MODEL3D: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
fn curve(x: f32, y: f32, w: f32, h: f32, n: usize, f: impl Fn(usize) -> f32) -> P { P::Poly(Arc::new((0..n).map(|i| (x + w * i as f32 / (n - 1) as f32, y + h * (1.0 - f(i).clamp(0.0, 1.0)))).collect()), INK, 3.0) }
fn env(b: &mut B, x: f32, y: f32, w: f32, h: f32, k: [usize; 5]) { // delay (or none), attack, decay, sustain, release
    let v = k.map(|k| if k == 0 { 0.0 } else { b.m.get(P0 + k) as f32 / PRM[P0 + k].max as f32 }); let d0 = v[0] * 0.14; let a = d0 + 0.01 + v[1] * 0.2; let d = a + 0.01 + v[2] * 0.2; let e = d + 0.18; let r = e + 0.01 + v[4] * 0.22; let q = [(0.0, 0.0), (d0, 0.0), (a, 1.0), (d, v[3]), (e, v[3]), (r, 0.0)].map(|(u, z)| (x + w * u, y + h * (1.0 - z))); let mut p = vec![P::Dots(x, y, w, h), P::Poly(Arc::new(q.to_vec()), INK, 3.0)]; p.extend(q[1..].iter().map(|c| P::Disc(c.0, c.1, 7.0, RED))); b.add(p); }
fn page(b: &mut B, pg: usize, sc: (&[f32], &[f32], &[(f32, f32)], [f32; 3])) {
    let (m, u, s) = (b.m, b.u, b.s); let v = |k: usize| m.get(P0 + k); let st = s.status();
    match PAGES[pg] {
        "HOME" => {
            let bpm = s.sh.host_bpm_milli.load(Relaxed) / 1000; let bpm = if m.opt[4] == 1 && bpm > 0 { bpm as i32 } else { v(66) };
            b.add(vec![t(28.0, 48.0, "BLUE-EVOLVER", F::M, 32.0, INK, A::L), lab(290.0, 48.0, "PROG"), t(378.0, 48.0, slot(m.prog), F::M, 30.0, RED, A::L), lab(500.0, 48.0, "BPM"), tx(570.0, 48.0, bpm.to_string()), rule(80.0)]);
            b.add(vec![t(226.0, 212.0, format!("{:03}", m.prog % 128 + 1), F::M, 130.0, INK, A::C)]); let nm = m.name(); let z = if b.cv.width(&nm, F::S, 64.0) > 420.0 { 46.0 } else { 64.0 }; b.add(vec![t(460.0, 148.0, nm, F::S, z, INK, A::L)]); b.add(vec![lab(460.0, 212.0, "AMOUNT")]);
            let c = |i: usize| 28.0 + 1224.0 * (i as f32 + 0.5) / 9.0; b.add(vec![P::Line(c(4), 272.0, c(8), 272.0, INK, 2.0), rule(354.0)]); let on = [v(3), v(7), v(11), v(15), 1, 1, v(36) + v(100) + v(102), v(103) % 100, v(31)];
            for (i, l) in ["OSC 1", "OSC 2", "OSC 3", "OSC 4", "FILTER", "VCA", "DELAY", "DIST", "OUT"].iter().enumerate() { b.add(vec![P::Disc(c(i), 272.0, 26.0, GROUND), P::Arc(c(i), 272.0, 26.0, 0.0, 6.3, INK, 2.5), P::Disc(c(i), 272.0, 8.0, if on[i] > 0 { RED } else { LINE }), t(c(i), 334.0, *l, F::M, 30.0, INK, A::C)]); }
        }
        "PROGRAMS" => { b.add(vec![t(28.0, 52.0, "PROGRAMS", F::S, 42.0, INK, A::L), rule(72.0), P::Line(872.0, 88.0, 872.0, 612.0, LINE, 1.5)]); let bk = store::bank(&u.bank); let n = bk.as_ref().map_or(0, |b| b.singles.len()); let nm = bk.and_then(|b| b.singles.get(u.cur).map(Prog::label)).unwrap_or_default(); b.add(vec![t(340.0, 50.0, format!("{n} SOUNDS"), F::M, 30.0, INK2, A::L)]); b.add(vec![t(892.0, 176.0, slot(u.cur), F::M, 96.0, INK, A::L)]); let z = if b.cv.width(&nm, F::S, 48.0) > 356.0 { 38.0 } else { 48.0 }; b.add(vec![t(892.0, 234.0, nm, F::S, z, INK, A::L)]); }
        "OSC 1-2" => { b.title("ANALOG OSC 1 & 2"); b.add(vec![t(28.0, 200.0, "OSC 1", F::S, 42.0, INK, A::L), rule(342.0), t(28.0, 440.0, "OSC 2", F::S, 42.0, INK, A::L)]); }
        "OSC 3-4" => { b.title("DIGITAL OSC 3 & 4"); b.add(vec![bold(28.0, 112.0, "OSC 3"), t(1252.0, 112.0, "FM AND RING: FROM OSC 4", F::M, 28.0, INK2, A::R), rule(342.0), bold(28.0, 388.0, "OSC 4"), t(1252.0, 388.0, "FM AND RING: FROM OSC 3", F::M, 28.0, INK2, A::R)]); }
        "MIX" => { b.title("MIX & PITCH"); b.add(vec![rule(222.0)]); }
        "FILTER" => { let four = v(80) == 1; let l = match m.q.f { 0 => if four { "LOW-PASS 24" } else { "LOW-PASS 12" }, 1 => if four { "HIGH-PASS 24" } else { "HIGH-PASS 12" }, 2 => if four { "BAND-PASS 24" } else { "BAND-PASS 12" }, 6 => if four { "SVF HIGH-PASS" } else { "SVF LOW-PASS" }, 7 => if four { "SVF NOTCH" } else { "SVF BAND-PASS" }, 8 => if four { "SALLEN-KEY LOW" } else { "SALLEN-KEY HIGH" }, f => PRM[MODEL].opts[f as usize] }; b.title(l); b.add(vec![t(840.0, 126.0, "MODEL", F::M, 30.0, INK2, A::R)]); }
        "F.ENV" => { b.title("FILTER ENVELOPE"); env(b, 28.0, 100.0, 1224.0, 190.0, [0, 18, 19, 20, 21]); b.add(vec![rule(320.0)]); }
        "AMP" => { b.title("AMP"); env(b, 28.0, 100.0, 630.0, 190.0, [0, 26, 27, 28, 29]); b.add(vec![lab(690.0, 252.0, "ENV CURVE"), rule(320.0)]); }
        "ENV 3" => { b.title("ENVELOPE 3"); env(b, 28.0, 100.0, 630.0, 190.0, [112, 50, 51, 52, 53]); b.add(vec![rule(320.0)]); }
        "LFO" => { b.title("LFO 1-4"); for (l, x) in [("SHAPE", 130.0), ("FREQ", 470.0), ("AMOUNT", 632.0), ("DESTINATION", 800.0)] { b.add(vec![lab(x, 108.0, l)]); } for i in 0..4 { let y = 122.0 + i as f32 * 125.0; b.add(vec![P::Box(28.0, y, 1224.0, 115.0, 6.0, LINE, 2.0), t(52.0, y + 70.0, format!("L{}", i + 1), F::MB, 35.7, INK, A::L)]); } }
        "MOD" => { b.title("MODULATION SLOTS"); for (l, x) in [("SOURCE", 130.0), ("AMOUNT", 596.0), ("DESTINATION", 800.0)] { b.add(vec![lab(x, 108.0, l)]); } for i in 0..4 { let y = 122.0 + i as f32 * 125.0; b.add(vec![P::Box(28.0, y, 1224.0, 115.0, 6.0, LINE, 2.0), t(52.0, y + 70.0, format!("M{}", i + 1), F::MB, 35.7, INK, A::L)]); } }
        "CTRL" => { b.title("CONTROLLERS"); for (i, l) in ["VELO", "WHEEL", "PRESS", "BREATH", "FOOT", "PEAK", "FOLLOW"].iter().enumerate() { let (x, y) = (28.0 + (i % 2) as f32 * 618.0, 86.0 + (i / 2) as f32 * 133.0); b.add(vec![P::Box(x, y, 606.0, 121.0, 6.0, LINE, 2.0), t(x + 14.0, y + 72.0, *l, F::MB, 34.0, INK, A::L)]); } b.add(vec![lab(666.0, 536.0, "PEAK AND FOLLOW HEAR THE"), lab(666.0, 574.0, "INPUT, NOT USED ON MPC")]); }
        "SEQ" => { b.title("SEQUENCER"); b.add(vec![t(28.0, 122.0, "TRACK", F::M, 30.0, INK2, A::L), rule(496.0), t(940.0, 540.0, format!("STEP {}", u.step + 1), F::M, 30.0, INK2, A::L)]); }
        "FX" => { b.title("DELAY, FEEDBACK & OUTPUT"); b.add(vec![rule(346.0)]); }
        "ANALYZER" => { b.title("ANALYZER"); let (sp, pk, tap, lv) = sc; b.add(vec![lab(28.0, 112.0, "SPECTRUM"), t(28.0, 400.0, "20 HZ", F::M, 28.0, INK2, A::L), t(480.0, 400.0, "1 KHZ", F::M, 28.0, INK2, A::C), t(828.0, 400.0, "20 KHZ", F::M, 28.0, INK2, A::R), lab(864.0, 112.0, "SCOPE"), rule(424.0)]); let mut p = vec![P::Dots(28.0, 132.0, 800.0, 230.0)]; if sp.len() > 1 { if let P::Poly(v, _, _) = curve(28.0, 132.0, 800.0, 230.0, pk.len(), |i| pk[i]) { p.push(P::Poly(v, LINE, 1.6)); } p.push(curve(28.0, 132.0, 800.0, 230.0, sp.len(), |i| sp[i])); } b.add(p);
            let z = tap.iter().take(tap.len() / 2).zip(tap.iter().skip(1)).position(|(a, b)| a.0 <= 0.0 && b.0 > 0.0).unwrap_or(0); b.add(vec![P::Dots(864.0, 132.0, 388.0, 230.0), curve(864.0, 132.0, 388.0, 230.0, 194, |i| 0.5 + 0.48 * tap.get(z + i * 5).map_or(0.0, |x| x.0))]);
            for i in 0..2 { let y = 458.0 + 62.0 * i as f32; b.add(vec![t(28.0, y + 26.0, ["L", "R"][i], F::MB, 30.0, INK, A::L), P::Box(70.0, y, 758.0, 34.0, 0.5, LINE, 2.0), P::Fill(70.0, y, (758.0 * ((20.0 * lv[i].max(1e-4).log10() + 60.0) / 60.0).clamp(0.0, 1.0)).round(), 34.0, INK)]); } b.add(vec![lab(28.0, 600.0, &if lv[2] > 1e-3 { format!("PEAK {:.1} DB", 20.0 * lv[2].log10()) } else { "PEAK -".into() })]); }
        _ => { b.title("SETUP"); let l = store::lib(); let f = |x: Option<Fit>, n: &str| match x { None => "MISSING".into(), Some(Fit::Supported) => n.to_string(), _ => "OTHER VERSION".into() }; let os = format!("MAIN {} · DSP {}", f(l.main, "3.0"), f(l.dsp, "3.5")); let (nb, ns) = (l.banks.len(), l.banks.iter().map(|b| b.singles.len()).sum::<usize>()); drop(l); let w = match st { 2 => "RUNNING", 1 => "STARTING", 3 => "DOESN'T START", _ => "WAITING" };
            b.add(vec![bold(28.0, 116.0, "OPERATING SYSTEM"), tx(28.0, 158.0, os), t(700.0, 158.0, w, F::MB, 30.0, RED, A::L), rule(186.0), bold(28.0, 228.0, "PRESETS"), tx(28.0, 270.0, format!("{nb} BANKS · {ns} SOUNDS")), rule(290.0), rule(530.0)]);
            b.add(vec![t(28.0, 572.0, "EMULATION AND DESIGN: ZEROSIZE AUDIO", F::M, 28.0, INK, A::L), t(28.0, 608.0, "MPC OS PORT: L'CRONX", F::M, 28.0, INK2, A::L), lab(1000.0, 590.0, "SPEED"), t(1252.0, 592.0, if st == 2 { format!("{}%", s.speed()) } else { "-".into() }, F::M, 37.4, INK, A::R)]); }
    }
    for (i, c) in CTL.iter().enumerate() { if c.page == pg { b.control(i, c); } }
    if st != 2 && pg != 15 && pg != 1 { let (a, c) = match st { 1 => ("STARTING THE OS", "ONE MOMENT"), 3 => ("THIS OS DOESN'T START", "SETUP PAGE: CHOOSE OS FILES (DSP 3.5)"), _ => ("BLUE-EVOLVER NEEDS THE SYNTH'S OS", "SETUP PAGE: CHOOSE OS FILES (MAIN 3.0 + DSP 3.5)") }; b.add(vec![P::Box(160.0, 236.0, 960.0, 150.0, 6.0, GROUND, 0.0), P::Box(160.0, 236.0, 960.0, 150.0, 6.0, INK, 3.0), t(640.0, 298.0, a, F::MB, 35.7, INK, A::C), t(640.0, 350.0, c, F::M, 30.0, INK2, A::C)]); }
}

// ---------------------------------------------------------------- lists, the keyboard and questions, over the whole page
const FILES: u8 = 1; const KEYS: u8 = 2; const ASK: u8 = 3; 
fn overlay(b: &mut B, o: &Ov) {
    b.add(vec![P::Fill(0.0, 0.0, 1280.0, 628.0, GROUND)]);
    match o.kind {
        FILES => { let w = o.path.iter().map(|p| p.0.as_str()).collect::<Vec<_>>().join(" / "); let mut w = if w.is_empty() { "DRIVES".to_string() } else { w }; while b.cv.width(&w, F::M, 30.0) > 800.0 { w = w.chars().skip(1).collect(); } b.add(vec![t(28.0, 52.0, o.title.as_str(), F::S, 42.0, INK, A::L), rule(72.0)]); b.add(vec![t(28.0, 112.0, w, F::M, 30.0, INK2, A::L)]);
            for i in 0..7 { let j = o.top + i; let Some(e) = o.list.get(j) else { break }; let y = 128 + i as i32 * 70; let on = j == o.sel; let mut n = e.0.clone(); if e.1 { n += "  >"; } while b.cv.width(&n, F::MB, 30.0) > 860.0 { n.pop(); } let fy = y as f32; let mut p = vec![]; if on { p.push(P::Fill(28.0, fy, 900.0, 68.0, FIELD)); } p.push(t(44.0, fy + 45.0, n, if on { F::MB } else { F::M }, 30.0, INK, A::L)); p.push(P::Line(28.0, fy + 69.0, 928.0, fy + 69.0, LINE, 1.5)); b.add(p); b.hit([28, y, 900, 70], Act::Row(j)); }
            if o.list.is_empty() { b.add(vec![lab(44.0, 172.0, if o.busy { "LOOKING ..." } else { "NOTHING HERE" })]); } if o.list.len() > 7 { let (h, n) = (490.0, o.list.len() as f32); b.add(vec![P::Line(942.0, 128.0, 942.0, 618.0, LINE, 2.0), P::Line(942.0, 128.0 + h * o.top as f32 / n, 942.0, 128.0 + h * (o.top as f32 + 7.0) / n, INK, 8.0)]); }
            let dir = o.list.get(o.sel).is_some_and(|e| e.1); b.btn([970, 128, 282, 100], if dir { "OPEN" } else { "LOAD" }, true, Act::Opt(1)); b.btn([970, 248, 282, 100], "UP", false, Act::Up); b.btn([970, 518, 282, 100], "CANCEL", false, Act::Opt(0)); }
        KEYS => { b.add(vec![t(28.0, 52.0, o.title.as_str(), F::S, 42.0, INK, A::L), rule(72.0), P::Box(28.0, 90.0, 1224.0, 90.0, 6.0, FIELD, 0.0)]); let cu = b.cv.width(&o.text, F::M, 64.0); b.add(vec![t(48.0, 158.0, o.text.as_str(), F::M, 64.0, INK, A::L), P::Fill(52.0 + cu, 104.0, 4.0, 62.0, RED)]);
            for (r, l) in ["1234567890", "QWERTYUIOP", "ASDFGHJKL-", "ZXCVBNM.!'"].iter().enumerate() { for (i, c) in l.chars().enumerate() { let shift = o.job == 1; let c = if shift { c } else { c.to_ascii_lowercase() }; b.btn([28 + i as i32 * 123, 196 + r as i32 * 84, 113, 74], &c.to_string(), false, Act::Key(c)); } } b.btn([28, 540, 230, 78], if o.job == 1 { "abc" } else { "ABC" }, false, Act::Opt(2)); b.btn([274, 540, 330, 78], "SPACE", false, Act::Key(' ')); b.btn([620, 540, 190, 78], "DELETE", false, Act::Opt(3)); b.btn([826, 540, 200, 78], "CANCEL", false, Act::Opt(0)); b.btn([1042, 540, 210, 78], "DONE", true, Act::Opt(1)); }
        _ => { b.add(vec![P::Box(140.0, 30.0, 1000.0, 570.0, 6.0, INK, 3.0), t(640.0, 110.0, o.title.as_str(), F::S, 48.0, INK, A::C), t(640.0, 170.0, o.text.as_str(), F::M, 30.0, INK2, A::C)]); let n = o.list.len() as i32; for (i, e) in o.list.iter().enumerate() { b.btn([240, 216 + i as i32 * 90, 800, 74], &e.0, i == 0 && n > 1, Act::Row(i)); } }
    }
}
fn scan(s: &Arc<Inst>) {
    let s = s.clone(); let at = { let mut u = s.ui(); let Some(o) = &mut u.ov else { return }; o.busy = true; o.list.clear(); o.path.last().map(|p| p.1.clone()) };
    job(move || { let mut l: Vec<(String, bool, std::path::PathBuf)> = match &at { None => store::drives().into_iter().map(|d| (d.0, true, d.1)).collect(), Some(p) => std::fs::read_dir(p).into_iter().flatten().flatten().filter_map(|e| { let n = e.file_name().to_string_lossy().to_string(); if n.starts_with('.') { return None; } let p = e.path(); let d = p.is_dir(); let low = n.to_lowercase(); (d || [".syx", ".hex", ".mid", ".zip", ".rtx"].iter().any(|x| low.ends_with(x) || low.contains(&format!("{x}.")))).then_some((n, d, p)) }).collect() };
        if at.is_none() { let d = store::lib().dir.clone(); l.insert(0, ("BLUE-EVOLVER'S OWN FOLDER".into(), true, d)); } else { l.sort_by_key(|e| (!e.1, e.0.to_lowercase())); } let mut u = s.ui(); if let Some(o) = &mut u.ov { if o.path.last().map(|p| p.1.clone()) == at { o.list = l; o.busy = false; o.sel = 0; o.top = 0; } } });
}
fn files(s: &Arc<Inst>, title: &str) { { let mut u = s.ui(); let path = u.last.iter().take_while(|p| p.1.is_dir()).cloned().collect(); u.ov = Some(Ov { kind: FILES, title: title.into(), path, list: vec![], sel: 0, top: 0, text: String::new(), job: 0, busy: true }); } s.tell(K::view as usize); scan(s); }
fn ask(s: &Inst, title: &str, text: &str, o: &[&str]) { s.ui().ov = Some(Ov { kind: ASK, title: title.into(), path: vec![], list: o.iter().map(|x| (x.to_string(), false, Default::default())).collect(), sel: 0, top: 0, text: text.into(), job: 0, busy: false }); s.tell(K::view as usize); }
fn close(s: &Inst) { { let mut u = s.ui(); if let Some(o) = u.ov.take() { if o.kind == FILES { u.last = o.path; } } } s.tell(K::view as usize); }
fn take(s: &Arc<Inst>, i: usize) { // a row of a file list
    let e = { let mut u = s.ui(); let Some(o) = &mut u.ov else { return }; let Some(e) = o.list.get(i).cloned() else { return }; if e.1 { o.path.push((e.0.clone(), e.2.clone())); } e }; if e.1 { return scan(s); } close(s); s.say(format!("LOADING {}", e.0), 60.0); let s = s.clone();
    job(move || { let (before, rev) = (store::lib().banks.iter().map(|b| b.name.clone()).collect::<Vec<String>>(), store::OS_REV.load(SeqCst)); match store::import(&e.2) { Ok(t) => { let new = store::lib().banks.iter().find(|b| !before.contains(&b.name)).map(|b| b.name.clone()); if let Some(n) = new { let mut u = s.ui(); u.bank = n; u.cur = 0; } s.say(t, 6.0); if store::OS_REV.load(SeqCst) != rev { engine::os_changed(); } } Err(t) => s.say(t.to_uppercase(), 6.0) } });
}
fn store_new(s: &Arc<Inst>) { let w = s.m().q.clone(); let s = s.clone(); job(move || match store::add(&w) { Ok((b, i)) => { s.open_bank(&b, i); s.say(format!("STORED AS {b} {}", slot(i)), 4.0); } Err(e) => s.say(e.to_uppercase(), 6.0) }); }
fn rnd() -> impl FnMut() -> f32 { let mut seed = (now() * 1000.0) as u64 | 1; move || { seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17; (seed >> 40) as f32 / 8_388_608.0 - 1.0 } }
fn own(s: &Arc<Inst>, id: &str) {
    let (cur, bank) = { let u = s.ui(); (u.cur, u.bank.clone()) };
    match id {
        "init" | "init2" => s.load_patch(Prog::plain(), true), "panic" => s.sh.send(Control::Panic), "seq" => { if s.m().opt[8] == 1 { s.say("SEQ IS OFF: SET IT TO NOTE OR ON", 3.0); } else { s.sh.send(Control::StartStop); } }
        "prev" | "next" => { let (p, n) = { let m = s.m(); (m.prog, m.bank.singles.len()) }; if n > 0 { s.program(if id == "prev" { (p + n - 1) % n } else { (p + 1) % n }); } }
        "random" => { let (a, sc) = { let u = s.ui(); (u.amount, u.scope) }; let mut w = s.m().q.clone(); let mut r = rnd(); let mut l: Vec<usize> = vec![]; let all = sc == 0;
            if all || sc == 1 { l.extend([1, 2, 3, 5, 6, 7, 9, 10, 11, 13, 14, 15, 73, 75, 77, 79, 60]); } if sc == 1 { l.extend([0, 4, 8, 12, 69]); } if all || sc == 2 { l.extend([16, 17, 18, 19, 20, 21, 22, 82, 83]); } if sc == 2 { l.extend([23, 80, 81, 84]); } if all || sc == 3 { l.extend([26, 27, 28, 29]); } if sc == 3 { l.extend([89, 30]); }
            if all || sc == 4 { l.extend([40, 41, 42, 44, 45, 46, 48, 50, 51, 52, 53, 86, 91, 94, 97, 104, 105, 106, 108, 109, 110]); } if sc == 4 { l.extend([43, 47, 49, 107, 111]); } if sc == 5 { l.extend(128..192); } if all || sc == 6 { l.extend([35, 36, 37, 99, 100, 101, 102]); } if sc == 6 { l.extend([32, 33, 103, 39]); }
            for n in l { let k = P0 + n; if n >= 128 { if w.p[n] > 100 || r().abs() * 100.0 > a as f32 * 2.0 { continue; } } let top = if n >= 128 { 100 } else { PRM[k].max }; let sp = (top - PRM[k].min) as f32 * a as f32 / 100.0; w.p[n] = (w.p[n] as f32 + r() * sp).round().clamp(PRM[k].min as f32, top as f32) as u8; } if w.p[3] + w.p[7] + w.p[11] + w.p[15] < 40 { w.p[3] = 80; } s.load_patch(w, true); }
        "undo" => { let old = s.m().undo.pop(); if let Some(w) = old { s.load_patch(w, false); } else { s.say("NOTHING TO UNDO", 2.0); } }
        "srnd" => { let (a, tr) = { let u = s.ui(); (u.amount, u.track as usize) }; let _ = a; let mut w = s.m().q.clone(); let mut r = rnd(); for i in 0..16 { let v = &mut w.p[128 + tr * 16 + i]; *v = if tr == 0 && r() > 0.7 { 102 } else { (r().abs() * 100.0) as u8 }; } s.load_patch(w, true); }
        "rst" | "rest" => { let (i, tr) = { let u = s.ui(); (u.step, u.track) }; if id == "rest" && tr != 0 { s.say("ONLY TRACK 1 HAS RESTS (OFF)", 3.0); } else { let k = S0 + tr as usize * 16 + i; let x = if id == "rst" { 101 } else { 102 }; let old = s.m().get(k); set_step(s, i, if old == x { 0 } else { x }); } }
        "load" => { let b = store::bank(&bank); if let Some(b) = b { s.m().bank = b; s.program(cur); } } "revert" => { let w = s.m().reference.clone(); s.load_patch(w, true); }
        "store" => { let nm = s.m().name(); let can = store::bank(&bank).is_some_and(|b| b.file.is_some() && cur < b.singles.len()); let r = format!("REPLACE {} IN {}", slot(cur), bank); let mut o = vec!["ADD TO MY PRESETS"]; if can { o.push(&r); } o.push("CANCEL"); ask(s, "STORE", &nm, &o); }
        "import" | "import2" => files(s, "IMPORT PRESETS"), "osfile" => files(s, "CHOOSE OS FILES"),
        "export" => { let own = store::bank(&bank).is_some_and(|b| b.file.is_some()); let d = format!("DELETE BANK {bank}"); let mut o = vec!["SAVE THIS SOUND AS .SYX", "SAVE FOR A REAL EVOLVER"]; if own { o.push(&d); } o.push("CANCEL"); ask(s, "EXPORT & MANAGE", "BANKS ARE .SYX FILES IN user/banks", &o); } "name" => { let n = s.m().q.name.clone(); s.ui().ov = Some(Ov { kind: KEYS, title: "NAME".into(), path: vec![], list: vec![], sel: 0, top: 0, text: n.chars().take(16).collect(), job: 1, busy: false }); s.tell(K::view as usize); }
        "hold" => { let mut u = s.ui(); u.hold = !u.hold; } "reset" => RESET.store(true, Relaxed), _ => {}
    }
}
static RESET: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
fn over(s: &Arc<Inst>, a: Act) {
    let Some((kind, title)) = s.ui().ov.as_ref().map(|o| (o.kind, o.title.clone())) else { return };
    match (kind, a) {
        (_, Act::Opt(0)) => close(s), (FILES, Act::Opt(1)) => { let i = s.ui().ov.as_ref().map_or(0, |o| o.sel); take(s, i); } (FILES, Act::Up) => { if let Some(o) = &mut s.ui().ov { o.path.pop(); } scan(s); } (FILES, Act::Row(i)) => { if let Some(o) = &mut s.ui().ov { o.sel = i; } }
        (KEYS, Act::Key(c)) => { if let Some(o) = &mut s.ui().ov { if o.text.len() < 16 { o.text.push(c); } } } (KEYS, Act::Opt(2)) => { if let Some(o) = &mut s.ui().ov { o.job ^= 1; } } (KEYS, Act::Opt(3)) => { if let Some(o) = &mut s.ui().ov { o.text.pop(); } } (KEYS, Act::Opt(1)) => { let n = s.ui().ov.as_ref().map(|o| o.text.clone()).unwrap_or_default(); { s.m().q.name = n.trim().to_string(); } s.tell(K::preset as usize); close(s); }
        (ASK, Act::Row(i)) => { let l = s.ui().ov.as_ref().and_then(|o| o.list.get(i)).map(|e| e.0.clone()).unwrap_or_default(); close(s); let (bank, cur) = { let u = s.ui(); (u.bank.clone(), u.cur) }; let s = s.clone(); if l.starts_with("ADD") { store_new(&s); } else if l.starts_with("REPLACE") { let w = s.m().q.clone(); job(move || match store::replace(&bank, cur, &w) { Ok(()) => { s.open_bank(&bank, cur); s.say("STORED", 3.0); } Err(e) => s.say(e.to_uppercase(), 5.0) }); } else if l.starts_with("SAVE") { let real = l.contains("REAL"); let w = s.m().q.clone(); job(move || { let r = store::export_single(&w, real); s.say(r.unwrap_or_else(|e| e), 5.0); }); }
            else if l.starts_with("DELETE BANK") { ask(&s, "DELETE THE BANK?", &bank, &["KEEP IT", "YES, DELETE IT FOR GOOD"]); } else if l.starts_with("YES") && title.starts_with("DELETE") { job(move || match store::delete(&bank) { Ok(()) => { let mut u = s.ui(); u.bank = store::OURS.into(); u.cur = 0; drop(u); s.say("BANK DELETED", 3.0); } Err(e) => s.say(e, 4.0) }); } } _ => {}
    }
}

fn act(s: &Arc<Inst>, a: Act, x: f32) { match a { Act::Set(k, v) => s.set(k, v, true), Act::Flip(k) => { let v = s.m().get(k); s.set(k, 1 - v, true); } Act::Step(i, d) => { s.ui().sel = Some(i); step(s, i, d); } Act::Seg(n) => { s.ui().sel = Some(n / 16); own_set(s, CTL[n / 16].own, (n % 16) as i32); } Act::Preset(j) => { let mut u = s.ui(); u.cur = j; u.sel = None; } Act::Own(id) => own(s, id), Act::Slide => { if let Some(c) = CTL.iter().find(|c| c.t == T::Slider) { s.ui().amount = (((x - c.x as f32) / c.w as f32) * 100.0).round().clamp(0.0, 100.0) as i32; } } _ => {} } }
fn fft(x: &mut [(f32, f32)]) { let n = x.len(); let mut j = 0; for i in 1..n { let mut b = n >> 1; while j & b != 0 { j ^= b; b >>= 1; } j |= b; if i < j { x.swap(i, j); } } let mut l = 2; while l <= n { let a = -std::f32::consts::TAU / l as f32; for i in (0..n).step_by(l) { for k in 0..l / 2 { let (s, c) = (a * k as f32).sin_cos(); let u = x[i + k]; let v = x[i + k + l / 2]; let v = (v.0 * c - v.1 * s, v.0 * s + v.1 * c); x[i + k] = (u.0 + v.0, u.1 + v.1); x[i + k + l / 2] = (u.0 - v.0, u.1 - v.1); } } l <<= 1; } }
/// A finger on the steps: across the bars it draws; the numbers above and below only choose a step.
fn bar(s: &Inst, r: [i32; 4], x: f32, y: f32, _: f32, sy: f32) { let i = ((x - r[0] as f32) / (r[2] as f32 / 16.0)).floor().clamp(0.0, 15.0) as usize; let (y0, h) = (r[1] as f32 + 38.0, r[3] as f32 - 72.0); if sy < y0 || sy > y0 + h { let mut u = s.ui(); u.step = i; u.sel = None; return; } set_step(s, i, (((y0 + h - 5.0 - y) / (h - 10.0)) * 100.0).round().clamp(0.0, 100.0) as i32); }
impl Screen {
    fn analyse(&mut self, s: &Inst, t: f64) { if RESET.swap(false, Relaxed) { self.peaks.clear(); self.lv[2] = 0.0; } if t - self.sp_t < 60.0 || s.ui().hold { return; } self.sp_t = t; s.tap(&mut self.tap); let n = 1024usize << s.ui().fft; let a = &self.tap[4096 - n..]; let mut f: Vec<(f32, f32)> = a.iter().enumerate().map(|(i, v)| ((v.0 + v.1) * 0.5 * (0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / n as f32).cos()), 0.0)).collect(); fft(&mut f);
        let mag: Vec<f32> = f[..n / 2].iter().map(|v| v.0.hypot(v.1) * 4.0 / n as f32).collect(); let old = std::mem::take(&mut self.spec); self.spec = (0..160).map(|i| { let q = |i: f32| 20.0 * 1000f32.powf(i / 160.0) * n as f32 / 44100.0; let (lo, hi) = (q(i as f32), q(i as f32 + 1.0)); let m = if hi - lo < 1.0 { let k = lo.floor() as usize; let g = |k: usize| mag.get(k).copied().unwrap_or(0.0); g(k) + (g(k + 1) - g(k)) * (lo - k as f32) } else { (lo as usize..=(hi as usize).min(n / 2 - 1)).map(|k| mag[k]).fold(0.0, f32::max) }; let y = ((20.0 * m.max(1e-6).log10() + 84.0) / 84.0).clamp(0.01, 0.99); let o = old.get(i).copied().unwrap_or(0.0); if y > o { y } else { o * 0.8 + y * 0.2 } }).collect();
        if self.peaks.len() != 160 { self.peaks = vec![0.0; 160]; } for (p, v) in self.peaks.iter_mut().zip(&self.spec) { *p = p.max(*v); } let pk = |g: fn(&(f32, f32)) -> f32| self.tap[4096 - 2646..].iter().map(|v| g(v).abs()).fold(0.0, f32::max); let (l, r) = (pk(|v| v.0), pk(|v| v.1)); self.lv = [l.max(self.lv[0] * 0.8), r.max(self.lv[1] * 0.8), self.lv[2].max(l).max(r)]; }
    fn frame(&mut self, id: i32, pg: i32, t: f64, all: bool, out: &mut [Rect]) -> usize {
        let insts = reg().clone(); if insts.is_empty() { self.cur = None; return 0; } let s = insts.iter().find(|i| i.id.load(Relaxed) == id).or_else(|| insts.iter().find(|i| self.cur.as_ref().is_some_and(|c| Arc::ptr_eq(c, i)))).unwrap_or_else(|| insts.last().unwrap()).clone(); for i in &insts { i.page.store(if Arc::ptr_eq(i, &s) { pg } else { -1 }, Relaxed); }
        if pg < 0 { for i in &insts { i.fingers.store(0, Relaxed); } self.f = [Finger::default(); 10]; self.page = -1; return 0; } let fresh = self.page != pg || !self.cur.as_ref().is_some_and(|c| Arc::ptr_eq(c, &s)); if fresh { if self.page >= 0 && s.ui().ov.is_some() { close(&s); } s.ui().sel = None; self.page = pg; self.cur = Some(s.clone()); s.wheel_acc.store(0, Relaxed); }
        let model = MODEL3D.load(Relaxed); let redo = fresh || all || model != self.model; self.model = model; self.ground(pg as usize);
        // the data wheel: one step per percent, on what is chosen
        let a = s.wheel_acc.load(Relaxed); let d = a / 100; if d != 0 { s.wheel_acc.fetch_sub(d * 100, Relaxed); self.wheel(&s, d); }
        // held steppers repeat, faster and faster
        for f in &mut self.f { if let (true, true, Some(Hit { a: Act::Step(i, d), .. })) = (f.down, f.on, f.hit) { if t - f.since > 400.0 && t >= f.rep { f.reps += 1; f.rep = t + if f.reps > 12 { 33.0 } else { 90.0 }; step(&s, i, d); f.moved = true; } } }
        if PAGES[pg as usize] == "ANALYZER" { self.analyse(&s, t); }
        let m = s.m().clone(); let press: Vec<[i32; 4]> = self.f.iter().filter(|f| f.down && f.on).filter_map(|f| f.hit).map(|h| h.r).collect(); let (w, h) = { let u = s.ui(); let mut b = B { s: &s, m: &m, u: &u, cv: &self.cv, w: Vec::with_capacity(80), h: vec![], press }; if let Some(o) = &u.ov { overlay(&mut b, o); } else { page(&mut b, pg as usize, (&self.spec, &self.peaks, &self.tap, self.lv)); }
            if t < u.msg_until && !u.msg.is_empty() { let z = if self.cv.width(&u.msg, F::M, 32.0) > 1100.0 { 26.0 } else { 32.0 }; let bw = (self.cv.width(&u.msg, F::M, z) + 80.0).min(1240.0); b.add(vec![P::Box(640.0 - bw / 2.0, 520.0, bw, 84.0, 6.0, INK, 0.0), P::Text(640.0, 573.0, u.msg.clone(), F::M, z, GROUND, A::C)]); } (b.w, b.h) };
        self.hits = h; let mut dirty: Vec<[i32; 4]> = vec![]; if redo || w.len() != self.list.len() { dirty.push([0, 0, W, H]); } else { for (a, b) in self.list.iter().zip(&w) { if a.h != b.h { dirty.push([a.r[0].min(b.r[0]).max(0), a.r[1].min(b.r[1]).max(0), a.r[2].max(b.r[2]).min(W), a.r[3].max(b.r[3]).min(H)]); } } if dirty.len() > out.len().min(60) { dirty = vec![[0, 0, W, H]]; } }
        self.list = w; let mut n = 0; for r in dirty { if r[2] <= r[0] || r[3] <= r[1] { continue; } self.cv.redraw(r, &self.bg[0], &self.list); out[n] = Rect { x: r[0], y: r[1], w: r[2] - r[0], h: r[3] - r[1] }; n += 1; } n
    }
    fn wheel(&mut self, s: &Arc<Inst>, d: i32) {
        { let mut u = s.ui(); if let Some(o) = &mut u.ov { let n = o.list.len(); if o.kind == FILES && n > 0 { o.sel = (o.sel as i32 + d).clamp(0, n as i32 - 1) as usize; if o.sel < o.top { o.top = o.sel; } if o.sel > o.top + 6 { o.top = o.sel - 6; } } return; } }
        let sel = s.ui().sel.filter(|i| CTL[*i].page as i32 == self.page); if let Some(i) = sel { step(s, i, d); return; }
        if PAGES[self.page as usize] == "SEQ" { let (i, tr) = { let u = s.ui(); (u.step, u.track as usize) }; let v = s.m().get(S0 + tr * 16 + i); return set_step(s, i, (v + d).max(0)); }
        if PAGES[self.page as usize] == "PROGRAMS" { let mut u = s.ui(); let n = store::bank(&u.bank).map_or(0, |b| b.singles.len()); if n > 0 { u.cur = (u.cur as i32 + d).clamp(0, n as i32 - 1) as usize; } }
    }
    fn finger(&mut self, f: usize, ph: i32, x: f32, y: f32) {
        let Some(s) = self.cur.clone() else { return }; if f > 9 || self.page < 0 { return; } let t = now(); let inside = |r: &[i32; 4], e: f32| x >= r[0] as f32 - e && y >= r[1] as f32 - e && x < (r[0] + r[2]) as f32 + e && y < (r[1] + r[3]) as f32 + e;
        match ph {
            0 => { s.fingers.fetch_add(1, Relaxed); let hit = self.hits.iter().rev().find(|h| inside(&h.r, 0.0)).copied(); self.f[f] = Finger { down: true, hit, sx: x, sy: y, on: true, since: t, rep: 0.0, reps: 0, moved: false }; if let Some(Hit { a: Act::Slide, .. }) = hit { act(&s, Act::Slide, x); } if let Some(Hit { a: Act::Bars, r }) = hit { bar(&s, r, x, y, x, y); } if let Some(Hit { a: Act::Step(i, _), .. }) = hit { s.ui().sel = Some(i); } }
            1 => { let g = &mut self.f[f]; if !g.down { return; } if (x - g.sx).hypot(y - g.sy) > 16.0 && !matches!(g.hit, Some(Hit { a: Act::Step(..), .. })) { g.moved = true; } g.on = g.hit.as_ref().is_some_and(|h| inside(&h.r, 14.0)); match g.hit.map(|h| h.a) { Some(Act::Slide) => act(&s, Act::Slide, x), Some(Act::Bars) => { let r = g.hit.unwrap().r; bar(&s, r, x, y, g.sx, g.sy); } Some(Act::Row(_)) if g.moved => { let mut u = s.ui(); if let Some(o) = &mut u.ov { if o.kind == FILES { let d = ((g.sy - y) / 70.0) as i32; if d != 0 { g.sy -= d as f32 * 70.0; o.top = (o.top as i32 + d).clamp(0, (o.list.len() as i32 - 7).max(0)) as usize; } } } } _ => {} } }
            _ => { let g = self.f[f]; self.f[f] = Finger::default(); if !g.down { return; } s.fingers.store((s.fingers.load(Relaxed) - 1).max(0), Relaxed); let Some(h) = g.hit else { return }; if let Act::Preset(_) = h.a { let d = g.sy - y; if d.abs() > 60.0 { self.wheel_page(&s, if d > 0.0 { 14 } else { -14 }); return; } }
                if !g.on || matches!(h.a, Act::Slide | Act::Bars) || (g.moved && matches!(h.a, Act::Row(_) | Act::Step(..))) { return; } let ov = s.ui().ov.is_some();
                if let Act::Preset(j) | Act::Row(j) = h.a { let two = self.last_row.0 == j && t - self.last_row.1 < 450.0; self.last_row = if two { (usize::MAX, 0.0) } else { (j, t) }; if two { if ov { if s.ui().ov.as_ref().is_some_and(|o| o.kind == FILES) { return take(&s, j); } } else { return own(&s, "load"); } } } if ov { over(&s, h.a); } else { act(&s, h.a, x); } }
        }
    }
    fn wheel_page(&mut self, s: &Arc<Inst>, d: i32) { let mut u = s.ui(); let n = store::bank(&u.bank).map_or(0, |b| b.singles.len()) as i32; let c = (u.cur as i32 / 14 * 14 + d).clamp(0, (n - 1).max(0) / 14 * 14); u.cur = c as usize; u.sel = None; }
}
fn with<R>(f: impl FnOnce(&mut Screen) -> R) -> R { let mut g = S.lock().unwrap_or_else(|e| e.into_inner()); f(g.get_or_insert_with(Screen::new)) }
#[unsafe(no_mangle)] pub extern "C" fn ss_ui_frame(id: c_int, page: c_int, now: f64, all: c_int, out: *mut Rect, max: c_int) -> c_int { let o = if out.is_null() || max <= 0 { &mut [][..] } else { unsafe { std::slice::from_raw_parts_mut(out, max as usize) } }; std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| with(|s| s.frame(id, page, now, all != 0, o)))).unwrap_or(0) as c_int }
#[unsafe(no_mangle)] pub extern "C" fn ss_ui_px() -> *const u32 { with(|s| s.cv.px.as_ptr()) }
#[unsafe(no_mangle)] pub extern "C" fn ss_ui_finger(f: c_int, ph: c_int, x: f32, y: f32) { let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| with(|s| s.finger(f as usize, ph, x, y)))); }
#[unsafe(no_mangle)] pub extern "C" fn ss_log_line(s: *const c_char) { engine::log(&unsafe { std::ffi::CStr::from_ptr(s) }.to_string_lossy()); }
const _: () = assert!(N < 256);
