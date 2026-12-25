//! Photo-editor style snapping: edges, centres, margins, gaps and matching sizes.
use crate::{H, W};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect { pub x: i32, pub y: i32, pub w: i32, pub h: i32 }
impl Rect {
    pub fn r(&self) -> i32 { self.x + self.w }
    pub fn b(&self) -> i32 { self.y + self.h }
}

/// A line to draw while dragging, in panel pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Guide { pub vertical: bool, pub at: i32, pub from: i32, pub to: i32 }

pub const MARGIN: i32 = 8;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Handle { pub dx: i32, pub dy: i32 }   // -1, 0 or 1 per axis

/// (target coordinate, span on the other axis)
type Target = (i32, i32, i32);

fn targets(others: &[Rect], vertical: bool, size: Option<i32>) -> Vec<Target> {
    let (len, cross) = if vertical { (W, H) } else { (H, W) };
    let mut t = vec![(0, 0, cross), (MARGIN, 0, cross), (len / 2, 0, cross), (len - MARGIN, 0, cross), (len, 0, cross)];
    let _ = size;
    for o in others {
        let (a, s, c0, c1) = if vertical { (o.x, o.w, o.y, o.b()) } else { (o.y, o.h, o.x, o.r()) };
        for p in [a, a + s / 2, a + s, a - MARGIN, a + s + MARGIN] { t.push((p, c0, c1)); }
    }
    t
}

fn best(points: &[i32], targets: &[Target], tol: i32) -> Option<i32> {
    let mut found: Option<i32> = None;
    for p in points { for t in targets {
        let d = t.0 - p;
        if d.abs() <= tol && found.is_none_or(|f| d.abs() < f.abs()) { found = Some(d); }
    } }
    found
}

fn guides(r: Rect, others: &[Rect], out: &mut Vec<Guide>) {
    for vertical in [true, false] {
        let (a, s, c0, c1) = if vertical { (r.x, r.w, r.y, r.b()) } else { (r.y, r.h, r.x, r.r()) };
        for p in [a, a + s / 2, a + s] {
            let mut hit: Option<(i32, i32)> = None;
            for t in targets(others, vertical, None) {
                if t.0 == p { let h = hit.get_or_insert((c0, c1)); h.0 = h.0.min(t.1); h.1 = h.1.max(t.2); }
            }
            if let Some((from, to)) = hit {
                let g = Guide { vertical, at: p, from, to };
                if !out.contains(&g) { out.push(g); }
            }
        }
    }
}

fn clamp_move(mut r: Rect) -> Rect {
    r.x = r.x.clamp(0, (W - r.w).max(0));
    r.y = r.y.clamp(0, (H - r.h).max(0));
    r
}

pub fn snap_move(r: Rect, others: &[Rect], tol: i32, on: bool) -> (Rect, Vec<Guide>) {
    let mut r = clamp_move(r);
    let mut g = vec![];
    if on {
        if let Some(d) = best(&[r.x, r.x + r.w / 2, r.r()], &targets(others, true, None), tol) { r.x += d; }
        if let Some(d) = best(&[r.y, r.y + r.h / 2, r.b()], &targets(others, false, None), tol) { r.y += d; }
        r = clamp_move(r);
        // Equal gaps: centre between the nearest neighbours on each side.
        for vertical in [true, false] {
            let axis = |o: &Rect| if vertical { (o.x, o.w, o.y, o.b()) } else { (o.y, o.h, o.x, o.r()) };
            let me = axis(&r);
            let row = others.iter().map(axis).filter(|o| o.2 < me.3 && o.3 > me.2);
            let (mut before, mut after) = (None::<i32>, None::<i32>);
            for o in row {
                if o.0 + o.1 <= me.0 { before = Some(before.map_or(o.0 + o.1, |b| b.max(o.0 + o.1))); }
                if o.0 >= me.0 + me.1 { after = Some(after.map_or(o.0, |b| b.min(o.0))); }
            }
            if let (Some(b), Some(a)) = (before, after) {
                let p = b + (a - b - me.1) / 2;
                if (p - me.0).abs() <= tol { if vertical { r.x = p } else { r.y = p } }
            }
        }
        guides(r, others, &mut g);
    }
    (r, g)
}

/// `r` is the unsnapped rectangle after dragging `handle`; `min` is the smallest allowed size.
pub fn snap_resize(start: Rect, dx: i32, dy: i32, handle: Handle, min: (i32, i32), others: &[Rect], tol: i32, on: bool) -> (Rect, Vec<Guide>) {
    let axis = |a: i32, s: i32, d: i32, side: i32, min: i32, len: i32, vertical: bool| -> (i32, i32) {
        if side == 0 { return (a, s); }
        let moving = if side < 0 { a + d } else { a + s + d };
        let fixed = if side < 0 { a + s } else { a };
        let mut t = targets(others, vertical, None);
        for o in others {                            // match another widget's size
            let os = if vertical { o.w } else { o.h };
            t.push((fixed + side * os, 0, 0));
        }
        let m = if on { moving + best(&[moving], &t, tol).unwrap_or(0) } else { moving };
        if side < 0 { let m = m.clamp(0, (fixed - min).max(0)); (m, fixed - m) } else { let m = m.clamp((fixed + min).min(len), len); (a, m - a) }
    };
    let (x, w) = axis(start.x, start.w, dx, handle.dx, min.0, W, true);
    let (y, h) = axis(start.y, start.h, dy, handle.dy, min.1, H, false);
    let r = Rect { x, y, w, h };
    let mut g = vec![];
    if on { guides(r, others, &mut g); }
    (r, g)
}

#[cfg(test)]
mod tests {
    use super::*;
    const A: Rect = Rect { x: 100, y: 40, w: 100, h: 80 };

    #[test] fn snaps_to_neighbour_edge_and_reports_guide() {
        let (r, g) = snap_move(Rect { x: 97, y: 150, w: 60, h: 40 }, &[A], 6, true);
        assert_eq!(r.x, 100);
        assert!(g.iter().any(|g| g.vertical && g.at == 100 && g.from == 0 || g.from == 40));
    }
    #[test] fn snaps_to_standard_gap() {
        assert_eq!(snap_move(Rect { x: 211, y: 40, w: 50, h: 80 }, &[A], 6, true).0.x, 208);
    }
    #[test] fn snaps_to_screen_centre() {
        assert_eq!(snap_move(Rect { x: 344, y: 90, w: 100, h: 90 }, &[], 5, true).0, Rect { x: 346, y: 91, w: 100, h: 90 });
    }
    #[test] fn disabled_leaves_position_alone_but_on_screen() {
        assert_eq!(snap_move(Rect { x: 97, y: 150, w: 60, h: 40 }, &[A], 6, false).0.x, 97);
        assert_eq!(snap_move(Rect { x: 900, y: -50, w: 60, h: 40 }, &[], 6, false).0, Rect { x: 732, y: 0, w: 60, h: 40 });
    }
    #[test] fn resize_matches_sibling_width_and_respects_minimum() {
        let s = Rect { x: 300, y: 130, w: 60, h: 40 };
        let h = Handle { dx: 1, dy: 0 };
        assert_eq!(snap_resize(s, 43, 0, h, (20, 20), &[A], 5, true).0.w, 100);
        assert_eq!(snap_resize(s, -500, 0, h, (20, 20), &[], 5, true).0.w, 20);
        let l = snap_resize(s, 500, 0, Handle { dx: -1, dy: 0 }, (20, 20), &[], 5, false).0;
        assert_eq!((l.x, l.w), (340, 20));
        assert_eq!(snap_resize(s, 5000, 5000, Handle { dx: 1, dy: 1 }, (20, 20), &[], 5, true).0, Rect { x: 300, y: 130, w: 492, h: 142 });
    }
    #[test] fn equal_gaps_between_neighbours() {
        let b = Rect { x: 400, y: 40, w: 100, h: 80 };
        assert_eq!(snap_move(Rect { x: 268, y: 52, w: 60, h: 50 }, &[A, b], 4, true).0.x, 270);
    }
}
