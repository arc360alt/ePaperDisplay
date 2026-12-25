//! A tiny 1-bit drawing surface. Everything lands on pure black or white, because that is all
//! the panel can show; greys are expressed as ordered dither patterns.
use ab_glyph::{Font, FontRef, GlyphId, PxScale, ScaleFont, point};
use std::sync::LazyLock;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Weight { Medium, Semi, Bold }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Align { Left, Center, Right }

struct Fonts { medium: FontRef<'static>, semi: FontRef<'static>, bold: FontRef<'static>, icons: FontRef<'static> }

pub const ICON_FONT: &[u8] = include_bytes!("../../../assets/fonts/MaterialIcons-Regular.ttf");

static FONTS: LazyLock<Fonts> = LazyLock::new(|| Fonts {
    medium: FontRef::try_from_slice(include_bytes!("../../../assets/fonts/Inter-Medium.ttf")).unwrap(),
    semi: FontRef::try_from_slice(include_bytes!("../../../assets/fonts/Inter-SemiBold.ttf")).unwrap(),
    bold: FontRef::try_from_slice(include_bytes!("../../../assets/fonts/Inter-Bold.ttf")).unwrap(),
    icons: FontRef::try_from_slice(ICON_FONT).unwrap(),
});

fn font(w: Weight) -> &'static FontRef<'static> {
    match w { Weight::Medium => &FONTS.medium, Weight::Semi => &FONTS.semi, Weight::Bold => &FONTS.bold }
}
fn em(f: &FontRef, px: f32) -> PxScale {
    PxScale::from(px * f.height_unscaled() / f.units_per_em().unwrap_or(1000.0))
}

const BAYER: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];

#[derive(Clone)]
pub struct Canvas { pub w: i32, pub h: i32, px: Vec<bool> }

/// Cap height of Inter relative to the em, used to centre text optically.
const CAP: f32 = 0.727;

impl Canvas {
    pub fn new(w: i32, h: i32) -> Self {
        let (w, h) = (w.max(1), h.max(1));
        Self { w, h, px: vec![false; (w * h) as usize] }
    }
    #[inline] pub fn get(&self, x: i32, y: i32) -> bool {
        x >= 0 && y >= 0 && x < self.w && y < self.h && self.px[(y * self.w + x) as usize]
    }
    #[inline] pub fn set(&mut self, x: i32, y: i32, black: bool) {
        if x >= 0 && y >= 0 && x < self.w && y < self.h { self.px[(y * self.w + x) as usize] = black; }
    }
    pub fn invert(&mut self) { for p in &mut self.px { *p = !*p; } }

    pub fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, black: bool) {
        for yy in y.max(0)..(y + h).min(self.h) { for xx in x.max(0)..(x + w).min(self.w) { self.set(xx, yy, black); } }
    }
    /// `level` 0 = white .. 16 = black.
    pub fn shade(&mut self, x: i32, y: i32, w: i32, h: i32, level: u8) {
        for yy in y.max(0)..(y + h).min(self.h) { for xx in x.max(0)..(x + w).min(self.w) {
            if BAYER[(yy & 3) as usize][(xx & 3) as usize] < level { self.set(xx, yy, true); }
        } }
    }
    fn in_round(px: f32, py: f32, w: f32, h: f32, r: f32) -> bool {
        if px < 0.0 || py < 0.0 || px > w || py > h { return false; }
        let dx = (r - px).max(px - (w - r)).max(0.0);
        let dy = (r - py).max(py - (h - r)).max(0.0);
        dx * dx + dy * dy <= r * r
    }
    pub fn round_rect(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32, black: bool) {
        let r = (r.min(w / 2).min(h / 2)).max(0) as f32;
        for yy in 0..h { for xx in 0..w {
            if Self::in_round(xx as f32 + 0.5, yy as f32 + 0.5, w as f32, h as f32, r) { self.set(x + xx, y + yy, black); }
        } }
    }
    pub fn stroke_round(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32, t: i32) {
        let r = (r.min(w / 2).min(h / 2)).max(0) as f32;
        let tf = t as f32;
        for yy in 0..h { for xx in 0..w {
            let (px, py) = (xx as f32 + 0.5, yy as f32 + 0.5);
            if Self::in_round(px, py, w as f32, h as f32, r)
                && !Self::in_round(px - tf, py - tf, w as f32 - 2.0 * tf, h as f32 - 2.0 * tf, (r - tf).max(0.0)) {
                self.set(x + xx, y + yy, true);
            }
        } }
    }
    /// Horizontal or vertical progress bar.
    pub fn bar(&mut self, x: i32, y: i32, w: i32, h: i32, frac: f32) {
        if w < 4 || h < 3 { return; }
        let r = if h >= 8 { 4.min(h / 2) } else { 0 };
        self.stroke_round(x, y, w, h, r, if h >= 8 { 2 } else { 1 });
        let inset = if h >= 12 { 4 } else if h >= 8 { 2 } else { 1 };
        let fw = ((w - 2 * inset) as f32 * frac.clamp(0.0, 1.0)).round() as i32;
        if fw > 0 { self.round_rect(x + inset, y + inset, fw, h - 2 * inset, (r - inset).max(0), true); }
    }
    pub fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, t: f32) {
        let (dx, dy) = (x1 - x0, y1 - y0);
        let len2 = dx * dx + dy * dy;
        let r = t / 2.0;
        for yy in (y0.min(y1) - r).floor() as i32..=(y0.max(y1) + r).ceil() as i32 {
            for xx in (x0.min(x1) - r).floor() as i32..=(x0.max(x1) + r).ceil() as i32 {
                let (px, py) = (xx as f32 + 0.5, yy as f32 + 0.5);
                let k = if len2 == 0.0 { 0.0 } else { (((px - x0) * dx + (py - y0) * dy) / len2).clamp(0.0, 1.0) };
                let (ex, ey) = (px - x0 - k * dx, py - y0 - k * dy);
                if ex * ex + ey * ey <= r * r { self.set(xx, yy, true); }
            }
        }
    }
    pub fn disc(&mut self, cx: f32, cy: f32, r: f32, black: bool) {
        for yy in (cy - r).floor() as i32..=(cy + r).ceil() as i32 { for xx in (cx - r).floor() as i32..=(cx + r).ceil() as i32 {
            let (dx, dy) = (xx as f32 + 0.5 - cx, yy as f32 + 0.5 - cy);
            if dx * dx + dy * dy <= r * r { self.set(xx, yy, black); }
        } }
    }
    /// Ring segment. Angles in turns, clockwise, 0 = 12 o'clock.
    pub fn arc(&mut self, cx: f32, cy: f32, r: f32, t: f32, from: f32, to: f32, level: u8) {
        for yy in (cy - r).floor() as i32..=(cy + r).ceil() as i32 { for xx in (cx - r).floor() as i32..=(cx + r).ceil() as i32 {
            let (dx, dy) = (xx as f32 + 0.5 - cx, yy as f32 + 0.5 - cy);
            let d = (dx * dx + dy * dy).sqrt();
            if d > r || d < r - t { continue; }
            let mut a = dx.atan2(-dy) / std::f32::consts::TAU;
            while a < from { a += 1.0; }
            if a <= to && BAYER[(yy & 3) as usize][(xx & 3) as usize] < level { self.set(xx, yy, true); }
        } }
    }

    // ---- text -------------------------------------------------------------------------------
    pub fn text_width(s: &str, px: f32, w: Weight) -> f32 {
        let f = font(w);
        let sf = f.as_scaled(em(f, px));
        let mut last: Option<GlyphId> = None;
        let mut x = 0.0;
        for ch in s.chars() {
            let g = f.glyph_id(ch);
            if let Some(l) = last { x += sf.kern(l, g); }
            x += sf.h_advance(g).round();
            last = Some(g);
        }
        x
    }
    /// Draw text with its baseline at `y`.
    pub fn text(&mut self, s: &str, x: i32, y: i32, px: f32, w: Weight, black: bool) {
        let f = font(w);
        let scale = em(f, px);
        let sf = f.as_scaled(scale);
        let mut last: Option<GlyphId> = None;
        let mut pen = x as f32;
        for ch in s.chars() {
            let g = f.glyph_id(ch);
            if let Some(l) = last { pen += sf.kern(l, g); }
            if let Some(o) = f.outline_glyph(g.with_scale_and_position(scale, point(pen.round(), y as f32))) {
                let b = o.px_bounds();
                o.draw(|gx, gy, c| if c > 0.45 { self.set(b.min.x as i32 + gx as i32, b.min.y as i32 + gy as i32, black) });
            }
            pen += sf.h_advance(g).round();
            last = Some(g);
        }
    }
    /// Single line, vertically centred on its capitals within the box, shortened with … if needed.
    pub fn text_in(&mut self, s: &str, b: (i32, i32, i32, i32), px: f32, w: Weight, a: Align) {
        let s = Self::ellipsize(s, b.2 as f32, px, w);
        let tw = Self::text_width(&s, px, w) as i32;
        let x = match a { Align::Left => b.0, Align::Center => b.0 + (b.2 - tw) / 2, Align::Right => b.0 + b.2 - tw };
        let y = b.1 as f32 + (b.3 as f32 + px * CAP) / 2.0;
        self.text(&s, x, y.round() as i32, px, w, true);
    }
    pub fn ellipsize(s: &str, max: f32, px: f32, w: Weight) -> String {
        if Self::text_width(s, px, w) <= max { return s.to_string(); }
        let mut t: Vec<char> = s.chars().collect();
        while t.pop().is_some() {
            let c: String = t.iter().collect::<String>().trim_end().to_string() + "…";
            if Self::text_width(&c, px, w) <= max { return c; }
        }
        String::new()
    }
    /// Largest size (in whole pixels) at which `s` fits a box.
    pub fn fit(s: &str, bw: i32, bh: i32, min: f32, max: f32, w: Weight) -> f32 {
        let mut px = (bh as f32 / CAP).min(max).floor();
        let tw = Self::text_width(s, px, w);
        if tw > bw as f32 { px = (px * bw as f32 / tw).floor(); }
        while px > min && Self::text_width(s, px, w) > bw as f32 { px -= 1.0; }
        px.max(min)
    }
    pub fn wrap(s: &str, bw: i32, px: f32, w: Weight) -> Vec<String> {
        let mut out = vec![];
        for para in s.split('\n') {
            let mut line = String::new();
            for word in para.split_whitespace() {
                let t = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
                if Self::text_width(&t, px, w) <= bw as f32 { line = t; continue; }
                if !line.is_empty() { out.push(std::mem::take(&mut line)); }
                // A word wider than the box is broken mid-word rather than overflowing.
                let mut piece = String::new();
                for ch in word.chars() {
                    piece.push(ch);
                    if Self::text_width(&piece, px, w) > bw as f32 && piece.chars().count() > 1 {
                        piece.pop();
                        out.push(std::mem::replace(&mut piece, ch.to_string()));
                    }
                }
                line = piece;
            }
            out.push(line);
        }
        out
    }
    /// Wrapped text at the largest size that fits; clipped with … at the minimum size.
    pub fn paragraph(&mut self, s: &str, b: (i32, i32, i32, i32), min: f32, max: f32, w: Weight, a: Align) {
        let mut px = max;
        let lh = |px: f32| (px * 1.25).round() as i32;
        let mut lines = Self::wrap(s, b.2, px, w);
        while px > min && lines.len() as i32 * lh(px) > b.3 { px -= 1.0; lines = Self::wrap(s, b.2, px, w); }
        let fits = (b.3 / lh(px)).max(1) as usize;
        if lines.len() > fits {
            lines.truncate(fits);
            if let Some(l) = lines.last_mut() { *l = Self::ellipsize(&format!("{l} …………"), b.2 as f32, px, w).replace("……", "…").replace(" …", "…"); }
        }
        let y0 = b.1 + (b.3 - lines.len() as i32 * lh(px)).max(0) / 2;
        for (i, l) in lines.iter().enumerate() {
            self.text_in(l, (b.0, y0 + i as i32 * lh(px), b.2, lh(px)), px, w, a);
        }
    }

    /// Material icon with its box's top-left at x, y.
    pub fn icon(&mut self, ch: char, x: i32, y: i32, size: i32, black: bool) {
        let f = &FONTS.icons;
        let scale = em(f, size as f32);
        let g = f.glyph_id(ch).with_scale_and_position(scale, point(x as f32, (y + size) as f32));
        if let Some(o) = f.outline_glyph(g) {
            let b = o.px_bounds();
            o.draw(|gx, gy, c| if c > 0.45 { self.set(b.min.x as i32 + gx as i32, b.min.y as i32 + gy as i32, black) });
        }
    }

    pub fn blit(&mut self, src: &Canvas, x: i32, y: i32) {
        for yy in 0..src.h { for xx in 0..src.w { self.set(x + xx, y + yy, src.get(xx, yy)); } }
    }
    /// Overlay only the black pixels.
    pub fn stamp(&mut self, src: &Canvas, x: i32, y: i32) {
        for yy in 0..src.h { for xx in 0..src.w { if src.get(xx, yy) { self.set(x + xx, y + yy, true); } } }
    }

    /// Floyd–Steinberg dithered picture; `cover` crops to fill, otherwise it is letterboxed.
    pub fn picture(&mut self, img: &image::GrayImage, x: i32, y: i32, w: i32, h: i32, cover: bool) {
        if w < 2 || h < 2 || img.width() == 0 || img.height() == 0 { return; }
        let (iw, ih) = (img.width() as f32, img.height() as f32);
        let k = if cover { (w as f32 / iw).max(h as f32 / ih) } else { (w as f32 / iw).min(h as f32 / ih) };
        let (sw, sh) = (((iw * k).round() as u32).max(1), ((ih * k).round() as u32).max(1));
        let s = image::imageops::resize(img, sw, sh, image::imageops::FilterType::Triangle);
        let (ox, oy) = ((w - sw as i32) / 2, (h - sh as i32) / 2);
        // Stretch contrast a little: e-paper blacks are soft.
        let (mut lo, mut hi) = (255u8, 0u8);
        for p in s.pixels() { lo = lo.min(p[0]); hi = hi.max(p[0]); }
        let span = (hi.saturating_sub(lo)).max(1) as f32;
        let mut err = vec![0f32; (sw as usize + 2) * 2];
        let n = sw as usize + 2;
        for yy in 0..sh as usize {
            let (a, b) = err.split_at_mut(n);
            let (row, next) = if yy % 2 == 0 { (a, b) } else { (b, a) };
            next.fill(0.0);
            for xx in 0..sw as usize {
                let v = (s.get_pixel(xx as u32, yy as u32)[0] - lo) as f32 / span * 255.0 + row[xx + 1];
                let black = v < 128.0;
                let e = v - if black { 0.0 } else { 255.0 };
                row[xx + 2] += e * 7.0 / 16.0;
                next[xx] += e * 3.0 / 16.0; next[xx + 1] += e * 5.0 / 16.0; next[xx + 2] += e / 16.0;
                let (tx, ty) = (xx as i32 + ox, yy as i32 + oy);
                if tx >= 0 && ty >= 0 && tx < w && ty < h { self.set(x + tx, y + ty, black); }
            }
        }
    }

    // ---- output ------------------------------------------------------------------------------
    /// Device format: rows of packed bits, MSB first, 1 = white.
    pub fn pack(&self) -> Vec<u8> {
        let stride = (self.w as usize).div_ceil(8);
        let mut out = vec![0xFFu8; stride * self.h as usize];
        for y in 0..self.h as usize { for x in 0..self.w as usize {
            if self.px[y * self.w as usize + x] { out[y * stride + x / 8] &= !(0x80 >> (x % 8)); }
        } }
        out
    }
    /// BGRA pixels, each canvas pixel repeated `k` times, coloured like the real panel.
    pub fn bgra(&self, k: u32) -> image::RgbaImage {
        let mut img = image::RgbaImage::new(self.w as u32 * k, self.h as u32 * k);
        for (x, y, p) in img.enumerate_pixels_mut() {
            *p = if self.get((x / k) as i32, (y / k) as i32) { image::Rgba([0x20, 0x1c, 0x1c, 255]) } else { image::Rgba([0xe4, 0xec, 0xec, 255]) };
        }
        img
    }
    pub fn to_png(&self, path: &std::path::Path) -> anyhow::Result<()> {
        let img = image::GrayImage::from_fn(self.w as u32, self.h as u32, |x, y| image::Luma([if self.get(x as i32, y as i32) { 0 } else { 255 }]));
        img.save(path)?;
        Ok(())
    }
}
