//! A small software canvas: the shapes of Bluebox's line art, anti-aliased, into a 1280 x 628 picture. Only what changed is drawn again.
use std::collections::HashMap; use std::sync::Arc;
pub const W: i32 = 1280; pub const H: i32 = 628;
// Bluebox's own colours; the shades between are mixed as in zerosize-ui's skin.rs.
pub const GROUND: u32 = 0x1E4DA8; pub const INK: u32 = 0xF4F7FF; pub const RED: u32 = 0xFF7A3D;
pub const fn mix(t: u32) -> u32 { let mut o = 0; let mut s = 0; while s < 24 { let (g, i) = ((GROUND >> s & 255) as i32, (INK >> s & 255) as i32); o |= ((g * 100 + (i - g) * t as i32) / 100) as u32 * (1 << s); s += 8; } o }
pub const INK2: u32 = mix(78); pub const LINE: u32 = mix(52); pub const FIELD: u32 = mix(10);

#[derive(Clone, Copy, PartialEq)] pub enum F { M, MB, S } #[derive(Clone, Copy, PartialEq)] pub enum A { L, C, R }
#[derive(Clone)] pub enum P { Fill(f32, f32, f32, f32, u32), Box(f32, f32, f32, f32, f32, u32, f32), Disc(f32, f32, f32, u32), Arc(f32, f32, f32, f32, f32, u32, f32), Line(f32, f32, f32, f32, u32, f32), Poly(Arc<Vec<(f32, f32)>>, u32, f32), Text(f32, f32, String, F, f32, u32, A), Dots(f32, f32, f32, f32) }
#[derive(Clone)] pub struct Wd { pub r: [i32; 4], pub h: u64, pub p: Vec<P> }

pub struct Canvas { pub px: Vec<u32>, clip: [i32; 4], fonts: [fontdue::Font; 3], glyphs: HashMap<(u8, char, u32), (fontdue::Metrics, Vec<u8>)> }
fn bl(d: &mut u32, c: u32, a: f32) { if a <= 0.0 { return; } if a >= 0.999 { *d = c; return; } let a = (a * 256.0) as u32; let (rb, g) = (*d & 0xFF00FF, *d & 0xFF00); *d = (rb + ((c & 0xFF00FF).wrapping_sub(rb).wrapping_mul(a) >> 8) & 0xFF00FF) | (g + ((c & 0xFF00).wrapping_sub(g).wrapping_mul(a) >> 8) & 0xFF00); }
impl Canvas {
    pub fn new() -> Self { let f = |b: &[u8]| fontdue::Font::from_bytes(b, fontdue::FontSettings { scale: 40.0, ..Default::default() }).unwrap(); Self { px: vec![GROUND; (W * H) as usize], clip: [0, 0, W, H], fonts: [f(include_bytes!("../../art/GeistMono-Medium.ttf")), f(include_bytes!("../../art/GeistMono-Bold.ttf")), f(include_bytes!("../../art/Geist-Medium.ttf"))], glyphs: HashMap::new() } }
    pub fn width(&self, s: &str, f: F, z: f32) -> f32 { let sp = if f == F::S { -z / 48.0 } else { 0.0 }; s.chars().map(|c| self.fonts[f as usize].metrics(c, z).advance_width + sp).sum() }
    fn shape(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, c: u32, cov: impl Fn(f32, f32) -> f32) { let k = self.clip; for y in (y0.floor() as i32).max(k[1])..(y1.ceil() as i32).min(k[3]) { for x in (x0.floor() as i32).max(k[0])..(x1.ceil() as i32).min(k[2]) { bl(&mut self.px[(y * W + x) as usize], c, cov(x as f32 + 0.5, y as f32 + 0.5)); } } }
    fn seg(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, c: u32, t: f32) { let (dx, dy) = (x1 - x0, y1 - y0); let l = (dx * dx + dy * dy).max(1e-6); let h = t / 2.0; self.shape(x0.min(x1) - h - 1.0, y0.min(y1) - h - 1.0, x0.max(x1) + h + 1.0, y0.max(y1) + h + 1.0, c, |x, y| { let u = (((x - x0) * dx + (y - y0) * dy) / l).clamp(0.0, 1.0); h + 0.5 - ((x - x0 - u * dx).powi(2) + (y - y0 - u * dy).powi(2)).sqrt() }); }
    pub fn draw(&mut self, p: &P) { match *p {
        P::Fill(x, y, w, h, c) => self.shape(x, y, x + w, y + h, c, |_, _| 1.0),
        P::Box(x, y, w, h, r, c, t) => { let (cx, cy, hx, hy) = (x + w / 2.0, y + h / 2.0, w / 2.0 - r, h / 2.0 - r); self.shape(x - 1.0, y - 1.0, x + w + 1.0, y + h + 1.0, c, |a, b| { let (dx, dy) = ((a - cx).abs() - hx, (b - cy).abs() - hy); let d = if dx > 0.0 && dy > 0.0 { (dx * dx + dy * dy).sqrt() } else { dx.max(dy) } - r; let v = 0.5 - d; if t > 0.0 { v.min(0.5 + d + t) } else { v } }); }
        P::Disc(cx, cy, r, c) => self.shape(cx - r - 1.0, cy - r - 1.0, cx + r + 1.0, cy + r + 1.0, c, |x, y| r + 0.5 - ((x - cx).powi(2) + (y - cy).powi(2)).sqrt()),
        P::Arc(cx, cy, r, a0, a1, c, t) => { let full = a1 - a0 >= 6.28; let (mid, half) = ((a0 + a1) / 2.0, (a1 - a0) / 2.0); let e = r + t / 2.0 + 1.0; self.shape(cx - e, cy - e, cx + e, cy + e, c, |x, y| { let (dx, dy) = (x - cx, y - cy); let d = (dx * dx + dy * dy).sqrt(); let v = t / 2.0 + 0.5 - (d - r).abs(); if v <= 0.0 || full { return v; } let mut a = dx.atan2(-dy) - mid; while a > std::f32::consts::PI { a -= std::f32::consts::TAU; } while a < -std::f32::consts::PI { a += std::f32::consts::TAU; } v.min((half - a.abs()) * d + 0.5) }); }
        P::Line(a, b, x, y, c, t) => self.seg(a, b, x, y, c, t), P::Poly(ref v, c, t) => for q in v.windows(2) { self.seg(q[0].0, q[0].1, q[1].0, q[1].1, c, t); },
        P::Dots(x, y, w, h) => for j in 0..3 { for i in 0..=24 { self.draw(&P::Disc(x + w * i as f32 / 24.0, y + h * j as f32 / 2.0, 1.6, INK2)); } },
        P::Text(x, y, ref s, f, z, c, a) => { let w = self.width(s, f, z); let sp = if f == F::S { -z / 48.0 } else { 0.0 }; let mut x = match a { A::L => x, A::C => x - w / 2.0, A::R => x - w }; for ch in s.chars() { let key = (f as u8, ch, (z * 10.0) as u32); let fnt = &self.fonts[f as usize]; let (m, b) = self.glyphs.entry(key).or_insert_with(|| fnt.rasterize(ch, z)); let (gx, gy) = ((x + 0.5).floor() as i32 + m.xmin, y.round() as i32 - m.ymin - m.height as i32); let k = self.clip; for j in 0..m.height as i32 { for i in 0..m.width as i32 { let (u, v) = (gx + i, gy + j); if u >= k[0] && u < k[2] && v >= k[1] && v < k[3] { bl(&mut self.px[(v * W + u) as usize], c, f32::from(b[(j * m.width as i32 + i) as usize]) / 255.0); } } } x += m.advance_width + sp; } }
    } }
    /// Draws the rectangle `r` again: the ground, then every widget in it.
    pub fn redraw(&mut self, r: [i32; 4], bg: &[u32], list: &[Wd]) { self.clip = [r[0].max(0), r[1].max(0), r[2].min(W), r[3].min(H)]; let k = self.clip; for y in k[1]..k[3] { let a = (y * W + k[0]) as usize; let b = (y * W + k[2]) as usize; if a < b { self.px[a..b].copy_from_slice(&bg[a..b]); } } for w in list { if w.r[0] < k[2] && w.r[2] > k[0] && w.r[1] < k[3] && w.r[3] > k[1] { for p in &w.p { self.draw(p); } } } self.clip = [0, 0, W, H]; }
    pub fn wd(&self, p: Vec<P>) -> Wd {
        let mut h = 0xcbf29ce484222325u64; let mut f = |x: u64| h = (h ^ x).wrapping_mul(0x100000001b3); let mut r = [f32::MAX, f32::MAX, f32::MIN, f32::MIN]; let mut b = |a: f32, b: f32, c: f32, d: f32| { r[0] = r[0].min(a); r[1] = r[1].min(b); r[2] = r[2].max(c); r[3] = r[3].max(d); };
        for q in &p { let mut n = |t: u64, v: &[f32], c: u32| { f(t); for x in v { f(u64::from(x.to_bits())); } f(u64::from(c)); }; match q {
            P::Fill(x, y, w, h, c) => { n(1, &[*x, *y, *w, *h], *c); b(*x, *y, x + w, y + h); } P::Box(x, y, w, h, r, c, t) => { n(2, &[*x, *y, *w, *h, *r, *t], *c); b(*x, *y, x + w, y + h); } P::Disc(x, y, r, c) => { n(3, &[*x, *y, *r], *c); b(x - r, y - r, x + r, y + r); } P::Arc(x, y, r, s, e, c, t) => { n(4, &[*x, *y, *r, *s, *e, *t], *c); b(x - r - t, y - r - t, x + r + t, y + r + t); }
            P::Line(x, y, u, v, c, t) => { n(5, &[*x, *y, *u, *v, *t], *c); b(x.min(*u) - t, y.min(*v) - t, x.max(*u) + t, y.max(*v) + t); } P::Poly(v, c, t) => { n(6, &[*t], *c); for (x, y) in v.iter() { f(u64::from(x.to_bits()) << 32 | u64::from(y.to_bits())); b(x - t, y - t, x + t, y + t); } } P::Dots(x, y, w, h) => { n(7, &[*x, *y, *w, *h], 0); b(x - 2.0, y - 2.0, x + w + 2.0, y + h + 2.0); }
            P::Text(x, y, s, fo, z, c, a) => { n(8, &[*x, *y, *z, *fo as u8 as f32, *a as u8 as f32], *c); for c in s.bytes() { f(u64::from(c)); } let w = self.width(s, *fo, *z); let l = match a { A::L => *x, A::C => x - w / 2.0, A::R => x - w }; b(l - 2.0, y - z, l + w + 3.0, y + z * 0.32); }
        } } Wd { r: if p.is_empty() { [0; 4] } else { [r[0] as i32 - 2, r[1] as i32 - 2, r[2] as i32 + 3, r[3] as i32 + 3] }, h, p }
    }
}
