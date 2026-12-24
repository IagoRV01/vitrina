//! Background data sources: weather (Open-Meteo), system stats, batteries, MPRIS music,
//! photos, geocoding and the local text files.
use crate::config::{self, Place};
use crate::util::{log, Col};
use chrono::{Datelike, NaiveDate, NaiveDateTime, NaiveTime};
use crate::plat::Tx;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

pub const IMG_ART: u64 = 1;
/// The desktop wallpaper behind the widgets: what the glass refracts.
#[allow(dead_code)]
pub const IMG_WALL: u64 = 2;
/// Windows: the screen as it was when the overlay (menu, gallery) opened.
#[allow(dead_code)]
pub const IMG_SCREEN: u64 = 3;
/// AI app icons: IMG_AI + app index * 2 + (dark theme).
pub const IMG_AI: u64 = 20;
pub fn img_photo(widget: u64) -> u64 {
    1000 + widget
}

pub enum Msg {
    Weather(String, Weather),
    Sys(Sys),
    Batts(Vec<Batt>),
    Music(Option<Music>),
    Image { id: u64, w: u32, h: u32, rgba: Vec<u8> },
    ArtColor(Option<Col>),
    PhotoInfo(u64, String),
    Geo(u64, Vec<Place>),
    DefaultPlace(Place),
    Ai(Vec<crate::ai::AiApp>),
    Ipc(String),
}

#[derive(Clone, Debug, Default)]
pub struct Weather {
    pub temp: f32,
    pub code: i32,
    pub is_day: bool,
    pub tmax: f32,
    pub tmin: f32,
    /// (hour, code, is_day, temp)
    pub hourly: Vec<(u32, i32, bool, f32)>,
    /// (weekday 0=Mon, code, min, max)
    pub daily: Vec<(u32, i32, f32, f32)>,
}

#[derive(Clone, Debug, Default)]
pub struct Sys {
    pub cpu: f32,
    pub cpu_name: String,
    pub threads: usize,
    /// every GPU of the computer, the main one first
    pub gpus: Vec<Gpu>,
    pub ram: f32,
    pub ram_used: f32,
    pub ram_total: f32,
    /// of the CPU, °C
    pub temp: Option<f32>,
    pub disks: Vec<Disk>,
}

/// Memory in GB.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Gpu {
    pub name: String,
    /// 0..1; None = the driver does not tell
    pub load: Option<f32>,
    pub temp: Option<f32>,
    pub vram_used: f32,
    pub vram_total: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Disk {
    pub name: String,
    pub used: f32,
    pub total: f32,
}

/// Reads the whole computer every 2 seconds. Nothing is assumed: GPUs and drives are looked for
/// at start-up and again every 30 seconds.
pub fn sys_loop(tx: Tx) {
    use crate::{hw, sys};
    let mut prev = sys::cpu_times();
    let mut gpus = hw::Gpus::new();
    let mut disks = Vec::new();
    let cpu_name = short_name(&hw::cpu_name());
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0);
    let fake = std::env::var("VITRINA_HW").ok();
    let mut listed = String::new();
    for n in 0u64.. {
        std::thread::sleep(Duration::from_secs(2));
        let cur = sys::cpu_times();
        let cpu = match (prev, cur) {
            (Some((i0, t0)), Some((i1, t1))) if t1 > t0 => 1.0 - i1.saturating_sub(i0) as f32 / (t1 - t0) as f32,
            _ => 0.0,
        };
        prev = cur;
        if n % 15 == 0 {
            if n > 0 {
                gpus.rescan();
            }
            disks = hw::disks();
        }
        let (used, total) = sys::mem();
        let mut s = Sys {
            cpu: cpu.clamp(0.0, 1.0),
            cpu_name: cpu_name.clone(),
            threads,
            gpus: gpus.sample(),
            ram: if total > 0.0 { used / total } else { 0.0 },
            ram_used: used,
            ram_total: total,
            temp: sys::cpu_temp(),
            disks: disks.clone(),
        };
        let l = format!(
            "GPU: {} · discos: {}",
            s.gpus.iter().map(|g| format!("{} ({:.0} GB)", g.name, g.vram_total)).collect::<Vec<_>>().join(", "),
            s.disks.iter().map(|d| d.name.as_str()).collect::<Vec<_>>().join(", ")
        );
        if l != listed {
            log(&format!("equipo: {l}"));
            listed = l;
        }
        for g in &mut s.gpus {
            g.name = short_name(&g.name);
        }
        if let Some(f) = &fake {
            fake_hw(&mut s, f);
        }
        if tx.send(Msg::Sys(s)).is_err() {
            return;
        }
        if n % 5 == 0 {
            let _ = tx.send(Msg::Batts(sys::batteries()));
        }
    }
}

/// "NVIDIA GeForce RTX 5060 Ti" → "RTX 5060 Ti", "AMD Ryzen 7 5800X3D 8-Core Processor" → "Ryzen 7 5800X3D".
pub fn short_name(s: &str) -> String {
    let mut s = s.replace("(R)", "").replace("(TM)", "").replace("(tm)", "");
    if let Some(i) = s.find(" @ ") {
        s.truncate(i);
    }
    let noise = |w: &&str| !matches!(*w, "NVIDIA" | "GeForce" | "AMD" | "Intel" | "CPU" | "Processor") && !w.ends_with("-Core");
    let out = s.split_whitespace().filter(noise).collect::<Vec<_>>().join(" ");
    if out.is_empty() { s.trim().to_string() } else { out }
}

/// Tests: `VITRINA_HW=gpus,disks` draws a made-up computer.
fn fake_hw(s: &mut Sys, spec: &str) {
    let mut n = spec.split(',').map(|v| v.parse::<usize>().unwrap_or(0));
    let (g, d) = (n.next().unwrap_or(0), n.next().unwrap_or(0));
    s.gpus = (0..g)
        .map(|i| Gpu { name: format!("Radeon RX {}900", 9 - i % 9), load: Some(0.13 * (i + 1) as f32 % 1.0), temp: Some(40.0 + i as f32 * 3.0), vram_used: 3.0, vram_total: if i == 3 { 0.5 } else { 24.0 } })
        .collect();
    s.disks = (0..d).map(|i| Disk { name: if i == 0 { "Sistema".into() } else { format!("Disco {i}") }, used: 200.0 * (i + 1) as f32, total: 1862.0 }).collect();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_names() {
        for (a, b) in [
            ("NVIDIA GeForce RTX 5060 Ti", "RTX 5060 Ti"),
            ("AMD Radeon RX 7800 XT", "Radeon RX 7800 XT"),
            ("Intel(R) Arc(TM) A770 Graphics", "Arc A770 Graphics"),
            ("AMD Ryzen 7 5800X3D 8-Core Processor", "Ryzen 7 5800X3D"),
            ("Intel(R) Core(TM) i5-10400F CPU @ 2.90GHz", "Core i5-10400F"),
            ("NVIDIA", "NVIDIA"),
        ] {
            assert_eq!(short_name(a), b);
        }
    }
}

#[derive(Clone, Debug)]
pub struct Batt {
    pub name: String,
    pub level: f32,
    pub charging: bool,
    pub kind: BattKind,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BattKind {
    System,
    Pad,
    Mouse,
    Keyboard,
    Headset,
    Other,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Music {
    pub bus: String,
    pub player: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub playing: bool,
    pub art: String,
    pub length: f64,
    pub position: f64,
}

pub enum MusicCmd {
    PlayPause,
    Next,
    Prev,
}

pub struct PhotoReq {
    pub widget: u64,
    pub w: u32,
    pub h: u32,
    pub seed: u64,
    pub dir: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Note {
    pub title: String,
    pub body: String,
}

#[derive(Clone, Debug)]
pub struct Reminder {
    pub line: usize,
    pub text: String,
    pub done: bool,
}

#[derive(Clone, Debug)]
pub struct Event {
    pub date: NaiveDate,
    pub time: Option<NaiveTime>,
    pub title: String,
}

#[derive(Default)]
pub struct Data {
    pub weather: HashMap<String, Weather>,
    pub sys: Sys,
    pub cpu_hist: Vec<f32>,
    pub batts: Vec<Batt>,
    pub music: Option<Music>,
    pub art_color: Option<Col>,
    pub notes: Vec<Note>,
    pub notes_mtime: Option<std::time::SystemTime>,
    pub reminders: Vec<Reminder>,
    pub events: Vec<Event>,
    pub photo_info: HashMap<u64, String>,
    pub ai: Vec<crate::ai::AiApp>,
}

pub struct Workers {
    pub ai: mpsc::Sender<()>,
    pub weather: mpsc::Sender<Vec<Place>>,
    pub music: mpsc::Sender<MusicCmd>,
    pub photos: mpsc::Sender<PhotoReq>,
}

pub fn start(tx: Tx) -> Workers {
    let (wtx, wrx) = mpsc::channel::<Vec<Place>>();
    let t = tx.clone();
    std::thread::Builder::new().name("tiempo".into()).spawn(move || weather_loop(t, wrx)).ok();
    let t = tx.clone();
    std::thread::Builder::new().name("sistema".into()).spawn(move || sys_loop(t)).ok();
    let (mtx, mrx) = mpsc::channel::<MusicCmd>();
    let t = tx.clone();
    std::thread::Builder::new().name("musica".into()).spawn(move || crate::sys::music_loop(t, mrx)).ok();
    let (atx, arx) = mpsc::channel::<()>();
    let t = tx.clone();
    std::thread::Builder::new().name("ia".into()).spawn(move || crate::ai::ai_loop(t, arx)).ok();
    let (ptx, prx) = mpsc::channel::<PhotoReq>();
    let t = tx;
    std::thread::Builder::new().name("fotos".into()).spawn(move || photo_loop(t, prx)).ok();
    Workers { ai: atx, weather: wtx, music: mtx, photos: ptx }
}

// ---------------------------------------------------------------- weather
fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(12))
        .user_agent("vitrina-widgets/0.1")
        .build()
}

fn weather_loop(tx: Tx, rx: mpsc::Receiver<Vec<Place>>) {
    let mut places: Vec<Place> = Vec::new();
    let mut fetched: HashMap<String, Instant> = HashMap::new();
    let mut from_cache: std::collections::HashSet<String> = std::collections::HashSet::new();
    loop {
        match rx.recv_timeout(Duration::from_secs(30)) {
            Ok(p) => places = p,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(_) => return,
        }
        while let Ok(p) = rx.try_recv() {
            places = p;
        }
        for pl in &places {
            let k = pl.key();
            // show the last known forecast right away (macOS does the same)
            if from_cache.insert(k.clone()) {
                if let Some(w) = std::fs::read_to_string(cache_file(&k)).ok().and_then(|s| serde_json::from_str(&s).ok()).and_then(|v| parse_weather(&v).ok()) {
                    let _ = tx.send(Msg::Weather(k.clone(), w));
                }
            }
            let due = fetched.get(&k).map(|t| t.elapsed() > Duration::from_secs(15 * 60)).unwrap_or(true);
            if !due {
                continue;
            }
            match fetch_weather(pl) {
                Ok(w) => {
                    fetched.insert(k.clone(), Instant::now());
                    let _ = tx.send(Msg::Weather(k, w));
                }
                Err(e) => {
                    log(&format!("tiempo en {}: {e}", pl.nombre));
                    // retry in about half a minute
                    fetched.insert(k, Instant::now() - Duration::from_secs(15 * 60 - 25));
                }
            }
        }
    }
}

fn fetch_weather(p: &Place) -> Result<Weather, String> {
    let url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={:.4}&longitude={:.4}\
         &current=temperature_2m,weather_code,is_day&hourly=temperature_2m,weather_code,is_day\
         &daily=weather_code,temperature_2m_max,temperature_2m_min&timezone=auto&forecast_days=7",
        p.lat, p.lon
    );
    let v: serde_json::Value = agent().get(&url).call().map_err(|e| e.to_string())?.into_json().map_err(|e| e.to_string())?;
    let w = parse_weather(&v)?;
    let _ = std::fs::create_dir_all(cache_dir());
    let _ = std::fs::write(cache_file(&p.key()), v.to_string());
    Ok(w)
}

fn cache_dir() -> PathBuf {
    crate::util::cache_dir()
}

fn cache_file(key: &str) -> PathBuf {
    cache_dir().join(format!("tiempo-{}.json", key.replace(',', "_")))
}

/// Parses an Open-Meteo forecast. Hours/days before "now" are skipped, so an old cached
/// answer still lines up with the clock.
fn parse_weather(v: &serde_json::Value) -> Result<Weather, String> {
    let cur = &v["current"];
    let now_s = cur["time"].as_str().unwrap_or("");
    let api_now = NaiveDateTime::parse_from_str(now_s, "%Y-%m-%dT%H:%M").map_err(|e| format!("hora: {e}"))?;
    // local time at the place = UTC now + the offset Open-Meteo reports
    let off = v["utc_offset_seconds"].as_i64().unwrap_or(0);
    let place_now = (chrono::Utc::now() + chrono::Duration::seconds(off)).naive_utc();
    let now = api_now.max(place_now - chrono::Duration::minutes(30));
    let mut w = Weather {
        temp: cur["temperature_2m"].as_f64().unwrap_or(0.0) as f32,
        code: cur["weather_code"].as_i64().unwrap_or(0) as i32,
        is_day: cur["is_day"].as_i64().unwrap_or(1) == 1,
        ..Default::default()
    };
    let h = &v["hourly"];
    if let (Some(times), Some(temps), Some(codes), Some(days)) =
        (h["time"].as_array(), h["temperature_2m"].as_array(), h["weather_code"].as_array(), h["is_day"].as_array())
    {
        for i in 0..times.len() {
            let Some(t) = times[i].as_str().and_then(|s| NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M").ok()) else {
                continue;
            };
            if t + chrono::Duration::minutes(59) < now {
                continue;
            }
            use chrono::Timelike;
            w.hourly.push((
                t.hour(),
                codes[i].as_i64().unwrap_or(0) as i32,
                days[i].as_i64().unwrap_or(1) == 1,
                temps[i].as_f64().unwrap_or(0.0) as f32,
            ));
            if w.hourly.len() >= 8 {
                break;
            }
        }
    }
    let d = &v["daily"];
    if let (Some(times), Some(codes), Some(mx), Some(mn)) =
        (d["time"].as_array(), d["weather_code"].as_array(), d["temperature_2m_max"].as_array(), d["temperature_2m_min"].as_array())
    {
        for i in 0..times.len() {
            let Some(date) = times[i].as_str().and_then(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()) else {
                continue;
            };
            if date < now.date() {
                continue;
            }
            w.daily.push((
                date.weekday().num_days_from_monday(),
                codes[i].as_i64().unwrap_or(0) as i32,
                mn[i].as_f64().unwrap_or(0.0) as f32,
                mx[i].as_f64().unwrap_or(0.0) as f32,
            ));
        }
        if let Some(today) = w.daily.first() {
            w.tmin = today.2;
            w.tmax = today.3;
        }
    }
    Ok(w)
}

pub fn geocode(q: &str) -> Result<Vec<Place>, String> {
    let url = format!(
        "https://geocoding-api.open-meteo.com/v1/search?name={}&count=8&language=es&format=json",
        urlencode(q)
    );
    let v: serde_json::Value = agent().get(&url).call().map_err(|e| e.to_string())?.into_json().map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    if let Some(arr) = v["results"].as_array() {
        for r in arr {
            out.push(Place {
                nombre: r["name"].as_str().unwrap_or("").to_string(),
                pais: r["country"].as_str().unwrap_or("").to_string(),
                region: r["admin1"].as_str().unwrap_or("").to_string(),
                lat: r["latitude"].as_f64().unwrap_or(0.0),
                lon: r["longitude"].as_f64().unwrap_or(0.0),
                zona: r["timezone"].as_str().unwrap_or("UTC").to_string(),
            });
        }
    }
    Ok(out)
}

pub fn geocode_async(tx: Tx, seq: u64, q: String) {
    std::thread::spawn(move || {
        let r = geocode(&q).unwrap_or_else(|e| {
            log(&format!("búsqueda «{q}»: {e}"));
            Vec::new()
        });
        let _ = tx.send(Msg::Geo(seq, r));
    });
}

fn urlencode(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => o.push(b as char),
            b' ' => o.push_str("%20"),
            _ => o.push_str(&format!("%{b:02X}")),
        }
    }
    o
}

/// Local IANA zone, e.g. "Europe/Madrid".
pub fn local_zone() -> String {
    #[cfg(windows)]
    if let Ok(z) = iana_time_zone::get_timezone() {
        return z;
    }
    if let Ok(z) = std::env::var("TZ") {
        if z.contains('/') {
            return z.trim_start_matches(':').to_string();
        }
    }
    if let Ok(l) = std::fs::read_link("/etc/localtime") {
        let s = l.to_string_lossy().to_string();
        if let Some(i) = s.find("zoneinfo/") {
            return s[i + 9..].to_string();
        }
    }
    if let Ok(s) = std::fs::read_to_string("/etc/timezone") {
        return s.trim().to_string();
    }
    "UTC".into()
}

/// City name in a zone id ("America/New_York" -> "New York").
pub fn zone_city(zone: &str) -> String {
    zone.rsplit('/').next().unwrap_or(zone).replace('_', " ")
}

/// Finds the default location (city of the local time zone) without asking anything.
pub fn resolve_default_place(tx: Tx) {
    std::thread::spawn(move || {
        let zone = local_zone();
        let city = zone_city(&zone);
        for attempt in 0..20 {
            match geocode(&city) {
                Ok(list) => {
                    let pick = list.iter().find(|p| p.zona == zone).or(list.first()).cloned();
                    if let Some(p) = pick {
                        let _ = tx.send(Msg::DefaultPlace(p));
                    }
                    return;
                }
                Err(e) => {
                    log(&format!("ubicación por defecto ({city}), intento {attempt}: {e}"));
                    std::thread::sleep(Duration::from_secs(30));
                }
            }
        }
    });
}

pub fn wmo(code: i32) -> &'static str {
    match code {
        0 => "Despejado",
        1 => "Casi despejado",
        2 => "Parcialmente nublado",
        3 => "Nublado",
        45 | 48 => "Niebla",
        51 | 53 | 55 => "Llovizna",
        56 | 57 => "Llovizna helada",
        61 | 63 => "Lluvia",
        65 => "Lluvia intensa",
        66 | 67 => "Lluvia helada",
        71 | 73 | 75 | 77 => "Nieve",
        80 | 81 => "Chubascos",
        82 => "Chubascos fuertes",
        85 | 86 => "Chubascos de nieve",
        95 => "Tormenta",
        96 | 99 => "Tormenta con granizo",
        _ => "—",
    }
}

pub fn load_art(tx: Tx, url: String) {
    let bytes: Option<Vec<u8>> = if let Some(p) = url.strip_prefix("file://") {
        std::fs::read(percent_decode(p)).ok()
    } else if url.starts_with("http://") || url.starts_with("https://") {
        agent().get(&url).call().ok().and_then(|r| {
            let mut v = Vec::new();
            use std::io::Read;
            r.into_reader().take(8 << 20).read_to_end(&mut v).ok().map(|_| v)
        })
    } else {
        None
    };
    send_art(tx, bytes);
}

/// Decodes cover art, sends it (300 px square) and its average colour.
pub fn send_art(tx: Tx, bytes: Option<Vec<u8>>) {
    let Some(img) = bytes.and_then(|b| image::load_from_memory(&b).ok()) else {
        let _ = tx.send(Msg::ArtColor(None));
        return;
    };
    let img = cover(&img, 300, 300);
    let col = average(&img);
    let _ = tx.send(Msg::Image { id: IMG_ART, w: img.width(), h: img.height(), rgba: img.into_raw() });
    let _ = tx.send(Msg::ArtColor(Some(col)));
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn cover(img: &image::DynamicImage, w: u32, h: u32) -> image::RgbaImage {
    let (iw, ih) = (img.width() as f32, img.height() as f32);
    let s = (w as f32 / iw).max(h as f32 / ih);
    let cw = (w as f32 / s).round().min(iw) as u32;
    let ch = (h as f32 / s).round().min(ih) as u32;
    let x = ((iw as u32 - cw) / 2).min(img.width().saturating_sub(1));
    let y = ((ih as u32 - ch) / 2).min(img.height().saturating_sub(1));
    let crop = img.crop_imm(x, y, cw.max(1), ch.max(1));
    crop.resize_exact(w, h, image::imageops::FilterType::CatmullRom).to_rgba8()
}

fn average(img: &image::RgbaImage) -> Col {
    let mut acc = [0f64; 3];
    let mut n = 0f64;
    for p in img.pixels().step_by(7) {
        acc[0] += p[0] as f64;
        acc[1] += p[1] as f64;
        acc[2] += p[2] as f64;
        n += 1.0;
    }
    if n == 0.0 {
        return [0.3, 0.3, 0.3, 1.0];
    }
    [(acc[0] / n / 255.0) as f32, (acc[1] / n / 255.0) as f32, (acc[2] / n / 255.0) as f32, 1.0]
}

// ---------------------------------------------------------------- photos
pub fn pictures_dir() -> PathBuf {
    let home = crate::util::home();
    #[cfg(windows)]
    for p in [home.join("Pictures"), home.join("OneDrive").join("Pictures"), home.join("OneDrive").join("Imágenes")] {
        if p.is_dir() && std::fs::read_dir(&p).map(|mut r| r.next().is_some()).unwrap_or(false) {
            return p;
        }
    }
    if let Ok(s) = std::fs::read_to_string(home.join(".config/user-dirs.dirs")) {
        for l in s.lines() {
            if let Some(v) = l.strip_prefix("XDG_PICTURES_DIR=") {
                let v = v.trim_matches('"').replace("$HOME", &home.to_string_lossy());
                let p = PathBuf::from(v);
                if p.is_dir() {
                    return p;
                }
            }
        }
    }
    for n in ["Pictures", "Imágenes", "Imagenes", "Fotos"] {
        if home.join(n).is_dir() {
            return home.join(n);
        }
    }
    home.join("Pictures")
}

fn list_photos(dir: &PathBuf, depth: u32, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().to_lowercase();
        if name.starts_with('.') {
            continue;
        }
        if p.is_dir() {
            if depth > 0 {
                list_photos(&p, depth - 1, out);
            }
        } else if name.ends_with(".jpg") || name.ends_with(".jpeg") || name.ends_with(".png") || name.ends_with(".webp") {
            if e.metadata().map(|m| m.len() > 20_000).unwrap_or(false) {
                out.push(p);
            }
        }
        if out.len() > 5000 {
            return;
        }
    }
}

fn photo_loop(tx: Tx, rx: mpsc::Receiver<PhotoReq>) {
    let mut cache: HashMap<u64, (u64, u32, u32, PathBuf)> = HashMap::new();
    while let Ok(mut req) = rx.recv() {
        // only the newest request per widget matters
        let mut pending: Vec<PhotoReq> = Vec::new();
        while let Ok(r) = rx.try_recv() {
            pending.push(r);
        }
        pending.push(req);
        let mut latest: HashMap<u64, PhotoReq> = HashMap::new();
        for r in pending {
            latest.insert(r.widget, r);
        }
        for (_, r) in latest {
            req = r;
            let dir = req.dir.clone().map(PathBuf::from).unwrap_or_else(pictures_dir);
            let mut files = Vec::new();
            list_photos(&dir, 3, &mut files);
            // no photos yet: show the system wallpapers instead of an empty widget
            let wallpapers = files.is_empty();
            if wallpapers {
                #[cfg(windows)]
                let dirs = [r"C:\Windows\Web\Wallpaper", r"C:\Windows\Web\4K\Wallpaper\Windows"];
                #[cfg(not(windows))]
                let dirs = ["/usr/share/wallpapers", "/usr/share/backgrounds"];
                for d in dirs {
                    list_photos(&PathBuf::from(d), 4, &mut files);
                }
                files.retain(|p| !p.to_string_lossy().contains("images_dark") && !p.to_string_lossy().contains("screenshot"));
            }
            files.sort();
            if files.is_empty() {
                let _ = tx.send(Msg::PhotoInfo(req.widget, String::new()));
                continue;
            }
            let pick = files[(req.seed as usize) % files.len()].clone();
            if let Some((s, w, h, p)) = cache.get(&req.widget) {
                if *s == req.seed && *w == req.w && *h == req.h && *p == pick {
                    continue;
                }
            }
            let Ok(img) = image::open(&pick) else {
                log(&format!("no se pudo abrir {}", pick.display()));
                continue;
            };
            let out = cover(&img, req.w.max(1), req.h.max(1));
            let wall_name = pick
                .to_string_lossy()
                .split(['/', '\\'])
                .skip_while(|c| *c != "wallpapers" && *c != "backgrounds" && *c != "Wallpaper")
                .nth(1)
                .map(|s| s.trim_end_matches(".jpg").trim_end_matches(".png").replace(['_', '-'], " "));
            let caption = std::fs::metadata(&pick)
                .and_then(|m| m.modified())
                .ok()
                .map(|t| {
                    let dt: chrono::DateTime<chrono::Local> = t.into();
                    format!("{} de {} de {}", dt.day(), crate::util::MESES[dt.month0() as usize], dt.year())
                })
                .unwrap_or_default();
            let caption = match (wallpapers, wall_name) {
                (true, Some(n)) => format!("Fondos de pantalla\n{n}"),
                _ => format!("Recuerdos\n{caption}"),
            };
            let _ = tx.send(Msg::Image { id: img_photo(req.widget), w: out.width(), h: out.height(), rgba: out.into_raw() });
            let _ = tx.send(Msg::PhotoInfo(req.widget, caption));
            cache.insert(req.widget, (req.seed, req.w, req.h, pick));
        }
    }
}

// ---------------------------------------------------------------- text files
pub fn load_notes() -> Vec<Note> {
    let s = std::fs::read_to_string(config::notes_path()).unwrap_or_default();
    let mut out = Vec::new();
    for chunk in s.split("\n---") {
        let chunk = chunk.trim_start_matches('-').trim();
        if chunk.is_empty() {
            continue;
        }
        let mut lines = chunk.lines();
        let title = lines.next().unwrap_or("").trim_start_matches('#').trim().to_string();
        let body = lines.collect::<Vec<_>>().join("\n").trim().to_string();
        out.push(Note { title, body });
    }
    out
}

pub fn load_reminders() -> Vec<Reminder> {
    let s = std::fs::read_to_string(config::reminders_path()).unwrap_or_default();
    let mut out = Vec::new();
    for (i, l) in s.lines().enumerate() {
        let t = l.trim();
        let (done, text) = if let Some(r) = t.strip_prefix("- [ ]") {
            (false, r)
        } else if let Some(r) = t.strip_prefix("- [x]").or_else(|| t.strip_prefix("- [X]")) {
            (true, r)
        } else if let Some(r) = t.strip_prefix("- ") {
            (false, r)
        } else if !t.is_empty() && !t.starts_with('#') {
            (false, t)
        } else {
            continue;
        };
        out.push(Reminder { line: i, text: text.trim().to_string(), done });
    }
    out
}

pub fn toggle_reminder(line: usize) {
    let p = config::reminders_path();
    let s = std::fs::read_to_string(&p).unwrap_or_default();
    let mut lines: Vec<String> = s.lines().map(|l| l.to_string()).collect();
    if let Some(l) = lines.get_mut(line) {
        let t = l.trim_start().to_string();
        *l = if let Some(r) = t.strip_prefix("- [ ]") {
            format!("- [x]{r}")
        } else if let Some(r) = t.strip_prefix("- [x]").or_else(|| t.strip_prefix("- [X]")) {
            format!("- [ ]{r}")
        } else if let Some(r) = t.strip_prefix("- ") {
            format!("- [x] {r}")
        } else {
            format!("- [x] {t}")
        };
    }
    let _ = std::fs::write(&p, lines.join("\n") + "\n");
}

pub fn load_events(today: NaiveDate) -> Vec<Event> {
    let s = std::fs::read_to_string(config::events_path()).unwrap_or_default();
    let mut out = Vec::new();
    for l in s.lines() {
        let l = l.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        let mut parts = l.splitn(2, ' ');
        let d = parts.next().unwrap_or("");
        let rest = parts.next().unwrap_or("").trim();
        let date = if let Ok(d) = NaiveDate::parse_from_str(d, "%Y-%m-%d") {
            d
        } else if let Some(d) = NaiveDate::parse_from_str(&format!("{}-{d}", today.year()), "%Y-%m-%d").ok() {
            if d < today {
                NaiveDate::from_ymd_opt(today.year() + 1, d.month(), d.day()).unwrap_or(d)
            } else {
                d
            }
        } else {
            continue;
        };
        let (time, title) = match rest.split_once(' ') {
            Some((t, title)) if NaiveTime::parse_from_str(t, "%H:%M").is_ok() => {
                (NaiveTime::parse_from_str(t, "%H:%M").ok(), title.trim().to_string())
            }
            _ => (None, rest.to_string()),
        };
        if date >= today {
            out.push(Event { date, time, title });
        }
    }
    out.sort_by_key(|e| (e.date, e.time));
    out
}
