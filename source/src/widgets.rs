//! The widgets themselves: layout and drawing in logical units (macOS proportions).
use crate::config::{Config, Kind, Place, Size, WidgetCfg};
use crate::data::{self, Data};
use crate::draw::{Align, Glass, Painter};
use crate::gpu::ImgData;
use crate::icons::{self, wx_icon, wx_of};
use crate::text::W;
use crate::theme::Theme;
use crate::util::*;
use chrono::{DateTime, Datelike, Local, NaiveDate, Offset, TimeZone, Timelike, Utc};
use std::collections::HashMap;
use std::f32::consts::TAU;
use std::path::PathBuf;

pub const SMALL: f32 = 170.0;
pub const GAP: f32 = 24.0;
pub const RADIUS: f32 = 22.0;
/// Corner of the glass cards (macOS Tahoe rounds widgets more, with continuous corners).
pub const GLASS_RADIUS: f32 = 30.0;
/// Drawn over solid white in the glass look: reads as cut out of it.
const CUT: Col = [0.0, 0.0, 0.0, 0.62];
const PAD: f32 = 16.0;

pub fn dims(s: Size) -> (f32, f32) {
    match s {
        Size::Pequeno => (SMALL, SMALL),
        Size::Mediano => (SMALL * 2.0 + GAP, SMALL),
        Size::Grande => (SMALL * 2.0 + GAP, SMALL * 2.0 + GAP),
    }
}

pub fn sizes(k: Kind) -> &'static [Size] {
    match k {
        Kind::Reloj | Kind::Baterias | Kind::Musica => &[Size::Pequeno, Size::Mediano],
        _ => &[Size::Pequeno, Size::Mediano, Size::Grande],
    }
}

pub fn name(k: Kind) -> &'static str {
    match k {
        Kind::Reloj => "Reloj",
        Kind::Calendario => "Calendario",
        Kind::Tiempo => "Tiempo",
        Kind::Monitor => "Monitor",
        Kind::Baterias => "Baterías",
        Kind::Notas => "Notas",
        Kind::Recordatorios => "Recordatorios",
        Kind::Musica => "Música",
        Kind::Fotos => "Fotos",
        Kind::Ia => "Límites de IA",
    }
}

pub fn variant_name(k: Kind, s: Size) -> &'static str {
    match (k, s) {
        (Kind::Reloj, Size::Pequeno) => "Ciudad",
        (Kind::Reloj, _) => "Reloj mundial",
        (Kind::Calendario, Size::Pequeno) => "Próximo",
        (Kind::Calendario, Size::Mediano) => "Agenda y mes",
        (Kind::Calendario, Size::Grande) => "Mes",
        (Kind::Tiempo, Size::Pequeno) => "Pronóstico",
        (Kind::Tiempo, Size::Mediano) => "Por horas",
        (Kind::Tiempo, Size::Grande) => "Semana",
        (Kind::Monitor, Size::Grande) => "Detalle",
        (Kind::Notas, Size::Grande) => "Todas las notas",
        (Kind::Recordatorios, Size::Grande) => "Lista",
        (Kind::Fotos, _) => "Destacadas",
        (Kind::Ia, Size::Pequeno) => "Anillos",
        (Kind::Ia, Size::Mediano) => "Barras",
        (Kind::Ia, Size::Grande) => "Detalle",
        _ => s.name(),
    }
}

pub fn desc(k: Kind) -> &'static str {
    match k {
        Kind::Reloj => "Consulta la hora de tu ciudad o de cualquier lugar del mundo.",
        Kind::Calendario => "Mira la fecha de hoy, el mes y tus próximos eventos.",
        Kind::Tiempo => "Consulta el tiempo actual y el pronóstico de una ubicación.",
        Kind::Monitor => "CPU, todas tus GPU, memoria, discos y temperaturas.",
        Kind::Baterias => "Batería de mandos, ratones y otros dispositivos.",
        Kind::Notas => "Ten a la vista tus notas (notas.md en la carpeta de Vitrina).",
        Kind::Recordatorios => "Marca tareas pendientes directamente en el escritorio.",
        Kind::Musica => "Controla lo que suena en cualquier reproductor.",
        Kind::Fotos => "Recuerdos de tu carpeta de imágenes, uno nuevo cada hora.",
        Kind::Ia => "Cuánto te queda de Claude, Codex, Antigravity y tus cuentas de T3 Code: 5 horas y semana.",
    }
}

/// Cards made of glass in glass mode (photos keep their picture and only get the rim).
pub fn glass_card(k: Kind, s: Size) -> bool {
    let _ = s;
    k != Kind::Fotos
}

pub fn has_settings(k: Kind) -> bool {
    matches!(k, Kind::Reloj | Kind::Tiempo)
}

pub struct Ctx<'a> {
    pub now: DateTime<Local>,
    pub th: &'a Theme,
    pub d: &'a Data,
    pub cfg: &'a Config,
    pub imgs: &'a HashMap<u64, ImgData>,
    pub glass: bool,
    /// logical screen size when the wallpaper picture is loaded, so the glass can refract it
    pub wall: Option<(f32, f32)>,
}

pub enum Act {
    PlayPause,
    Next,
    Prev,
    Toggle(usize),
    Open(PathBuf),
    NextPhoto(u64),
    Launch(&'static str, &'static [&'static str]),
    Refresh,
}

// ---------------------------------------------------------------- common
fn card(p: &mut Painter, r: Rect, cx: &Ctx, bg: Option<(Col, Col)>) {
    if cx.glass {
        glass_card_bg(p, r, cx);
        return;
    }
    p.shadow(Rect::new(r.x, r.y + 3.0, r.w, r.h), RADIUS, 10.0, alpha(cx.th.shadow, 0.9));
    match bg {
        Some((a, b)) => p.rrect_v(r, RADIUS, a, b),
        None => p.rrect(r, RADIUS, cx.th.bg),
    }
    if cx.th.dark {
        p.stroke(r, RADIUS, 1.0, rgba(0xFFFFFF, 0.07));
    }
}

fn glass_card_bg(p: &mut Painter, r: Rect, cx: &Ctx) {
    let dark = cx.th.dark as u32 as f32;
    if cx.wall.is_some() {
        p.shadow(Rect::new(r.x, r.y + 2.0, r.w, r.h), GLASS_RADIUS, 9.0, rgba(0, 0.13));
    }
    let g = Glass {
        radius: GLASS_RADIUS,
        back: cx.wall.map(|(w, h)| (data::IMG_WALL, w, h)),
        blur: 15.0,
        // without the wallpaper the compositor blurs, and the glass only shades it
        tint: if cx.wall.is_some() { rgba(0, 0.0) } else { rgba(0x101012, 0.26 + 0.2 * dark) },
        dark,
    };
    p.glass(r, &g);
}

pub fn draw(p: &mut Painter, w: &WidgetCfg, r: Rect, cx: &Ctx) {
    let before = std::mem::replace(&mut p.mono, cx.glass);
    draw_kind(p, w, r, cx);
    p.mono = before;
}

fn draw_kind(p: &mut Painter, w: &WidgetCfg, r: Rect, cx: &Ctx) {
    match w.tipo {
        Kind::Reloj => clock(p, w, r, cx),
        Kind::Calendario => calendar(p, w, r, cx),
        Kind::Tiempo => weather(p, w, r, cx),
        Kind::Monitor => monitor(p, w, r, cx),
        Kind::Baterias => batteries(p, w, r, cx),
        Kind::Notas => notes(p, w, r, cx),
        Kind::Recordatorios => reminders(p, w, r, cx),
        Kind::Musica => music(p, w, r, cx),
        Kind::Fotos => photos(p, w, r, cx),
        Kind::Ia => ai(p, w, r, cx),
    }
}

pub fn hit(w: &WidgetCfg, r: Rect, x: f32, y: f32, cx: &Ctx) -> Option<Act> {
    let (lx, ly) = (x - r.x, y - r.y);
    match w.tipo {
        Kind::Musica => {
            cx.d.music.as_ref()?;
            if w.tam == Size::Mediano {
                let x0 = 170.0;
                let cw = r.w - PAD - x0;
                if (108.0..162.0).contains(&ly) {
                    let rel = (lx - x0) / cw;
                    return Some(if rel < 0.33 {
                        Act::Prev
                    } else if rel < 0.66 {
                        Act::PlayPause
                    } else {
                        Act::Next
                    });
                }
                None
            } else {
                Some(Act::PlayPause)
            }
        }
        Kind::Recordatorios => {
            let rows = reminder_rows(w, r, cx);
            for (rr, line) in rows {
                if rr.contains(x, y) {
                    return Some(Act::Toggle(line));
                }
            }
            Some(Act::Open(crate::config::reminders_path()))
        }
        Kind::Notas => Some(Act::Open(crate::config::notes_path())),
        Kind::Calendario => Some(Act::Open(crate::config::events_path())),
        Kind::Fotos => Some(Act::NextPhoto(w.id)),
        Kind::Monitor => Some(Act::Launch("plasma-systemmonitor", &[])),
        Kind::Ia => Some(Act::Refresh),
        _ => None,
    }
}

// ---------------------------------------------------------------- clock
struct CityTime {
    name: String,
    h: u32,
    m: u32,
    s: u32,
    sub: f32,
    day_rel: i64,
    offset_h: f32,
}

fn city_time(place: Option<&Place>, cx: &Ctx) -> CityTime {
    let local_off = cx.now.offset().fix().local_minus_utc() as f32 / 3600.0;
    let utc: DateTime<Utc> = cx.now.with_timezone(&Utc);
    let local_date = cx.now.date_naive();
    if let Some(pl) = place {
        if let Ok(tz) = pl.zona.parse::<chrono_tz::Tz>() {
            let t = tz.from_utc_datetime(&utc.naive_utc());
            let off = t.offset().fix().local_minus_utc() as f32 / 3600.0;
            return CityTime {
                name: pl.nombre.clone(),
                h: t.hour(),
                m: t.minute(),
                s: t.second(),
                sub: cx.now.timestamp_subsec_millis() as f32 / 1000.0,
                day_rel: (t.date_naive() - local_date).num_days(),
                offset_h: off - local_off,
            };
        }
    }
    let name = cx
        .cfg
        .ubicacion
        .as_ref()
        .map(|p| p.nombre.clone())
        .unwrap_or_else(|| data::zone_city(&data::local_zone()));
    CityTime {
        name,
        h: cx.now.hour(),
        m: cx.now.minute(),
        s: cx.now.second(),
        sub: 0.0,
        day_rel: 0,
        offset_h: 0.0,
    }
}

fn face(p: &mut Painter, cxp: f32, cyp: f32, rad: f32, t: &CityTime, label: Option<&str>, cx: &Ctx, full: bool) {
    let day = (6..18).contains(&t.h);
    let (face_c, ink, ink2) = if cx.glass {
        (if day { rgba(0xFFFFFF, 0.2) } else { rgba(0, 0.22) }, WHITE, rgba(0xFFFFFF, 0.45))
    } else if day {
        (if full { rgb(0xFFFFFF) } else if cx.th.dark { rgb(0xEDEDF0) } else { rgb(0xF2F2F7) }, rgb(0x000000), rgba(0x3C3C43, 0.4))
    } else {
        (if full { rgb(0x111113) } else { rgb(0x000000) }, rgb(0xFFFFFF), rgba(0xEBEBF5, 0.36))
    };
    if !full {
        p.circle(cxp, cyp, rad, face_c);
        if !day && !cx.th.dark {
            // night face on a light card: no border needed
        } else if !day || cx.glass {
            p.circle_stroke(cxp, cyp, rad, 1.0, rgba(0xFFFFFF, 0.14));
        }
    }
    let k = rad / 75.0;
    // minute ticks
    if full {
        for i in 0..60 {
            if i % 5 == 0 {
                continue;
            }
            let a = i as f32 * TAU / 60.0;
            let (sx, sy) = (a.sin(), -a.cos());
            p.line(cxp + sx * (rad - 2.0), cyp + sy * (rad - 2.0), cxp + sx * (rad - 5.5), cyp + sy * (rad - 5.5), 1.0, ink2);
        }
    }
    // numerals
    let ns = if full { 15.0 } else { (rad * 0.26).max(7.5) };
    let nr = if full { rad - 17.0 } else { rad - ns * 0.85 };
    for i in 1..=12 {
        let a = i as f32 * TAU / 12.0;
        let (sx, sy) = (a.sin(), -a.cos());
        let txt = i.to_string();
        let tx = cxp + sx * nr;
        let ty = cyp + sy * nr + ns * 0.36;
        p.text(tx, ty, &txt, ns, if full { W::Semibold } else { W::Medium }, ink, Align::Center);
    }
    if let Some(l) = label {
        p.text(cxp, cyp - rad * 0.3, l, 11.0 * k.max(0.7), W::Semibold, alpha(ink, 0.55), Align::Center);
    }
    // hands
    let hs = (t.h % 12) as f32 + t.m as f32 / 60.0 + t.s as f32 / 3600.0;
    let ms = t.m as f32 + t.s as f32 / 60.0;
    let ha = hs * TAU / 12.0;
    let ma = ms * TAU / 60.0;
    let hand = |p: &mut Painter, a: f32, len: f32, wd: f32| {
        let (sx, sy) = (a.sin(), -a.cos());
        let stem = rad * 0.16;
        p.line(cxp, cyp, cxp + sx * stem, cyp + sy * stem, (wd * 0.45).max(1.2), ink);
        p.line(cxp + sx * stem, cyp + sy * stem, cxp + sx * len, cyp + sy * len, wd, ink);
    };
    hand(p, ha, rad * 0.5, (5.0 * k).max(2.0));
    hand(p, ma, rad * 0.8, (4.5 * k).max(1.8));
    p.circle(cxp, cyp, (4.0 * k).max(1.8), ink);
    // seconds
    let orange = rgb(0xFF9500);
    let sa = t.s as f32 * TAU / 60.0;
    let (sx, sy) = (sa.sin(), -sa.cos());
    let _ = t.sub;
    p.line(cxp - sx * rad * 0.18, cyp - sy * rad * 0.18, cxp + sx * rad * 0.9, cyp + sy * rad * 0.9, (1.6 * k).max(1.0), orange);
    p.circle(cxp, cyp, (2.8 * k).max(1.4), orange);
    p.circle(cxp, cyp, (1.1 * k).max(0.6), if cx.glass { CUT } else { face_c });
}

fn short_code(name: &str) -> String {
    name.chars().filter(|c| c.is_alphabetic()).take(3).collect::<String>().to_uppercase()
}

fn clock(p: &mut Painter, w: &WidgetCfg, r: Rect, cx: &Ctx) {
    if w.tam == Size::Pequeno {
        let t = city_time(w.lugares.first(), cx);
        let day = (6..18).contains(&t.h);
        let bg = if day { rgb(0xFFFFFF) } else { rgb(0x111113) };
        card(p, r, cx, Some((bg, bg)));
        if !cx.glass && (!day || cx.th.dark) {
            p.stroke(r, RADIUS, 1.0, rgba(0xFFFFFF, 0.07));
        }
        face(p, r.cx(), r.cy(), r.w * 0.5 - 8.0, &t, Some(&short_code(&t.name)), cx, true);
        return;
    }
    card(p, r, cx, None);
    let mut places: Vec<Option<&Place>> = w.lugares.iter().map(Some).collect();
    if places.is_empty() {
        places = vec![None];
    }
    let defaults = default_world();
    let mut i = 0;
    while places.len() < 4 {
        places.push(Some(&defaults[i]));
        i += 1;
    }
    let colw = (r.w - 2.0 * 12.0) / 4.0;
    for (k, pl) in places.iter().take(4).enumerate() {
        let t = city_time(*pl, cx);
        let ccx = r.x + 12.0 + colw * (k as f32 + 0.5);
        let rad = 34.0;
        let ccy = r.y + 18.0 + rad;
        face(p, ccx, ccy, rad, &t, None, cx, false);
        p.text_fit(ccx, ccy + rad + 24.0, &t.name, 12.0, W::Semibold, cx.th.text, Align::Center, colw - 6.0);
        let rel = match t.day_rel {
            0 => "Hoy",
            1 => "Mañana",
            -1 => "Ayer",
            _ => "",
        };
        let off = if t.offset_h.fract().abs() > 0.01 {
            format!("{:+.1}", t.offset_h).replace('.', ",")
        } else {
            format!("{:+}", t.offset_h as i32)
        };
        let off = off.replace('-', "−");
        p.text_fit(ccx, ccy + rad + 40.0, &format!("{rel}, {off} h"), 11.0, W::Medium, cx.th.text2, Align::Center, colw - 4.0);
    }
}

pub fn default_world() -> Vec<Place> {
    let mk = |n: &str, z: &str| Place { nombre: n.into(), pais: String::new(), region: String::new(), lat: 0.0, lon: 0.0, zona: z.into() };
    vec![mk("Nueva York", "America/New_York"), mk("Tokio", "Asia/Tokyo"), mk("Sídney", "Australia/Sydney"), mk("Londres", "Europe/London")]
}

// ---------------------------------------------------------------- calendar
fn event_rows(p: &mut Painter, x: f32, y: f32, wmax: f32, hmax: f32, cx: &Ctx, today: NaiveDate) {
    let evs = &cx.d.events;
    let mut yy = y;
    if evs.is_empty() || evs[0].date != today {
        if yy + 14.0 <= y + hmax {
            p.text(x, yy + 12.0, "Sin eventos hoy", 12.0, W::Medium, cx.th.text2, Align::Left);
            yy += 22.0;
        }
    }
    let mut last_date: Option<NaiveDate> = Some(today);
    for e in evs.iter().take(8) {
        if e.date != today && last_date != Some(e.date) {
            if yy + 30.0 > y + hmax {
                break;
            }
            let label = day_label(e.date, today);
            p.text(x, yy + 11.0, &label.to_uppercase(), 10.0, W::Semibold, cx.th.text3, Align::Left);
            yy += 16.0;
            last_date = Some(e.date);
        }
        if yy + 30.0 > y + hmax {
            break;
        }
        let color = cx.th.red;
        p.rrect(Rect::new(x, yy + 1.0, 3.0, 28.0), 1.5, color);
        p.text_fit(x + 9.0, yy + 12.0, &e.title, 12.0, W::Semibold, cx.th.text, Align::Left, wmax - 10.0);
        let when = match e.time {
            Some(t) => format!("{:02}:{:02}", t.hour(), t.minute()),
            None => "Todo el día".into(),
        };
        p.text(x + 9.0, yy + 27.0, &when, 11.0, W::Medium, cx.th.text2, Align::Left);
        yy += 36.0;
    }
}

fn day_label(d: NaiveDate, today: NaiveDate) -> String {
    let diff = (d - today).num_days();
    match diff {
        0 => "Hoy".into(),
        1 => "Mañana".into(),
        2..=6 => cap(DIAS[d.weekday().num_days_from_monday() as usize]),
        _ => format!("{} de {}", d.day(), MESES[d.month0() as usize]),
    }
}

fn month_grid(p: &mut Painter, r: Rect, cx: &Ctx, today: NaiveDate, big: bool) {
    let red = cx.th.red;
    let first = NaiveDate::from_ymd_opt(today.year(), today.month(), 1).unwrap();
    let next = if today.month() == 12 {
        NaiveDate::from_ymd_opt(today.year() + 1, 1, 1).unwrap()
    } else {
        NaiveDate::from_ymd_opt(today.year(), today.month() + 1, 1).unwrap()
    };
    let ndays = (next - first).num_days() as u32;
    let off = first.weekday().num_days_from_monday();
    let cw = r.w / 7.0;
    let (hs, ls, ds) = if big { (15.0, 11.0, 14.0) } else { (10.5, 9.0, 10.5) };
    p.text(r.x + cw * 0.5 - ds * 0.35, r.y + hs, &MESES[today.month0() as usize].to_uppercase(), hs, W::Semibold, red, Align::Left);
    let top = r.y + hs + if big { 14.0 } else { 8.0 };
    let rows = ((off + ndays) as f32 / 7.0).ceil() as u32;
    let rh = (r.h - (top - r.y) - ls - 6.0) / 6.0;
    for (i, l) in DIAS_LETRA.iter().enumerate() {
        p.text(r.x + cw * (i as f32 + 0.5), top + ls, l, ls, W::Semibold, cx.th.text3, Align::Center);
    }
    let gy = top + ls + 6.0;
    for d in 1..=ndays {
        let idx = off + d - 1;
        let (col, row) = (idx % 7, idx / 7);
        let x = r.x + cw * (col as f32 + 0.5);
        let y = gy + rh * (row as f32 + 0.5);
        let is_today = d == today.day();
        let weekend = col >= 5;
        if is_today {
            p.circle(x, y, (rh * 0.5).min(cw * 0.5) - 0.5, red);
        }
        let c = if is_today && cx.glass {
            CUT
        } else if is_today {
            WHITE
        } else if weekend {
            cx.th.text2
        } else {
            cx.th.text
        };
        p.text(x, y + ds * 0.36, &d.to_string(), ds, if is_today { W::Bold } else { W::Semibold }, c, Align::Center);
    }
    let _ = rows;
}

fn calendar(p: &mut Painter, w: &WidgetCfg, r: Rect, cx: &Ctx) {
    card(p, r, cx, None);
    let today = cx.now.date_naive();
    let wd = DIAS[today.weekday().num_days_from_monday() as usize].to_uppercase();
    let left_w = if w.tam == Size::Pequeno { r.w } else { r.w * 0.5 };
    let x = r.x + PAD;
    p.text(x, r.y + PAD + 12.0, &wd, 12.0, W::Semibold, cx.th.red, Align::Left);
    p.text_t(x - 2.0, r.y + 80.0, &today.day().to_string(), 50.0, W::Regular, cx.th.text, Align::Left, -1.0);
    match w.tam {
        Size::Pequeno => {
            event_rows(p, x, r.y + 92.0, left_w - 2.0 * PAD, r.h - 92.0 - 10.0, cx, today);
        }
        Size::Mediano => {
            event_rows(p, x, r.y + 92.0, left_w - 2.0 * PAD, r.h - 92.0 - 10.0, cx, today);
            month_grid(p, Rect::new(r.x + r.w * 0.5 + 2.0, r.y + 14.0, r.w * 0.5 - 16.0, r.h - 22.0), cx, today, false);
        }
        Size::Grande => {
            month_grid(p, Rect::new(r.x + r.w * 0.5 + 2.0, r.y + 14.0, r.w * 0.5 - 16.0, SMALL - 22.0), cx, today, false);
            event_rows(p, x, r.y + 92.0, left_w - 2.0 * PAD, 70.0, cx, today);
            let sy = r.y + SMALL + 4.0;
            p.line(r.x + PAD, sy, r.right() - PAD, sy, 1.0, cx.th.sep);
            p.text(x, sy + 26.0, "Próximos eventos", 13.0, W::Bold, cx.th.text, Align::Left);
            let mut yy = sy + 40.0;
            let mut n = 0;
            for e in cx.d.events.iter() {
                if yy + 34.0 > r.bottom() - 8.0 {
                    break;
                }
                p.rrect(Rect::new(x, yy + 2.0, 3.0, 28.0), 1.5, cx.th.red);
                p.text_fit(x + 10.0, yy + 13.0, &e.title, 13.0, W::Semibold, cx.th.text, Align::Left, r.w * 0.6);
                let when = match e.time {
                    Some(t) => format!("{} · {:02}:{:02}", day_label(e.date, today), t.hour(), t.minute()),
                    None => day_label(e.date, today),
                };
                p.text(x + 10.0, yy + 28.0, &when, 11.0, W::Medium, cx.th.text2, Align::Left);
                yy += 38.0;
                n += 1;
            }
            if n == 0 {
                p.text(x, yy + 14.0, "Nada en los próximos días", 12.0, W::Medium, cx.th.text2, Align::Left);
            }
        }
    }
}

// ---------------------------------------------------------------- weather
pub fn weather_place<'a>(w: &'a WidgetCfg, cfg: &'a Config) -> Option<&'a Place> {
    w.lugar.as_ref().or(cfg.ubicacion.as_ref())
}

fn wx_gradient(code: i32, day: bool) -> (Col, Col) {
    let (a, b) = match (wx_of(code, day), day) {
        (icons::Wx::Sun, _) | (icons::Wx::PartSun, _) => (0x2C7AD6, 0x6AAFEA),
        (icons::Wx::Moon, _) | (icons::Wx::PartMoon, _) => (0x0E1834, 0x2D416E),
        (icons::Wx::Cloud, true) => (0x587690, 0x8EA5BB),
        (icons::Wx::Cloud, false) => (0x252D3B, 0x465264),
        (icons::Wx::Fog, true) => (0x75838F, 0xA3AEB8),
        (icons::Wx::Fog, false) => (0x2C333C, 0x515A64),
        (icons::Wx::Snow, true) => (0x7B90A8, 0xB3C2D2),
        (icons::Wx::Snow, false) => (0x2E3A4C, 0x56657A),
        (icons::Wx::Thunder, _) => (0x343A4A, 0x5A5F72),
        (_, true) => (0x485A6F, 0x6F8196),
        (_, false) => (0x1D2531, 0x3A4656),
    };
    (rgb(a), rgb(b))
}

fn deg(t: f32) -> String {
    format!("{}°", t.round() as i32).replace('-', "−")
}

fn weather(p: &mut Painter, w: &WidgetCfg, r: Rect, cx: &Ctx) {
    let place = weather_place(w, cx.cfg);
    let wd = place.and_then(|pl| cx.d.weather.get(&pl.key()));
    let (code, day) = wd.map(|x| (x.code, x.is_day)).unwrap_or((2, (7..19).contains(&cx.now.hour())));
    card(p, r, cx, Some(wx_gradient(code, day)));
    let white = WHITE;
    let w70 = rgba(0xFFFFFF, 0.72);
    let x = r.x + PAD;
    let name = place.map(|p| p.nombre.clone()).unwrap_or_else(|| "Buscando ubicación…".into());
    let top_w = if w.tam == Size::Pequeno { r.w - 2.0 * PAD } else { r.w * 0.55 };
    p.text_fit(x, r.y + PAD + 14.0, &name, 15.0, W::Semibold, white, Align::Left, top_w);
    let Some(wd) = wd else {
        p.text(x, r.y + 80.0, "—", 44.0, W::Light, white, Align::Left);
        p.text(x, r.bottom() - 18.0, "Cargando…", 12.0, W::Semibold, w70, Align::Left);
        return;
    };
    p.text_t(x - 2.0, r.y + 80.0, &deg(wd.temp), 46.0, W::Light, white, Align::Left, -1.0);
    let hl = format!("Máx.: {} Mín.: {}", deg(wd.tmax), deg(wd.tmin));
    let cond = data::wmo(wd.code);
    if w.tam == Size::Pequeno {
        wx_icon(p, wx_of(wd.code, wd.is_day), x + 9.0, r.bottom() - 60.0, 18.0);
        p.text_fit(x, r.bottom() - 34.0, cond, 12.0, W::Semibold, white, Align::Left, r.w - 2.0 * PAD);
        p.text_fit(x, r.bottom() - 17.0, &hl, 12.0, W::Semibold, white, Align::Left, r.w - 2.0 * PAD);
        return;
    }
    let rx = r.right() - PAD;
    wx_icon(p, wx_of(wd.code, wd.is_day), rx - 12.0, r.y + PAD + 12.0, 22.0);
    p.text_fit(rx, r.y + 64.0, cond, 12.0, W::Semibold, white, Align::Right, r.w * 0.45);
    p.text(rx, r.y + 80.0, &hl, 12.0, W::Semibold, white, Align::Right);
    // hourly
    let n = 6usize;
    let cw = (r.w - 2.0 * PAD) / n as f32;
    let by = r.y + SMALL;
    for (i, h) in wd.hourly.iter().take(n).enumerate() {
        let ccx = x + cw * (i as f32 + 0.5);
        let label = if i == 0 { "Ahora".to_string() } else { format!("{}", h.0) };
        p.text(ccx, by - 58.0, &label, 11.0, W::Semibold, w70, Align::Center);
        wx_icon(p, wx_of(h.1, h.2), ccx, by - 38.0, 20.0);
        p.text(ccx + 2.0, by - 13.0, &deg(h.3), 13.0, W::Semibold, white, Align::Center);
    }
    if w.tam != Size::Grande {
        return;
    }
    let sy = r.y + SMALL + 4.0;
    p.line(r.x + PAD, sy, r.right() - PAD, sy, 1.0, rgba(0xFFFFFF, 0.25));
    let days: Vec<_> = wd.daily.iter().take(5).collect();
    if days.is_empty() {
        return;
    }
    let lo = days.iter().map(|d| d.2).fold(f32::MAX, f32::min);
    let hi = days.iter().map(|d| d.3).fold(f32::MIN, f32::max);
    let rh = (r.bottom() - sy - 10.0) / 5.0;
    for (i, d) in days.iter().enumerate() {
        let cy = sy + 6.0 + rh * (i as f32 + 0.5);
        let label = if i == 0 { "Hoy".to_string() } else { cap(DIAS_CORTOS[d.0 as usize]) };
        p.text(x, cy + 5.0, &label, 14.0, W::Semibold, white, Align::Left);
        wx_icon(p, wx_of(d.1, true), x + 90.0, cy, 20.0);
        let bx0 = x + 160.0;
        let bx1 = r.right() - PAD - 40.0;
        p.text(bx0 - 10.0, cy + 5.0, &deg(d.2), 14.0, W::Semibold, w70, Align::Right);
        p.text(r.right() - PAD, cy + 5.0, &deg(d.3), 14.0, W::Semibold, white, Align::Right);
        p.rrect(Rect::new(bx0, cy - 2.0, bx1 - bx0, 4.0), 2.0, if cx.glass { rgba(0xFFFFFF, 0.22) } else { rgba(0x000000, 0.18) });
        let span = (hi - lo).max(1.0);
        let a = bx0 + (d.2 - lo) / span * (bx1 - bx0);
        let b = bx0 + (d.3 - lo) / span * (bx1 - bx0);
        let tc = |t: f32| {
            if t < 5.0 {
                rgb(0x5AC8FA)
            } else if t < 15.0 {
                rgb(0x9BD84B)
            } else if t < 25.0 {
                rgb(0xFFCC00)
            } else {
                rgb(0xFF9500)
            }
        };
        p.rrect_h(Rect::new(a, cy - 2.0, (b - a).max(4.0), 4.0), 2.0, tc(d.2), tc(d.3));
    }
}

// ---------------------------------------------------------------- rings (monitor & batteries)
fn ring(p: &mut Painter, x: f32, y: f32, rad: f32, th: f32, v: f32, c: Col, cx: &Ctx) {
    p.arc(x, y, rad, th, 0.0, TAU, alpha(c, if cx.th.dark { 0.22 } else { 0.18 }));
    if v > 0.004 {
        p.arc(x, y, rad, th, 0.0, (v.clamp(0.0, 1.0) * TAU).max(0.01), c);
    }
}

fn hostname() -> String {
    #[cfg(windows)]
    return std::env::var("COMPUTERNAME").unwrap_or_default();
    #[cfg(not(windows))]
    std::fs::read_to_string("/etc/hostname").map(|s| s.trim().to_string()).unwrap_or_default()
}

/// "16 GB", "1,8 TB"
fn size_txt(gb: f32) -> String {
    if gb >= 1000.0 { format!("{:.1} TB", gb / 1024.0).replace('.', ",") } else { format!("{} GB", gb.round()) }
}

/// One ring of the monitor.
struct Gauge {
    label: String,
    val: Option<f32>,
    txt: String,
    sub: String,
    /// the same for a narrow column
    short: String,
    col: Col,
}

/// Centre x of ring `i` of `n`, `per` in each row; a last row that is not full goes centred.
fn ring_x(i: usize, n: usize, per: usize, x: f32, w: f32) -> f32 {
    let row = (n - i / per * per).min(per);
    let cw = w / per as f32;
    x + (w - cw * row as f32) / 2.0 + cw * ((i % per) as f32 + 0.5)
}

/// The parts of this computer, whatever they are: CPU, every GPU, RAM and the drives together.
fn gauges(s: &data::Sys, cx: &Ctx) -> Vec<Gauge> {
    let pct = |v: Option<f32>| v.map(|v| format!("{}%", (v * 100.0).round())).unwrap_or_else(|| "—".into());
    let deg = |t: Option<f32>| t.map(|t| format!("{}°", t.round())).unwrap_or_default();
    let cpu = if s.temp.is_some() { deg(s.temp) } else if s.threads > 0 { format!("{} hilos", s.threads) } else { String::new() };
    let mut v = vec![Gauge {
        label: "CPU".into(),
        val: Some(s.cpu),
        txt: pct(Some(s.cpu)),
        short: cpu.clone(),
        sub: cpu,
        col: cx.th.green,
    }];
    let many = s.gpus.len() > 1;
    for (i, g) in s.gpus.iter().enumerate() {
        // with several, the memory tells which is which (integrated ones have none to speak of)
        let mem = if many && g.vram_total >= 1.0 { size_txt(g.vram_total) } else { String::new() };
        v.push(Gauge {
            label: if many { format!("GPU {}", i + 1) } else { "GPU".into() },
            val: g.load,
            txt: pct(g.load),
            sub: format!("{mem} {}", deg(g.temp)).trim().to_string(),
            short: if g.temp.is_some() { deg(g.temp) } else { mem },
            col: cx.th.blue,
        });
    }
    v.push(Gauge {
        label: "RAM".into(),
        val: Some(s.ram),
        txt: format!("{:.1}", s.ram_used).replace('.', ","),
        sub: format!("de {}", size_txt(s.ram_total)),
        short: size_txt(s.ram_total),
        col: cx.th.purple,
    });
    let (used, total) = s.disks.iter().fold((0.0, 0.0), |a, d| (a.0 + d.used, a.1 + d.total));
    if total > 0.0 {
        let val = Some(used / total);
        v.push(Gauge { label: if s.disks.len() > 1 { "DISCOS".into() } else { "DISCO".into() }, val, txt: pct(val), sub: format!("de {}", size_txt(total)), short: size_txt(total), col: cx.th.orange });
    }
    v
}

fn monitor(p: &mut Painter, w: &WidgetCfg, r: Rect, cx: &Ctx) {
    card(p, r, cx, None);
    let s = &cx.d.sys;
    let mut items = gauges(s, cx);
    if w.tam == Size::Pequeno {
        // 2×2 while it fits, then up to 3×3: the drives leave first, the GPUs come before them
        items.truncate(9);
        let n = items.len();
        let per = if n <= 4 { 2 } else { 3 };
        let rows = n.div_ceil(per);
        // (first row, row height, radius, text, label, from the ring to its label)
        let (y0, dy, rad, f, lf, ly) = match (per, rows) {
            (2, 1) => (78.0, 0.0, 25.0, 12.5, 10.0, 14.0),
            (2, _) => (43.0, 73.0, 25.0, 12.5, 10.0, 13.0),
            (_, 2) => (48.0, 71.0, 20.5, 10.5, 9.5, 14.0),
            _ => (28.0, 50.0, 16.0, 9.0, 8.5, 12.0),
        };
        let inset = if per == 2 { 7.0 } else { 9.0 };
        for (i, it) in items.iter().enumerate() {
            let x = ring_x(i, n, per, r.x + inset, r.w - 2.0 * inset);
            let y = r.y + y0 + dy * (i / per) as f32;
            ring(p, x, y, rad, rad * 0.26, it.val.unwrap_or(0.0), it.col, cx);
            p.text(x, y + f * 0.36, &it.txt, f, W::Semibold, cx.th.text, Align::Center);
            p.text(x, y + rad + ly, &it.label, lf, W::Semibold, cx.th.text2, Align::Center);
        }
        return;
    }
    p.text(r.x + PAD, r.y + PAD + 13.0, "Monitor del sistema", 13.0, W::Semibold, cx.th.text, Align::Left);
    p.text_fit(r.right() - PAD, r.y + PAD + 13.0, &hostname(), 12.0, W::Medium, cx.th.text2, Align::Right, 120.0);
    // one row of rings up to seven, two rows beyond that
    items.truncate(14);
    let rows = if items.len() > 7 { 2 } else { 1 };
    let per = items.len().div_ceil(rows);
    let cw = (r.w - 2.0 * PAD) / per as f32;
    let rad = if rows == 2 { 18.0 } else { (cw * 0.5 - 5.0).min(30.0) };
    for (i, it) in items.iter().enumerate() {
        let x = ring_x(i, items.len(), per, r.x + PAD, r.w - 2.0 * PAD);
        let y = r.y + if rows == 2 { 60.0 + 62.0 * (i / per) as f32 } else { 84.0 };
        ring(p, x, y, rad, rad * 0.26, it.val.unwrap_or(0.0), it.col, cx);
        let f = (rad * 0.5).max(9.0);
        p.text(x, y + f * 0.36, &it.txt, f, W::Semibold, cx.th.text, Align::Center);
        if rows == 2 {
            p.text(x, y + rad + 13.0, &it.label, 9.0, W::Semibold, cx.th.text2, Align::Center);
        } else {
            let ly = r.y + 84.0 + 30.0 + 19.0;
            p.text(x, ly, &it.label, 11.0, W::Semibold, cx.th.text, Align::Center);
            p.text_fit(x, ly + 14.0, if cw < 60.0 { &it.short } else { &it.sub }, 10.0, W::Medium, cx.th.text2, Align::Center, cw - 2.0);
        }
    }
    if w.tam != Size::Grande {
        return;
    }
    // the parts by name, and what is left over for the CPU history
    let mut parts: Vec<(String, String, f32, Col)> = Vec::new();
    for (i, g) in s.gpus.iter().enumerate() {
        let name = if s.gpus.len() > 1 { format!("GPU {} · {}", i + 1, g.name) } else { g.name.clone() };
        let (frac, mem) = if g.vram_total >= 1.0 {
            (g.vram_used / g.vram_total, format!("{:.1} de {}", g.vram_used, size_txt(g.vram_total)).replace('.', ","))
        } else {
            (g.load.unwrap_or(0.0), "integrada".into())
        };
        parts.push((name, mem, frac, cx.th.blue));
    }
    for d in &s.disks {
        parts.push((d.name.clone(), format!("{} libres de {}", size_txt(d.total - d.used), size_txt(d.total)), d.used / d.total, cx.th.orange));
    }
    let (top, bottom, lh) = (r.y + SMALL + 8.0, r.bottom() - 12.0, 25.0);
    let fit = ((bottom - top) / lh) as usize;
    let extra = parts.len().saturating_sub(fit);
    let shown = if extra > 0 { fit - 1 } else { parts.len() };
    let lines = (shown + (extra > 0) as usize) as f32;
    let hist_h = bottom - lh * lines - top - 26.0;
    // no room for the history: the list takes the whole space
    let lh = if hist_h > 24.0 { lh } else { ((bottom - top) / lines).min(36.0) };
    let mut y = bottom - lh * lines + (lh - 25.0) * 0.5;
    if hist_h > 24.0 {
        let g = Rect::new(r.x + PAD, top + 16.0, r.w - 2.0 * PAD, hist_h);
        let name = if s.cpu_name.is_empty() { "CPU".to_string() } else { s.cpu_name.clone() };
        p.text(g.x, g.y - 7.0, &name, 11.0, W::Semibold, cx.th.text, Align::Left);
        p.text(g.right(), g.y - 7.0, "últimos 2 minutos", 10.5, W::Medium, cx.th.text2, Align::Right);
        p.rrect(g, 9.0, cx.th.fill);
        let n = 60usize;
        let bw = g.w / n as f32;
        for (k, v) in cx.d.cpu_hist.iter().rev().take(n).enumerate() {
            let bh = (v * (g.h - 8.0)).max(1.5);
            p.rrect(Rect::new(g.right() - bw * (k as f32 + 1.0) + 1.0, g.bottom() - 4.0 - bh, bw - 2.0, bh), 1.5, cx.th.green);
        }
    }
    for (name, val, frac, col) in parts.iter().take(shown) {
        let vw = p.text(r.right() - PAD, y + 12.0, val, 10.5, W::Medium, cx.th.text2, Align::Right);
        p.text_fit(r.x + PAD, y + 12.0, name, 11.0, W::Semibold, cx.th.text, Align::Left, r.w - 2.0 * PAD - vw - 8.0);
        ai_bar(p, Rect::new(r.x + PAD, y + 16.0, r.w - 2.0 * PAD, 4.0), Some(*frac), if *frac > 0.95 { cx.th.red } else { *col }, cx);
        y += lh;
    }
    if extra > 0 {
        p.text(r.x + PAD, y + 13.0, &format!("y {} más", parts.len() - shown), 10.5, W::Medium, cx.th.text2, Align::Left);
    }
}

fn batteries(p: &mut Painter, w: &WidgetCfg, r: Rect, cx: &Ctx) {
    card(p, r, cx, None);
    let list = &cx.d.batts;
    let col_for = |b: &data::Batt| if b.level < 0.2 { cx.th.red } else { cx.th.green };
    if list.is_empty() {
        let (x, y) = (r.cx(), r.y + if w.tam == Size::Pequeno { 70.0 } else { 72.0 });
        ring(p, x, y, 30.0, 7.0, 0.0, cx.th.text3, cx);
        icons::device(p, data::BattKind::System, x, y, 24.0, cx.th.text3);
        p.text(x, y + 60.0, "Sin dispositivos", 12.0, W::Semibold, cx.th.text2, Align::Center);
        return;
    }
    let max = if w.tam == Size::Pequeno { 4 } else { 4 };
    let n = list.len().min(max);
    for (i, b) in list.iter().take(n).enumerate() {
        let (x, y, rad, th) = if w.tam == Size::Pequeno {
            if n == 1 {
                (r.cx(), r.cy() - 8.0, 40.0, 9.0)
            } else {
                (r.x + r.w * if i % 2 == 0 { 0.28 } else { 0.72 }, r.y + if i < 2 { 52.0 } else { 122.0 }, 25.0, 6.5)
            }
        } else {
            let cw = (r.w - 2.0 * PAD) / 4.0;
            (r.x + PAD + cw * (i as f32 + 0.5), r.y + 70.0, 31.0, 8.0)
        };
        ring(p, x, y, rad, th, b.level, col_for(b), cx);
        icons::device(p, b.kind, x, y, rad * 0.8, cx.th.text);
        if b.charging {
            icons::bolt(p, x + rad * 0.72, y - rad * 0.72, rad * 0.4, cx.th.text);
        }
        let label = format!("{}%", (b.level * 100.0).round());
        if w.tam == Size::Pequeno {
            p.text(x, y + rad + 16.0, &label, 12.0, W::Semibold, cx.th.text, Align::Center);
        } else {
            p.text(x, y + rad + 20.0, &label, 15.0, W::Semibold, cx.th.text, Align::Center);
            p.text_fit(x, y + rad + 38.0, &b.name, 11.0, W::Medium, cx.th.text2, Align::Center, 80.0);
        }
    }
}

// ---------------------------------------------------------------- notes
fn notes(p: &mut Painter, w: &WidgetCfg, r: Rect, cx: &Ctx) {
    card(p, r, cx, None);
    let yellow = if cx.th.dark { rgb(0xFFD60A) } else { rgb(0xE6A700) };
    let x = r.x + PAD;
    // header icon
    let ir = Rect::new(x, r.y + PAD - 1.0, 16.0, 16.0);
    p.rrect_v(ir, 4.0, rgb(0xFFE16A), rgb(0xFFC800));
    let ic = if cx.glass { CUT } else { WHITE };
    p.rrect(Rect::new(ir.x + 3.0, ir.y + 6.0, 10.0, 1.4), 0.7, ic);
    p.rrect(Rect::new(ir.x + 3.0, ir.y + 9.5, 10.0, 1.4), 0.7, ic);
    p.text(x + 22.0, r.y + PAD + 12.0, "Notas", 13.0, W::Semibold, yellow, Align::Left);
    let notes = &cx.d.notes;
    let tw = r.w - 2.0 * PAD;
    if notes.is_empty() {
        p.text(x, r.y + 64.0, "Sin notas", 14.0, W::Bold, cx.th.text2, Align::Left);
        return;
    }
    let mut y = r.y + PAD + 40.0;
    let body_lines = match w.tam {
        Size::Pequeno => 5,
        Size::Mediano => 5,
        Size::Grande => 6,
    };
    let count = if w.tam == Size::Grande { notes.len() } else { 1 };
    for (i, n) in notes.iter().take(count).enumerate() {
        if y + 20.0 > r.bottom() - 8.0 {
            break;
        }
        if i > 0 {
            p.line(x, y - 14.0, r.right() - PAD, y - 14.0, 1.0, cx.th.sep);
            y += 4.0;
        }
        p.text_fit(x, y, &n.title, 14.0, W::Bold, cx.th.text, Align::Left, tw);
        y += 20.0;
        let avail = ((r.bottom() - 12.0 - y) / 16.0).floor().max(0.0) as usize;
        let lines = cx.th_wrap(p, &n.body, tw, body_lines.min(avail));
        for l in lines {
            p.text(x, y, &l, 12.0, W::Regular, cx.th.text2, Align::Left);
            y += 16.0;
        }
        y += 22.0;
    }
}

impl<'a> Ctx<'a> {
    fn th_wrap(&self, p: &Painter, s: &str, w: f32, n: usize) -> Vec<String> {
        if n == 0 {
            return Vec::new();
        }
        p.text.wrap(s, 12.0, W::Regular, w, n)
    }
}

// ---------------------------------------------------------------- reminders
fn reminder_rows(w: &WidgetCfg, r: Rect, cx: &Ctx) -> Vec<(Rect, usize)> {
    let max = match w.tam {
        Size::Pequeno | Size::Mediano => 4,
        Size::Grande => 11,
    };
    let mut out = Vec::new();
    let mut y = r.y + 52.0;
    for it in cx.d.reminders.iter().filter(|x| !x.done).take(max) {
        out.push((Rect::new(r.x + 8.0, y - 4.0, 30.0, 28.0), it.line));
        y += 28.0;
    }
    out
}

fn reminders(p: &mut Painter, w: &WidgetCfg, r: Rect, cx: &Ctx) {
    card(p, r, cx, None);
    let blue = cx.th.blue;
    let pending: Vec<_> = cx.d.reminders.iter().filter(|x| !x.done).collect();
    p.text(r.x + PAD, r.y + PAD + 13.0, "Recordatorios", 13.0, W::Semibold, blue, Align::Left);
    p.text(r.right() - PAD, r.y + PAD + 18.0, &pending.len().to_string(), 24.0, W::Bold, blue, Align::Right);
    if pending.is_empty() {
        p.text(r.cx(), r.cy() + 14.0, "Todo hecho", 13.0, W::Semibold, cx.th.text2, Align::Center);
        return;
    }
    let rows = reminder_rows(w, r, cx);
    for ((rr, _), it) in rows.iter().zip(pending.iter()) {
        let cy = rr.y + 14.0;
        p.circle_stroke(r.x + PAD + 7.0, cy, 7.5, 1.5, cx.th.text3);
        p.text_fit(r.x + PAD + 24.0, cy + 4.5, &it.text, 13.0, W::Regular, cx.th.text, Align::Left, r.w - 2.0 * PAD - 26.0);
        if rr.y + 28.0 < r.bottom() - 6.0 {
            p.line(r.x + PAD + 24.0, rr.y + 28.0, r.right() - PAD, rr.y + 28.0, 0.75, cx.th.sep);
        }
    }
    let more = pending.len().saturating_sub(rows.len());
    if more > 0 && w.tam == Size::Grande {
        p.text(r.x + PAD + 24.0, r.bottom() - 14.0, &format!("{more} más"), 12.0, W::Medium, cx.th.text2, Align::Left);
    }
}

// ---------------------------------------------------------------- music
fn music(p: &mut Painter, w: &WidgetCfg, r: Rect, cx: &Ctx) {
    let bg = match cx.d.art_color {
        Some(c) if cx.d.music.is_some() => (mix(c, BLACK, 0.3), mix(c, BLACK, 0.62)),
        _ => (rgb(0xFA4D62), rgb(0xD62A45)),
    };
    card(p, r, cx, Some(bg));
    let white = WHITE;
    let w70 = rgba(0xFFFFFF, 0.72);
    let Some(m) = &cx.d.music else {
        icons::note(p, r.x + PAD + 14.0, r.y + PAD + 14.0, 28.0, white);
        p.text(r.x + PAD, r.bottom() - 36.0, "Nada en", 15.0, W::Semibold, white, Align::Left);
        p.text(r.x + PAD, r.bottom() - 17.0, "reproducción", 15.0, W::Semibold, white, Align::Left);
        return;
    };
    let has_art = cx.imgs.contains_key(&data::IMG_ART) && cx.d.art_color.is_some();
    let art = |p: &mut Painter, ar: Rect, rad: f32| {
        p.shadow(Rect::new(ar.x, ar.y + 2.0, ar.w, ar.h), rad, 6.0, rgba(0, 0.3));
        if has_art {
            p.image(data::IMG_ART, ar, rad, [0.0, 0.0, 1.0, 1.0], 1.0);
        } else {
            p.rrect(ar, rad, rgba(0xFFFFFF, 0.22));
            icons::note(p, ar.cx(), ar.cy(), ar.w * 0.45, white);
        }
    };
    if w.tam == Size::Pequeno {
        art(p, Rect::new(r.x + PAD, r.y + PAD, 72.0, 72.0), 10.0);
        if m.playing {
            icons::pause(p, r.right() - PAD - 10.0, r.y + PAD + 12.0, 16.0, white);
        } else {
            icons::play(p, r.right() - PAD - 10.0, r.y + PAD + 12.0, 16.0, white);
        }
        p.text_fit(r.x + PAD, r.bottom() - 35.0, &m.title, 13.0, W::Semibold, white, Align::Left, r.w - 2.0 * PAD);
        p.text_fit(r.x + PAD, r.bottom() - 17.0, &m.artist, 12.0, W::Medium, w70, Align::Left, r.w - 2.0 * PAD);
        return;
    }
    art(p, Rect::new(r.x + PAD, r.y + PAD, 138.0, 138.0), 12.0);
    let x0 = r.x + 170.0;
    let cw = r.right() - PAD - x0;
    p.text_fit(x0, r.y + 32.0, &m.player.to_uppercase(), 10.5, W::Semibold, rgba(0xFFFFFF, 0.55), Align::Left, cw);
    p.text_fit(x0, r.y + 56.0, &m.title, 15.0, W::Semibold, white, Align::Left, cw);
    p.text_fit(x0, r.y + 76.0, &m.artist, 13.0, W::Medium, w70, Align::Left, cw);
    let py = r.y + 96.0;
    p.rrect(Rect::new(x0, py, cw, 4.0), 2.0, rgba(0xFFFFFF, 0.25));
    if m.length > 0.0 {
        let f = (m.position / m.length).clamp(0.0, 1.0) as f32;
        p.rrect(Rect::new(x0, py, (cw * f).max(4.0), 4.0), 2.0, white);
    }
    let cy = r.y + 134.0;
    icons::skip(p, x0 + cw * 0.17, cy, 20.0, white, false);
    if m.playing {
        icons::pause(p, x0 + cw * 0.5, cy, 22.0, white);
    } else {
        icons::play(p, x0 + cw * 0.5 + 2.0, cy, 22.0, white);
    }
    icons::skip(p, x0 + cw * 0.83, cy, 20.0, white, true);
}

// ---------------------------------------------------------------- photos
fn photos(p: &mut Painter, w: &WidgetCfg, r: Rect, cx: &Ctx) {
    let id = data::img_photo(w.id);
    let info = cx.d.photo_info.get(&w.id);
    if cx.imgs.contains_key(&id) && info.map(|s| !s.is_empty()).unwrap_or(false) {
        let rad = if cx.glass { GLASS_RADIUS - 3.0 } else { RADIUS };
        p.shadow(Rect::new(r.x, r.y + 3.0, r.w, r.h), rad, 10.0, alpha(cx.th.shadow, 0.9));
        p.image(id, r, rad, [0.0, 0.0, 1.0, 1.0], 1.0);
        if cx.glass {
            p.glass(r, &Glass { radius: GLASS_RADIUS, back: None, blur: 0.0, tint: rgba(0, 0.0), dark: 0.0 });
        }
        p.push_clip(r, rad);
        let gh = 70.0;
        p.rrect_v(Rect::new(r.x, r.bottom() - gh, r.w, gh), 0.0, rgba(0, 0.0), rgba(0, 0.45));
        p.pop_clip();
        let (t1, t2) = info.unwrap().split_once('\n').unwrap_or(("Recuerdos", info.unwrap()));
        p.text_fit(r.x + PAD, r.bottom() - 32.0, t1, 11.0, W::Semibold, rgba(0xFFFFFF, 0.8), Align::Left, r.w - 2.0 * PAD);
        p.text_fit(r.x + PAD, r.bottom() - 15.0, t2, 13.0, W::Semibold, WHITE, Align::Left, r.w - 2.0 * PAD);
    } else {
        card(p, r, cx, Some((rgb(0xFF9F6E), rgb(0xC86DD7))));
        icons::kind_icon(p, Kind::Fotos, Rect::new(r.x + PAD, r.y + PAD, 30.0, 30.0));
        let msg = if info.is_some() { "No hay fotos en tu carpeta de imágenes" } else { "Cargando fotos…" };
        let lines = p.text.wrap(msg, 13.0, W::Semibold, r.w - 2.0 * PAD, 3);
        let mut y = r.bottom() - 16.0 - 17.0 * (lines.len() as f32 - 1.0);
        for l in lines {
            p.text(r.x + PAD, y, &l, 13.0, W::Semibold, WHITE, Align::Left);
            y += 17.0;
        }
    }
}

// ---------------------------------------------------------------- AI limits
fn ai_color(id: &str, cx: &Ctx) -> Col {
    match id {
        "claude" => rgb(0xD97757),
        "codex" => {
            if cx.th.dark || cx.glass {
                rgb(0xE5E5EA)
            } else {
                rgb(0x1C1C1E)
            }
        }
        "antigravity" => rgb(0x4285F4),
        _ => rgb(0x8E8E93),
    }
}

/// Small app badge with a generic symbol: asterisk (Claude), prompt (Codex), chevron (Antigravity).
fn ai_badge(p: &mut Painter, id: &str, x: f32, y: f32, s: f32, cx: &Ctx) {
    let r = Rect::new(x, y, s, s);
    // the real app icon when it could be loaded (from the installed app or its website)
    if let Some(img) = crate::ai::icon_id(id, cx.th.dark).filter(|i| cx.imgs.contains_key(i)) {
        p.image(img, r, s * 0.24, [0.0, 0.0, 1.0, 1.0], 1.0);
        p.stroke(r, s * 0.24, 0.6, alpha(cx.th.text, 0.1));
        return;
    }
    let (cxx, cyy) = (r.cx(), r.cy());
    match id {
        "claude" => {
            p.rrect(r, s * 0.26, rgb(0xD97757));
            for i in 0..4 {
                let a = i as f32 * std::f32::consts::PI / 4.0;
                let (dx, dy) = (a.cos() * s * 0.3, a.sin() * s * 0.3);
                p.line(cxx - dx, cyy - dy, cxx + dx, cyy + dy, s * 0.1, WHITE);
            }
        }
        "codex" => {
            let bg = if cx.th.dark { rgb(0xF2F2F7) } else { rgb(0x1C1C1E) };
            let fg = if cx.th.dark { rgb(0x1C1C1E) } else { WHITE };
            p.rrect(r, s * 0.26, bg);
            p.line(x + s * 0.24, y + s * 0.32, x + s * 0.42, y + s * 0.5, s * 0.09, fg);
            p.line(x + s * 0.42, y + s * 0.5, x + s * 0.24, y + s * 0.68, s * 0.09, fg);
            p.line(x + s * 0.52, y + s * 0.7, x + s * 0.76, y + s * 0.7, s * 0.09, fg);
        }
        "antigravity" => {
            p.rrect_v(r, s * 0.26, rgb(0x5B9BFF), rgb(0x2F6FE0));
            p.line(x + s * 0.26, y + s * 0.66, x + s * 0.5, y + s * 0.3, s * 0.1, WHITE);
            p.line(x + s * 0.5, y + s * 0.3, x + s * 0.74, y + s * 0.66, s * 0.1, WHITE);
        }
        // any other provider of T3 Code: its initial
        _ => {
            p.rrect(r, s * 0.26, rgb(0x636366));
            let l: String = id.chars().take(1).flat_map(|c| c.to_uppercase()).collect();
            p.text(cxx, cyy + s * 0.2, &l, s * 0.56, W::Semibold, WHITE, Align::Center);
        }
    }
}

fn ai_bar_col(app: &str, left: f32, cx: &Ctx) -> Col {
    if left < 0.1 {
        cx.th.red
    } else if left < 0.25 {
        cx.th.orange
    } else {
        ai_color(app, cx)
    }
}

fn ai_bar(p: &mut Painter, r: Rect, left: Option<f32>, col: Col, cx: &Ctx) {
    p.rrect(r, r.h * 0.5, alpha(cx.th.text, if cx.th.dark { 0.16 } else { 0.1 }));
    if let Some(v) = left {
        if v > 0.003 {
            p.rrect(Rect::new(r.x, r.y, (r.w * v).max(r.h), r.h), r.h * 0.5, col);
        }
    }
}

fn pct_txt(left: Option<f32>) -> String {
    left.map(|v| format!("{}%", (v * 100.0).round())).unwrap_or_else(|| "—".into())
}

fn reset_txt(w: Option<&crate::ai::AiWin>, now: i64) -> String {
    match w.and_then(|w| w.reset_in(now).map(|s| (s, w.approx))) {
        Some((s, approx)) => format!("{}{}", if approx { "≤ " } else { "" }, crate::ai::fmt_in(s)),
        None => String::new(),
    }
}

fn ai(p: &mut Painter, w: &WidgetCfg, r: Rect, cx: &Ctx) {
    card(p, r, cx, None);
    let now = cx.now.timestamp();
    let apps: Vec<crate::ai::AiApp> = if cx.d.ai.is_empty() {
        crate::ai::APPS.iter().map(|(id, n)| crate::ai::AiApp { id: id.to_string(), name: n.to_string(), ..Default::default() }).collect()
    } else {
        cx.d.ai.clone()
    };
    let left = |a: &crate::ai::AiApp, five: bool| -> Option<f32> {
        if a.updated == 0 {
            return None;
        }
        let w = if five { a.five.as_ref() } else { a.week.as_ref() };
        w.map(|w| w.left(now))
    };
    let title_col = rgb(0xBF5AF2);
    // percentage, time to the reset and bar of one limit
    let cell = |p: &mut Painter, a: &crate::ai::AiApp, win: Option<&crate::ai::AiWin>, x: f32, y: f32, bw: f32, tight: bool| {
        let v = win.filter(|_| a.updated > 0).map(|w| w.left(now));
        let ty = if tight { 11.0 } else { 13.0 };
        p.text(x, y + ty, &pct_txt(v), if tight { 12.0 } else { 13.0 }, W::Semibold, if a.found { cx.th.text } else { cx.th.text3 }, Align::Left);
        p.text_fit(x + bw, y + ty, &reset_txt(win, now), 10.0, W::Medium, cx.th.text2, Align::Right, bw - 40.0);
        let bar = if tight { Rect::new(x, y + 16.0, bw, 5.0) } else { Rect::new(x, y + 20.0, bw, 6.0) };
        ai_bar(p, bar, v, ai_bar_col(&a.id, v.unwrap_or(1.0), cx), cx);
    };
    match w.tam {
        // more than three accounts (T3 Code): a 2×2 grid
        Size::Pequeno if apps.len() > 3 => {
            p.text(r.x + PAD, r.y + PAD + 10.0, "Límites de IA", 12.0, W::Semibold, title_col, Align::Left);
            for (i, a) in apps.iter().enumerate().take(4) {
                let x = r.x + r.w * if i % 2 == 0 { 0.28 } else { 0.72 };
                let y = r.y + 54.0 + (i / 2) as f32 * 61.0;
                let (f, wk) = (left(a, true), left(a, false));
                ring(p, x, y, 18.0, 4.5, f.unwrap_or(0.0), ai_bar_col(&a.id, f.unwrap_or(1.0), cx), cx);
                ring(p, x, y, 11.5, 3.0, wk.unwrap_or(0.0), alpha(ai_color(&a.id, cx), 0.55), cx);
                ai_badge(p, &a.id, x - 7.0, y - 7.0, 14.0, cx);
                let wtxt = wk.map(|v| format!(" · 7d {}", (v * 100.0).round())).unwrap_or_default();
                p.text_fit(x, y + 32.0, &format!("{}{wtxt}", pct_txt(f)), 10.5, W::Semibold, cx.th.text, Align::Center, r.w * 0.46);
            }
        }
        Size::Mediano if apps.len() > 3 => {
            let (c1, c2, bw) = (r.x + 136.0, r.x + 250.0, 98.0);
            p.text(r.x + PAD, r.y + PAD + 10.0, "Límites de IA", 13.0, W::Semibold, title_col, Align::Left);
            p.text(c1, r.y + PAD + 10.0, "5 horas", 11.0, W::Semibold, cx.th.text2, Align::Left);
            p.text(c2, r.y + PAD + 10.0, "Semana", 11.0, W::Semibold, cx.th.text2, Align::Left);
            let lh = (r.h - 40.0 - 8.0) / 4.0;
            for (i, a) in apps.iter().enumerate().take(4) {
                let y0 = r.y + 40.0 + i as f32 * lh;
                ai_badge(p, &a.id, r.x + PAD, y0 + 1.0, 20.0, cx);
                p.text_fit(r.x + PAD + 27.0, y0 + 15.0, &a.name, 12.0, W::Semibold, cx.th.text, Align::Left, 90.0);
                cell(p, a, a.five.as_ref(), c1, y0, bw, true);
                cell(p, a, a.week.as_ref(), c2, y0, bw, true);
            }
        }
        // one line per quota
        Size::Grande if apps.len() > 3 || apps.iter().any(|a| !a.groups.is_empty()) => {
            let (c1, c2, bw) = (r.x + 136.0, r.x + 250.0, 98.0);
            p.text(r.x + PAD, r.y + PAD + 12.0, "Límites de IA", 13.0, W::Semibold, title_col, Align::Left);
            p.text(c1, r.y + PAD + 12.0, "5 horas", 11.0, W::Semibold, cx.th.text2, Align::Left);
            p.text(c2, r.y + PAD + 12.0, "Semana", 11.0, W::Semibold, cx.th.text2, Align::Left);
            let n: usize = apps.iter().map(|a| a.groups.len().max(1)).sum();
            let lh = ((r.h - 46.0 - 8.0) / n as f32).clamp(36.0, 58.0);
            let mut y = r.y + 46.0;
            for (i, a) in apps.iter().enumerate() {
                let lines = a.groups.len().max(1);
                if y + lines as f32 * lh > r.bottom() - 2.0 {
                    break;
                }
                if i > 0 {
                    p.rrect(Rect::new(r.x + PAD, y - 1.0, r.w - 2.0 * PAD, 1.0), 0.5, cx.th.sep);
                }
                // the contents of a line are 30 high
                let dy = (lh - 30.0) * 0.5;
                let tx = r.x + PAD + 32.0;
                let age = crate::ai::fmt_age(now - a.updated);
                ai_badge(p, &a.id, r.x + PAD, y + dy + 3.0, 24.0, cx);
                p.text_fit(tx, y + dy + 13.0, &a.name, 13.0, W::Semibold, if a.found { cx.th.text } else { cx.th.text3 }, Align::Left, 84.0);
                let sub = if a.updated == 0 {
                    "Sin datos".to_string()
                } else if let Some(g) = a.groups.first() {
                    g.label.clone()
                } else if a.plan.is_empty() {
                    age.clone()
                } else {
                    format!("{} · {age}", a.plan)
                };
                p.text_fit(tx, y + dy + 27.0, &sub, 10.0, W::Medium, cx.th.text2, Align::Left, 86.0);
                if a.groups.is_empty() {
                    cell(p, a, a.five.as_ref(), c1, y + dy + 1.0, bw, false);
                    cell(p, a, a.week.as_ref(), c2, y + dy + 1.0, bw, false);
                }
                for (k, g) in a.groups.iter().enumerate() {
                    let yy = y + dy + k as f32 * lh;
                    if k > 0 {
                        p.text_fit(tx, yy + 13.0, &g.label, 10.0, W::Medium, cx.th.text2, Align::Left, 86.0);
                        if k + 1 == a.groups.len() {
                            p.text_fit(tx, yy + 27.0, &age, 10.0, W::Medium, cx.th.text2, Align::Left, 86.0);
                        }
                    }
                    cell(p, a, g.five.as_ref(), c1, yy + 1.0, bw, false);
                    cell(p, a, g.week.as_ref(), c2, yy + 1.0, bw, false);
                }
                y += lines as f32 * lh;
            }
        }
        Size::Pequeno => {
            p.text(r.x + PAD, r.y + PAD + 12.0, "Límites de IA", 13.0, W::Semibold, title_col, Align::Left);
            let cw = (r.w - 2.0 * PAD + 8.0) / 3.0;
            for (i, a) in apps.iter().enumerate().take(3) {
                let x = r.x + PAD - 4.0 + cw * (i as f32 + 0.5);
                let y = r.y + 76.0;
                let (f, wk) = (left(a, true), left(a, false));
                let col = ai_color(&a.id, cx);
                ring(p, x, y, 22.0, 5.5, f.unwrap_or(0.0), ai_bar_col(&a.id, f.unwrap_or(1.0), cx), cx);
                ring(p, x, y, 14.0, 4.0, wk.unwrap_or(0.0), alpha(col, 0.55), cx);
                ai_badge(p, &a.id, x - 9.0, y - 9.0, 18.0, cx);
                let name_col = if a.found { cx.th.text } else { cx.th.text3 };
                p.text_fit(x, y + 40.0, &a.name, 10.5, W::Semibold, name_col, Align::Center, cw - 2.0);
                p.text(x, y + 57.0, &pct_txt(f), 13.0, W::Semibold, if a.found { cx.th.text } else { cx.th.text3 }, Align::Center);
                let wtxt = match wk {
                    Some(v) => format!("7d {}%", (v * 100.0).round()),
                    None => if a.found { "7d —".into() } else { "no está".into() },
                };
                p.text_fit(x, y + 72.0, &wtxt, 10.0, W::Medium, cx.th.text2, Align::Center, cw - 2.0);
            }
        }
        Size::Mediano => {
            let (c1, c2, bw) = (r.x + 136.0, r.x + 250.0, 98.0);
            p.text(r.x + PAD, r.y + PAD + 12.0, "Límites de IA", 13.0, W::Semibold, title_col, Align::Left);
            p.text(c1, r.y + PAD + 12.0, "5 horas", 11.0, W::Semibold, cx.th.text2, Align::Left);
            p.text(c2, r.y + PAD + 12.0, "Semana", 11.0, W::Semibold, cx.th.text2, Align::Left);
            for (i, a) in apps.iter().enumerate().take(3) {
                let y0 = r.y + 44.0 + i as f32 * 39.0;
                ai_badge(p, &a.id, r.x + PAD, y0 + 4.0, 24.0, cx);
                let name_col = if a.found { cx.th.text } else { cx.th.text3 };
                p.text_fit(r.x + PAD + 32.0, y0 + 15.0, &a.name, 13.0, W::Semibold, name_col, Align::Left, 84.0);
                let sub = if !a.found {
                    "No detectado".to_string()
                } else if !a.note.is_empty() && a.updated == 0 {
                    "Sin datos".to_string()
                } else if a.plan.is_empty() {
                    crate::ai::fmt_age(now - a.updated)
                } else {
                    format!("{} · {}", a.plan, crate::ai::fmt_age(now - a.updated))
                };
                p.text_fit(r.x + PAD + 32.0, y0 + 29.0, &sub, 10.0, W::Medium, cx.th.text2, Align::Left, 86.0);
                for (k, cxl) in [(true, c1), (false, c2)] {
                    let v = left(a, k);
                    let win = if k { a.five.as_ref() } else { a.week.as_ref() };
                    p.text(cxl, y0 + 13.0, &pct_txt(v), 13.0, W::Semibold, if a.found { cx.th.text } else { cx.th.text3 }, Align::Left);
                    p.text_fit(cxl + bw, y0 + 13.0, &reset_txt(win, now), 10.0, W::Medium, cx.th.text2, Align::Right, bw - 40.0);
                    ai_bar(p, Rect::new(cxl, y0 + 20.0, bw, 6.0), v, ai_bar_col(&a.id, v.unwrap_or(1.0), cx), cx);
                }
            }
        }
        Size::Grande => {
            p.text(r.x + PAD, r.y + PAD + 12.0, "Límites de IA", 13.0, W::Semibold, title_col, Align::Left);
            let newest = apps.iter().map(|a| a.updated).max().unwrap_or(0);
            if newest > 0 {
                p.text(r.right() - PAD, r.y + PAD + 12.0, &format!("Actualizado {}", crate::ai::fmt_age(now - newest)), 11.0, W::Medium, cx.th.text2, Align::Right);
            }
            let colw = (r.w - 2.0 * PAD - 16.0) / 2.0;
            for (i, a) in apps.iter().enumerate().take(3) {
                let y0 = r.y + 42.0 + i as f32 * 104.0;
                if i > 0 {
                    p.rrect(Rect::new(r.x + PAD, y0 - 6.0, r.w - 2.0 * PAD, 1.0), 0.5, cx.th.sep);
                }
                ai_badge(p, &a.id, r.x + PAD, y0 + 2.0, 20.0, cx);
                let name_col = if a.found { cx.th.text } else { cx.th.text3 };
                let nw = p.text(r.x + PAD + 28.0, y0 + 17.0, &a.name, 14.0, W::Semibold, name_col, Align::Left);
                if !a.plan.is_empty() {
                    p.text(r.x + PAD + 34.0 + nw, y0 + 17.0, &a.plan, 11.0, W::Medium, cx.th.text2, Align::Left);
                }
                let note = if !a.found {
                    "No detectado en este equipo".to_string()
                } else if !a.note.is_empty() {
                    a.note.clone()
                } else {
                    crate::ai::fmt_age(now - a.updated)
                };
                let note_col = if a.found && !a.note.is_empty() { cx.th.orange } else { cx.th.text2 };
                p.text_fit(r.right() - PAD, y0 + 17.0, &note, 10.5, W::Medium, note_col, Align::Right, 170.0);
                for (k, label) in [(true, "Sesión de 5 horas"), (false, "Semana")] {
                    let x = r.x + PAD + if k { 0.0 } else { colw + 16.0 };
                    let v = left(a, k);
                    let win = if k { a.five.as_ref() } else { a.week.as_ref() };
                    p.text(x, y0 + 40.0, label, 11.0, W::Medium, cx.th.text2, Align::Left);
                    p.text(x, y0 + 64.0, &pct_txt(v), 21.0, W::Semibold, if a.found { cx.th.text } else { cx.th.text3 }, Align::Left);
                    let rt = reset_txt(win, now);
                    ai_bar(p, Rect::new(x, y0 + 72.0, colw, 7.0), v, ai_bar_col(&a.id, v.unwrap_or(1.0), cx), cx);
                    if !rt.is_empty() {
                        p.text_fit(x, y0 + 93.0, &format!("Se renueva en {rt}"), 10.5, W::Medium, cx.th.text2, Align::Left, colw);
                    }
                }
            }
        }
    }
}
