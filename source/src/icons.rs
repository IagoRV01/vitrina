//! Vector icons drawn from SDF primitives (weather symbols, media controls, gallery icons).
use crate::config::Kind;
use crate::draw::Painter;
use crate::util::{rgb, rgba, Col, Rect, WHITE};
use std::f32::consts::{PI, TAU};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Wx {
    Sun,
    Moon,
    PartSun,
    PartMoon,
    Cloud,
    Fog,
    Drizzle,
    Rain,
    Snow,
    Thunder,
}

pub fn wx_of(code: i32, day: bool) -> Wx {
    match code {
        0 | 1 => {
            if day {
                Wx::Sun
            } else {
                Wx::Moon
            }
        }
        2 => {
            if day {
                Wx::PartSun
            } else {
                Wx::PartMoon
            }
        }
        3 => Wx::Cloud,
        45 | 48 => Wx::Fog,
        51..=57 => Wx::Drizzle,
        61..=67 | 80..=82 => Wx::Rain,
        71..=77 | 85 | 86 => Wx::Snow,
        95..=99 => Wx::Thunder,
        _ => Wx::Cloud,
    }
}

const SUN: u32 = 0xFFD60A;
const DROP: u32 = 0x5AC8FA;

fn sun(p: &mut Painter, cx: f32, cy: f32, s: f32) {
    let c = rgb(SUN);
    p.circle(cx, cy, s * 0.21, c);
    for i in 0..8 {
        let a = i as f32 * TAU / 8.0;
        let (sx, sy) = (a.sin(), -a.cos());
        p.line(cx + sx * s * 0.32, cy + sy * s * 0.32, cx + sx * s * 0.43, cy + sy * s * 0.43, s * 0.075, c);
    }
}

fn moon(p: &mut Painter, cx: f32, cy: f32, s: f32, c: Col) {
    p.crescent(cx, cy, s * 0.34, s * 0.2, -s * 0.14, s * 0.29, c);
}

/// Cloud centred on (cx, cy) fitting a box of size s.
pub fn cloud(p: &mut Painter, cx: f32, cy: f32, s: f32, c: Col) {
    let y = cy + s * 0.06;
    p.rrect(Rect::new(cx - s * 0.42, y - s * 0.04, s * 0.84, s * 0.28), s * 0.14, c);
    p.circle(cx - s * 0.17, y - s * 0.02, s * 0.17, c);
    p.circle(cx + s * 0.07, y - s * 0.11, s * 0.24, c);
}

pub fn wx_icon(p: &mut Painter, w: Wx, cx: f32, cy: f32, s: f32) {
    let cl = WHITE;
    match w {
        Wx::Sun => sun(p, cx, cy, s),
        Wx::Moon => moon(p, cx, cy, s, cl),
        Wx::PartSun => {
            sun(p, cx - s * 0.16, cy - s * 0.14, s * 0.78);
            cloud(p, cx + s * 0.08, cy + s * 0.1, s * 0.82, cl);
        }
        Wx::PartMoon => {
            moon(p, cx - s * 0.12, cy - s * 0.14, s * 0.7, cl);
            cloud(p, cx + s * 0.08, cy + s * 0.12, s * 0.8, rgba(0xE8EEF6, 1.0));
        }
        Wx::Cloud => cloud(p, cx, cy, s, cl),
        Wx::Fog => {
            cloud(p, cx, cy - s * 0.12, s * 0.8, cl);
            for (i, wd) in [0.62f32, 0.5].iter().enumerate() {
                let yy = cy + s * (0.24 + i as f32 * 0.13);
                p.line(cx - s * wd * 0.5, yy, cx + s * wd * 0.5, yy, s * 0.07, cl);
            }
        }
        Wx::Drizzle | Wx::Rain | Wx::Snow | Wx::Thunder => {
            cloud(p, cx, cy - s * 0.14, s * 0.86, cl);
            let base = cy + s * 0.2;
            match w {
                Wx::Rain => {
                    for i in -1..=1 {
                        let x = cx + i as f32 * s * 0.2;
                        p.line(x + s * 0.04, base, x - s * 0.03, base + s * 0.18, s * 0.07, rgb(DROP));
                    }
                }
                Wx::Drizzle => {
                    for i in -1..=1 {
                        let x = cx + i as f32 * s * 0.2;
                        p.circle(x, base + s * 0.06, s * 0.045, rgb(DROP));
                        p.circle(x - s * 0.06, base + s * 0.2, s * 0.045, rgb(DROP));
                    }
                }
                Wx::Snow => {
                    for i in -1..=1 {
                        let x = cx + i as f32 * s * 0.2;
                        p.circle(x, base + s * 0.05, s * 0.05, cl);
                        p.circle(x - s * 0.08, base + s * 0.2, s * 0.05, cl);
                    }
                }
                _ => {
                    let c = rgb(SUN);
                    let o = |x: f32, y: f32| (cx + x * s, cy + y * s);
                    p.tri([o(0.07, 0.06), o(-0.12, 0.3), o(0.02, 0.3)], s * 0.01, c);
                    p.tri([o(-0.04, 0.24), o(0.11, 0.24), o(-0.08, 0.48)], s * 0.01, c);
                }
            }
        }
    }
}

// ---------------------------------------------------------------- media controls
pub fn play(p: &mut Painter, cx: f32, cy: f32, s: f32, c: Col) {
    p.tri([(cx - s * 0.32, cy - s * 0.42), (cx - s * 0.32, cy + s * 0.42), (cx + s * 0.42, cy)], s * 0.06, c);
}
pub fn pause(p: &mut Painter, cx: f32, cy: f32, s: f32, c: Col) {
    p.rrect(Rect::new(cx - s * 0.34, cy - s * 0.42, s * 0.24, s * 0.84), s * 0.06, c);
    p.rrect(Rect::new(cx + s * 0.1, cy - s * 0.42, s * 0.24, s * 0.84), s * 0.06, c);
}
pub fn skip(p: &mut Painter, cx: f32, cy: f32, s: f32, c: Col, fwd: bool) {
    let d = if fwd { 1.0 } else { -1.0 };
    for k in 0..2 {
        let x0 = cx + d * (-s * 0.46 + k as f32 * s * 0.44);
        p.tri([(x0, cy - s * 0.3), (x0, cy + s * 0.3), (x0 + d * s * 0.44, cy)], s * 0.04, c);
    }
}

/// Two beamed eighth notes.
pub fn note(p: &mut Painter, cx: f32, cy: f32, s: f32, c: Col) {
    let r = s * 0.15;
    let (x1, y1) = (cx - s * 0.22, cy + s * 0.28);
    let (x2, y2) = (cx + s * 0.26, cy + s * 0.2);
    p.circle(x1, y1, r, c);
    p.circle(x2, y2, r, c);
    let w = s * 0.08;
    p.line(x1 + r - w * 0.5, y1, x1 + r - w * 0.5, cy - s * 0.3, w, c);
    p.line(x2 + r - w * 0.5, y2, x2 + r - w * 0.5, cy - s * 0.38, w, c);
    p.line(x1 + r - w * 0.5, cy - s * 0.3, x2 + r - w * 0.5, cy - s * 0.38, s * 0.13, c);
}

pub fn check(p: &mut Painter, x: f32, y: f32, s: f32, c: Col) {
    p.line(x, y + s * 0.5, x + s * 0.35, y + s * 0.85, s * 0.16, c);
    p.line(x + s * 0.35, y + s * 0.85, x + s, y + s * 0.1, s * 0.16, c);
}

pub fn bolt(p: &mut Painter, cx: f32, cy: f32, s: f32, c: Col) {
    let o = |x: f32, y: f32| (cx + x * s, cy + y * s);
    p.tri([o(0.12, -0.5), o(-0.3, 0.1), o(0.02, 0.1)], 0.0, c);
    p.tri([o(-0.02, -0.1), o(0.3, -0.1), o(-0.12, 0.5)], 0.0, c);
}

/// Battery-ring centre glyph per device kind (simple shapes).
pub fn device(p: &mut Painter, kind: crate::data::BattKind, cx: f32, cy: f32, s: f32, c: Col) {
    use crate::data::BattKind::*;
    match kind {
        Pad => {
            p.rrect(Rect::new(cx - s * 0.45, cy - s * 0.22, s * 0.9, s * 0.44), s * 0.2, c);
            p.circle(cx - s * 0.32, cy + s * 0.18, s * 0.16, c);
            p.circle(cx + s * 0.32, cy + s * 0.18, s * 0.16, c);
        }
        Mouse => {
            p.rrect(Rect::new(cx - s * 0.24, cy - s * 0.4, s * 0.48, s * 0.8), s * 0.24, c);
        }
        Keyboard => {
            p.rrect(Rect::new(cx - s * 0.48, cy - s * 0.24, s * 0.96, s * 0.48), s * 0.08, c);
        }
        Headset => {
            p.arc(cx, cy + s * 0.05, s * 0.34, s * 0.09, -PI * 0.5, PI, c);
            p.rrect(Rect::new(cx - s * 0.44, cy, s * 0.18, s * 0.32), s * 0.06, c);
            p.rrect(Rect::new(cx + s * 0.26, cy, s * 0.18, s * 0.32), s * 0.06, c);
        }
        System | Other => {
            p.rrect(Rect::new(cx - s * 0.42, cy - s * 0.2, s * 0.76, s * 0.4), s * 0.1, c);
            p.rrect(Rect::new(cx + s * 0.36, cy - s * 0.08, s * 0.07, s * 0.16), s * 0.03, c);
        }
    }
}

/// App-style icon for the gallery sidebar.
pub fn kind_icon(p: &mut Painter, k: Kind, r: Rect) {
    let s = r.w;
    let rad = s * 0.24;
    let (cx, cy) = (r.cx(), r.cy());
    match k {
        Kind::Reloj => {
            p.rrect(r, rad, rgb(0x1C1C1E));
            p.circle(cx, cy, s * 0.36, WHITE);
            p.line(cx, cy, cx, cy - s * 0.24, s * 0.07, rgb(0x1C1C1E));
            p.line(cx, cy, cx + s * 0.16, cy + s * 0.06, s * 0.07, rgb(0x1C1C1E));
            p.circle(cx, cy, s * 0.05, rgb(0xFF9500));
        }
        Kind::Calendario => {
            p.rrect(r, rad, WHITE);
            p.push_clip(r, rad);
            p.rrect(Rect::new(r.x, r.y, s, s * 0.3), 0.0, rgb(0xFF3B30));
            p.pop_clip();
            p.text(cx, r.y + s * 0.86, "9", s * 0.5, crate::text::W::Medium, rgb(0x1C1C1E), crate::draw::Align::Center);
        }
        Kind::Tiempo => {
            p.rrect_v(r, rad, rgb(0x2D7FD8), rgb(0x67B4EE));
            sun(p, cx - s * 0.1, cy - s * 0.08, s * 0.6);
            cloud(p, cx + s * 0.08, cy + s * 0.1, s * 0.62, WHITE);
        }
        Kind::Monitor => {
            p.rrect(r, rad, rgb(0x1C1C1E));
            p.arc(cx, cy, s * 0.3, s * 0.1, 0.0, TAU, rgba(0x30D158, 0.25));
            p.arc(cx, cy, s * 0.3, s * 0.1, 0.0, TAU * 0.68, rgb(0x30D158));
        }
        Kind::Baterias => {
            p.rrect_v(r, rad, rgb(0x34C759), rgb(0x248A3D));
            p.rrect(Rect::new(cx - s * 0.28, cy - s * 0.14, s * 0.5, s * 0.28), s * 0.07, WHITE);
            p.rrect(Rect::new(cx + s * 0.24, cy - s * 0.06, s * 0.06, s * 0.12), s * 0.02, WHITE);
        }
        Kind::Notas => {
            p.rrect_v(r, rad, rgb(0xFFE16A), rgb(0xFFC800));
            p.push_clip(r, rad);
            p.rrect(Rect::new(r.x, r.y + s * 0.3, s, s * 0.7), 0.0, WHITE);
            p.pop_clip();
            for i in 0..3 {
                let y = r.y + s * (0.48 + i as f32 * 0.14);
                p.line(r.x + s * 0.2, y, r.right() - s * 0.2, y, s * 0.03, rgba(0x8E8E93, 0.6));
            }
        }
        Kind::Recordatorios => {
            p.rrect(r, rad, WHITE);
            for (i, c) in [0x007AFF, 0xFF9500, 0xFF3B30].iter().enumerate() {
                let y = r.y + s * (0.28 + i as f32 * 0.22);
                p.circle(r.x + s * 0.27, y, s * 0.07, rgb(*c));
                p.line(r.x + s * 0.44, y, r.right() - s * 0.18, y, s * 0.05, rgba(0x8E8E93, 0.5));
            }
        }
        Kind::Musica => {
            p.rrect_v(r, rad, rgb(0xFF6482), rgb(0xFA2D48));
            note(p, cx, cy, s * 0.62, WHITE);
        }
        Kind::Ia => {
            p.rrect_v(r, rad, rgb(0x7D7AFF), rgb(0xBF5AF2));
            for (i, f) in [0.82f32, 0.45, 0.66].iter().enumerate() {
                let y = r.y + s * (0.3 + i as f32 * 0.2);
                let bar = Rect::new(r.x + s * 0.2, y - s * 0.045, s * 0.6, s * 0.09);
                p.rrect(bar, s * 0.045, rgba(0xFFFFFF, 0.35));
                p.rrect(Rect::new(bar.x, bar.y, bar.w * f, bar.h), s * 0.045, WHITE);
            }
        }
        Kind::Fotos => {
            p.rrect(r, rad, WHITE);
            let cols = [0xFF9500, 0xFFCC00, 0x34C759, 0x30B0C7, 0x007AFF, 0xAF52DE, 0xFF2D55, 0xFF3B30];
            for (i, c) in cols.iter().enumerate() {
                let a = i as f32 * TAU / 8.0;
                let (dx, dy) = (a.sin() * s * 0.17, -a.cos() * s * 0.17);
                p.rrect(Rect::new(cx + dx - s * 0.1, cy + dy - s * 0.1, s * 0.2, s * 0.2), s * 0.1, rgba(*c, 0.85));
            }
        }
    }
}

pub fn all_icon(p: &mut Painter, r: Rect, c: Col) {
    let s = r.w;
    p.rrect(r, s * 0.24, c);
    for i in 0..2 {
        for j in 0..2 {
            p.rrect(
                Rect::new(r.x + s * (0.2 + i as f32 * 0.32), r.y + s * (0.2 + j as f32 * 0.32), s * 0.28, s * 0.28),
                s * 0.07,
                WHITE,
            );
        }
    }
}
