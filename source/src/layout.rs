//! Keeps the widgets in place when the screen changes: resolution, scale, taskbar or monitor
//! (Sunshine and Remote Desktop switch it on the fly).
//!
//! Every screen size the user has arranged widgets on is remembered (`Config::disposiciones`) and
//! comes back exactly. On any other size the positions are worked out from the most similar one
//! and are never saved, so passing through a small screen cannot spoil the arrangement.
use crate::app::App;
use crate::util::{log, Rect};
use crate::widgets::dims;
use serde::{Deserialize, Serialize};

/// Widgets this close move together.
const NEAR: f32 = 40.0;
const EDGE: f32 = 12.0;

/// Where the widgets go on one screen size.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Disposicion {
    /// logical size of the work area
    pub pantalla: (u32, u32),
    /// how much the widgets were shrunk to fit (1 = not at all); `pos` is in the shrunk units
    pub zoom: f32,
    /// (widget, x, y)
    pub pos: Vec<(u64, f32, f32)>,
}

impl Disposicion {
    fn is(&self, s: (u32, u32)) -> bool {
        self.pantalla.0.abs_diff(s.0) <= 2 && self.pantalla.1.abs_diff(s.1) <= 2
    }
    fn unlike(&self, s: (u32, u32)) -> f32 {
        (self.pantalla.0 as f32 / s.0 as f32).ln().abs() + (self.pantalla.1 as f32 / s.1 as f32).ln().abs()
    }
}

/// A widget and the screen its position belongs to.
#[derive(Clone, Copy, Debug)]
struct Item {
    id: u64,
    r: Rect,
    from: (f32, f32),
}

/// New start of a span that goes from `a` to `b`: it keeps its distance to the nearest edge, or
/// its share of the screen when it is in the middle.
fn anchor(a: f32, b: f32, from: f32, to: f32) -> f32 {
    let c = (a + b) / 2.0 / from;
    let v = if c < 0.4 {
        a
    } else if c > 0.6 {
        a + to - from
    } else {
        c * to - (b - a) / 2.0
    };
    v.min(to - EDGE - (b - a)).max(EDGE).round()
}

fn fits(r: &Rect, to: (f32, f32)) -> bool {
    r.x >= 0.0 && r.y >= 0.0 && r.right() <= to.0 && r.bottom() <= to.1
}

fn tidy(v: &[Rect], to: (f32, f32)) -> bool {
    v.iter().enumerate().all(|(i, r)| fits(r, to) && !v[..i].iter().any(|o| o.overlaps(r, 0.0)))
}

/// Moves whole groups of neighbours, so the arrangement stays the same.
fn by_groups(items: &[Item], to: (f32, f32)) -> Vec<Rect> {
    let mut group: Vec<usize> = (0..items.len()).collect();
    for i in 0..items.len() {
        for j in 0..i {
            if items[i].from == items[j].from && items[i].r.overlaps(&items[j].r, NEAR) {
                let (a, b) = (group[i], group[j]);
                group.iter_mut().filter(|g| **g == a).for_each(|g| *g = b);
            }
        }
    }
    let mut out: Vec<Rect> = items.iter().map(|i| i.r).collect();
    for g in 0..items.len() {
        let m: Vec<usize> = (0..items.len()).filter(|i| group[*i] == g).collect();
        let Some(&first) = m.first() else { continue };
        let from = items[first].from;
        if from == to {
            continue;
        }
        let edge = |f: fn(&Rect) -> f32, max: bool| m.iter().map(|i| f(&items[*i].r)).reduce(|a, b| if max { a.max(b) } else { a.min(b) }).unwrap_or(0.0);
        let (x0, y0) = (edge(|r| r.x, false), edge(|r| r.y, false));
        let (x1, y1) = (edge(Rect::right, true), edge(Rect::bottom, true));
        let (dx, dy) = (anchor(x0, x1, from.0, to.0) - x0, anchor(y0, y1, from.1, to.1) - y0);
        for i in m {
            out[i].x += dx;
            out[i].y += dy;
        }
    }
    out
}

/// Each widget on its own, in the free place nearest to where it should be.
fn one_by_one(items: &[Item], to: (f32, f32)) -> Option<Vec<Rect>> {
    if items.iter().map(|i| i.r.w * i.r.h).sum::<f32>() > to.0 * to.1 {
        return None;
    }
    let mut order: Vec<usize> = (0..items.len()).collect();
    // big ones first: the small ones fill the gaps
    order.sort_by(|a, b| (items[*b].r.w * items[*b].r.h).total_cmp(&(items[*a].r.w * items[*a].r.h)));
    let mut done: Vec<Option<Rect>> = vec![None; items.len()];
    for i in order {
        let Item { r, from, .. } = items[i];
        let want = Rect::new(anchor(r.x, r.right(), from.0, to.0), anchor(r.y, r.bottom(), from.1, to.1), r.w, r.h);
        let free = |r: &Rect| fits(r, to) && !done.iter().flatten().any(|o| o.overlaps(r, 7.0));
        let mut best = free(&want).then_some((0.0, want));
        if best.is_none() {
            // screen edges, the usual gap next to each placed widget, and a grid
            let near = |v: f32, len: f32, max: f32, spans: Vec<(f32, f32)>| {
                let mut c = vec![v, EDGE, max - EDGE - len];
                c.extend(spans.iter().flat_map(|(a, b)| [*a, b + crate::widgets::GAP, a - crate::widgets::GAP - len, b - len]));
                c.extend((0..).map(|k| EDGE + k as f32 * 16.0).take_while(|v| v + len <= max - EDGE));
                c.iter_mut().for_each(|c| *c = c.round());
                c.sort_by(|a, b| (a - v).abs().total_cmp(&(b - v).abs()).then(a.total_cmp(b)));
                c.dedup();
                c
            };
            let xs = near(want.x, r.w, to.0, done.iter().flatten().map(|o| (o.x, o.right())).collect());
            let ys = near(want.y, r.h, to.1, done.iter().flatten().map(|o| (o.y, o.bottom())).collect());
            // nearest first, so each row ends as soon as it cannot improve
            for x in &xs {
                for y in &ys {
                    let d = (x - want.x).powi(2) + (y - want.y).powi(2);
                    if best.map(|b| d >= b.0).unwrap_or(false) {
                        break;
                    }
                    let c = Rect::new(*x, *y, r.w, r.h);
                    if free(&c) {
                        best = Some((d, c));
                        break;
                    }
                }
            }
        }
        done[i] = Some(best?.1);
    }
    done.into_iter().collect()
}

/// Places everything on a screen of `size`, shrinking only if there is no other way.
/// `zoom`: where to start (what the user had there) and the smallest one allowed.
fn arrange(items: &[Item], size: (u32, u32), zoom: (f32, f32)) -> (f32, Vec<Rect>) {
    let to = |z: f32| (size.0 as f32 / z, size.1 as f32 / z);
    let steps = |lo: f32| (0..).map(|i| zoom.0 - i as f32 * 0.05).take_while(move |z| *z >= lo.max(0.2) - 0.001);
    // the same arrangement a little smaller reads better than another arrangement at full size
    for z in steps(zoom.1.max(0.7)) {
        let v = by_groups(items, to(z));
        // different groups must not end up touching
        let apart = |i: usize, j: usize| !v[i].overlaps(&v[j], 16.0) || items[i].r.overlaps(&items[j].r, 16.0);
        if tidy(&v, to(z)) && (0..v.len()).all(|i| (0..i).all(|j| apart(i, j))) {
            return (z, v);
        }
    }
    for z in steps(zoom.1) {
        if let Some(v) = one_by_one(items, to(z)) {
            return (z, v);
        }
    }
    let z = zoom.1.min(zoom.0);
    (z, by_groups(items, to(z)))
}

impl App {
    /// The work area is now `size` logical units: puts every widget in its place there.
    /// Returns how much to scale them (1 unless they do not fit).
    pub fn fit_widgets(&mut self, size: (u32, u32)) -> f32 {
        if self.fitted == Some(size) || size.0 < 200 || size.1 < 200 {
            return self.zoom;
        }
        let cur = self.fitted.unwrap_or(size);
        if self.cfg.disposiciones.is_empty() && !self.cfg.widgets.is_empty() {
            // settings from before 0.3.3: the positions belong to this screen, or to a bigger one
            let (mut w, mut h) = cur;
            for r in self.cfg.widgets.iter().map(|w| self.wrect(w)) {
                (w, h) = (w.max(r.right() as u32 + 32), h.max(r.bottom() as u32 + 32));
            }
            let pos = self.cfg.widgets.iter().map(|w| (w.id, w.x, w.y)).collect();
            self.cfg.disposiciones.push(Disposicion { pantalla: (w, h), zoom: self.zoom, pos });
            self.cfg.save();
        }
        let units = |s: (u32, u32), z: f32| (s.0 as f32 / z, s.1 as f32 / z);
        let base = self.cfg.disposiciones.iter().min_by(|a, b| a.unlike(size).total_cmp(&b.unlike(size))).cloned();
        let same = base.as_ref().map(|b| b.is(size)).unwrap_or(false);
        let start = base.as_ref().filter(|_| same).map(|b| b.zoom.clamp(0.2, 1.0)).unwrap_or(1.0);
        let items: Vec<Item> = self
            .cfg
            .widgets
            .iter()
            .map(|w| {
                let (ww, hh) = dims(w.tam);
                let known = base.as_ref().and_then(|b| b.pos.iter().find(|p| p.0 == w.id).map(|p| (p.1, p.2, units(if same { size } else { b.pantalla }, b.zoom.clamp(0.2, 1.0)))));
                let (x, y, from) = known.unwrap_or((w.x, w.y, units(cur, self.zoom)));
                Item { id: w.id, r: Rect::new(x, y, ww, hh), from }
            })
            .collect();
        let (zoom, placed) = arrange(&items, size, (start, crate::plat::MIN_ZOOM));
        for (w, r) in self.cfg.widgets.iter_mut().zip(&placed) {
            (w.x, w.y) = (r.x, r.y);
        }
        log(&format!("pantalla {}×{}: widgets al {:.0} %", size.0, size.1, zoom * 100.0));
        self.fitted = Some(size);
        self.zoom = zoom;
        self.placed = self.positions();
        zoom
    }

    fn positions(&self) -> Vec<(u64, f32, f32)> {
        self.cfg.widgets.iter().map(|w| (w.id, w.x, w.y)).collect()
    }

    /// Something in the settings changed: if the user moved or added a widget, this is how they
    /// want this screen size from now on.
    pub fn remember_layout(&mut self) {
        let pos = self.positions();
        for d in &mut self.cfg.disposiciones {
            // the number of a removed widget is used again
            d.pos.retain(|p| pos.iter().any(|q| q.0 == p.0));
        }
        self.cfg.disposiciones.retain(|d| !d.pos.is_empty());
        let moved = pos.iter().any(|p| !self.placed.contains(p));
        self.placed = pos.clone();
        let (Some(size), true) = (self.fitted, moved) else { return };
        self.cfg.disposiciones.retain(|d| !d.is(size));
        self.cfg.disposiciones.insert(0, Disposicion { pantalla: size, zoom: self.zoom, pos });
        self.cfg.disposiciones.truncate(8);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UHD: (u32, u32) = (2560, 1392);
    const FHD: (u32, u32) = (1920, 1032);

    fn items(v: &[(f32, f32, f32, f32)], from: (u32, u32)) -> Vec<Item> {
        v.iter().enumerate().map(|(i, r)| Item { id: i as u64, r: Rect::new(r.0, r.1, r.2, r.3), from: (from.0 as f32, from.1 as f32) }).collect()
    }
    /// 2×2 block at the top right, 44 from the edge
    const BLOCK: [(f32, f32, f32, f32); 4] = [(1764.0, 88.0, 364.0, 364.0), (2152.0, 88.0, 364.0, 364.0), (2152.0, 476.0, 364.0, 170.0), (1764.0, 476.0, 364.0, 170.0)];

    #[test]
    fn a_block_on_the_right_stays_on_the_right() {
        let (z, v) = arrange(&items(&BLOCK, UHD), FHD, (1.0, 0.4));
        assert_eq!(z, 1.0);
        for (r, b) in v.iter().zip(BLOCK) {
            assert_eq!((r.x, r.y), (b.0 - 640.0, b.1));
        }
        // the same screen changes nothing
        let (z, v) = arrange(&items(&BLOCK, UHD), UHD, (1.0, 0.4));
        assert!(z == 1.0 && v.iter().zip(BLOCK).all(|(r, b)| (r.x, r.y) == (b.0, b.1)));
    }

    #[test]
    fn corners_keep_their_corner() {
        let v = [(32.0, 32.0, 170.0, 170.0), (2358.0, 32.0, 170.0, 170.0), (32.0, 1190.0, 170.0, 170.0), (1195.0, 611.0, 170.0, 170.0)];
        let (_, p) = arrange(&items(&v, UHD), FHD, (1.0, 0.4));
        assert_eq!(p.iter().map(|r| (r.x, r.y)).collect::<Vec<_>>(), [(32.0, 32.0), (1718.0, 32.0), (32.0, 830.0), (875.0, 431.0)]);
    }

    #[test]
    fn a_full_desktop_shrinks_until_it_fits() {
        let full: Vec<_> = (0..13).flat_map(|i| (0..7).map(move |j| (12.0 + i as f32 * 194.0, 12.0 + j as f32 * 194.0, 170.0, 170.0))).collect();
        for s in [FHD, (1280, 672), (1080, 1872), (800, 552), (3440, 1392)] {
            let (z, v) = arrange(&items(&full, UHD), s, (1.0, 0.2));
            let to = (s.0 as f32 / z, s.1 as f32 / z);
            assert!(tidy(&v, to), "{s:?} al {z}");
        }
        assert_eq!(arrange(&items(&full, UHD), (3440, 1392), (1.0, 0.4)).0, 1.0);
    }

    #[test]
    fn groups_that_meet_are_spread_out() {
        let v = [(32.0, 32.0, 364.0, 364.0), (420.0, 32.0, 364.0, 364.0), (1776.0, 32.0, 364.0, 364.0), (2164.0, 32.0, 364.0, 364.0)];
        let (z, p) = arrange(&items(&v, UHD), (1280, 1392), (1.0, 0.4));
        assert!(tidy(&p, (1280.0 / z, 1392.0 / z)));
    }

    #[test]
    fn a_tiny_screen_leaves_a_gap() {
        let mut v = items(&BLOCK, UHD);
        v.push(Item { id: 9, r: Rect::new(32.0, 32.0, 170.0, 170.0), from: v[0].from });
        let (z, p) = arrange(&v, (800, 552), (1.0, 0.4));
        assert!(tidy(&p, (800.0 / z, 552.0 / z)) && !p[..4].iter().any(|r| r.overlaps(&p[4], 7.0)), "{z} {p:?}");
    }

    #[test]
    fn saved_with_the_settings() {
        let d = Disposicion { pantalla: UHD, zoom: 0.85, pos: vec![(3, 1764.0, 88.0), (4, 2152.0, 88.0)] };
        let c = crate::config::Config { disposiciones: vec![d.clone()], ..Default::default() };
        let t = toml::to_string_pretty(&c).unwrap();
        assert_eq!(toml::from_str::<crate::config::Config>(&t).unwrap().disposiciones, [d]);
        // settings of older versions
        assert!(toml::from_str::<crate::config::Config>("vidrio = true").unwrap().disposiciones.is_empty());
    }
}
