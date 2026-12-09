//! Background data sources: weather (Open-Meteo), system stats, batteries, MPRIS music,
//! photos, geocoding and the local text files.
use crate::config::{self, Place};
use crate::util::{log, Col};
use chrono::{Datelike, NaiveDate, NaiveDateTime, NaiveTime};
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

pub const IMG_ART: u64 = 1;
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
    pub gpu: Option<f32>,
    pub ram: f32,
    pub ram_used: f32,
    pub ram_total: f32,
    pub temp: Option<f32>,
    pub gpu_temp: Option<f32>,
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
}

pub struct Workers {
    pub weather: mpsc::Sender<Vec<Place>>,
    pub music: mpsc::Sender<MusicCmd>,
    pub photos: mpsc::Sender<PhotoReq>,
}

pub fn start(tx: Sender<Msg>) -> Workers {
    let (wtx, wrx) = mpsc::channel::<Vec<Place>>();
    let t = tx.clone();
    std::thread::Builder::new().name("tiempo".into()).spawn(move || weather_loop(t, wrx)).ok();
    let t = tx.clone();
    std::thread::Builder::new().name("sistema".into()).spawn(move || sys_loop(t)).ok();
    let (mtx, mrx) = mpsc::channel::<MusicCmd>();
    let t = tx.clone();
    std::thread::Builder::new().name("musica".into()).spawn(move || music_loop(t, mrx)).ok();
    let (ptx, prx) = mpsc::channel::<PhotoReq>();
    let t = tx;
    std::thread::Builder::new().name("fotos".into()).spawn(move || photo_loop(t, prx)).ok();
    Workers { weather: wtx, music: mtx, photos: ptx }
}

// ---------------------------------------------------------------- weather
fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(12))
        .user_agent("vitrina-widgets/0.1")
        .build()
}

fn weather_loop(tx: Sender<Msg>, rx: mpsc::Receiver<Vec<Place>>) {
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
    std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| crate::util::home().join(".cache"))
        .join("vitrina")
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

pub fn geocode_async(tx: Sender<Msg>, seq: u64, q: String) {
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
pub fn resolve_default_place(tx: Sender<Msg>) {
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

// ---------------------------------------------------------------- system
fn read(p: &str) -> Option<String> {
    std::fs::read_to_string(p).ok()
}

fn cpu_times() -> Option<(u64, u64)> {
    let s = read("/proc/stat")?;
    let l = s.lines().next()?;
    let v: Vec<u64> = l.split_whitespace().skip(1).filter_map(|x| x.parse().ok()).collect();
    if v.len() < 4 {
        return None;
    }
    let idle = v[3] + v.get(4).copied().unwrap_or(0);
    let total: u64 = v.iter().take(8).sum();
    Some((idle, total))
}

fn hwmon_temp(names: &[&str]) -> Option<f32> {
    let rd = std::fs::read_dir("/sys/class/hwmon").ok()?;
    for e in rd.flatten() {
        let p = e.path();
        let n = std::fs::read_to_string(p.join("name")).unwrap_or_default();
        if names.contains(&n.trim()) {
            if let Some(t) = std::fs::read_to_string(p.join("temp1_input")).ok().and_then(|s| s.trim().parse::<f32>().ok()) {
                return Some(t / 1000.0);
            }
        }
    }
    None
}

fn gpu_busy() -> Option<f32> {
    let rd = std::fs::read_dir("/sys/class/drm").ok()?;
    let mut best: Option<f32> = None;
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if !name.starts_with("card") || name.contains('-') {
            continue;
        }
        if let Some(v) = std::fs::read_to_string(e.path().join("device/gpu_busy_percent")).ok().and_then(|s| s.trim().parse::<f32>().ok()) {
            best = Some(best.map_or(v, |b: f32| b.max(v)));
        }
    }
    best.map(|v| v / 100.0)
}

fn mem() -> (f32, f32) {
    let s = read("/proc/meminfo").unwrap_or_default();
    let mut total = 0.0;
    let mut avail = 0.0;
    for l in s.lines() {
        let mut it = l.split_whitespace();
        match (it.next(), it.next().and_then(|v| v.parse::<f32>().ok())) {
            (Some("MemTotal:"), Some(v)) => total = v,
            (Some("MemAvailable:"), Some(v)) => avail = v,
            _ => {}
        }
    }
    ((total - avail) / 1048576.0, total / 1048576.0)
}

pub fn batteries() -> Vec<Batt> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir("/sys/class/power_supply") else {
        return out;
    };
    for e in rd.flatten() {
        let p = e.path();
        let get = |f: &str| std::fs::read_to_string(p.join(f)).map(|s| s.trim().to_string()).unwrap_or_default();
        if get("type") != "Battery" {
            continue;
        }
        let Ok(level) = get("capacity").parse::<f32>() else {
            continue;
        };
        let dir = e.file_name().to_string_lossy().to_string();
        let model = get("model_name");
        let low = format!("{} {}", dir, model).to_lowercase();
        let kind = if get("scope") != "Device" && dir.starts_with("BAT") {
            BattKind::System
        } else if low.contains("controller") || low.contains("sony") || low.contains("xbox") || low.contains("pad") || low.contains("nintendo") || low.contains("dualsense") {
            BattKind::Pad
        } else if low.contains("mouse") || low.contains("raton") {
            BattKind::Mouse
        } else if low.contains("keyboard") || low.contains("kbd") {
            BattKind::Keyboard
        } else if low.contains("headset") || low.contains("headphone") || low.contains("buds") {
            BattKind::Headset
        } else {
            BattKind::Other
        };
        let name = match kind {
            BattKind::System => "Equipo".to_string(),
            BattKind::Pad => "Mando".to_string(),
            BattKind::Mouse => "Ratón".to_string(),
            BattKind::Keyboard => "Teclado".to_string(),
            BattKind::Headset => "Auriculares".to_string(),
            BattKind::Other => {
                if model.is_empty() {
                    dir
                } else {
                    model
                }
            }
        };
        out.push(Batt { name, level: level / 100.0, charging: get("status") == "Charging", kind });
    }
    out.sort_by_key(|b| (b.kind != BattKind::System, b.name.clone()));
    out
}

/// GPU busy time from the DRM fdinfo of every process (like nvtop), for GPUs
/// whose gpu_busy_percent is not supported.
struct FdGpu {
    fds: Vec<std::path::PathBuf>,
    scanned: Option<Instant>,
    last: Option<(Instant, HashMap<String, u64>)>,
}

impl FdGpu {
    fn scan(&mut self) {
        self.fds.clear();
        let Ok(rd) = std::fs::read_dir("/proc") else { return };
        for e in rd.flatten() {
            let name = e.file_name();
            let Some(pid) = name.to_str().filter(|s| s.bytes().all(|b| b.is_ascii_digit())) else { continue };
            let Ok(fds) = std::fs::read_dir(format!("/proc/{pid}/fd")) else { continue };
            for f in fds.flatten() {
                if let Ok(t) = std::fs::read_link(f.path()) {
                    if t.to_string_lossy().starts_with("/dev/dri/") {
                        self.fds.push(std::path::PathBuf::from(format!("/proc/{pid}/fdinfo/{}", f.file_name().to_string_lossy())));
                    }
                }
            }
        }
        self.scanned = Some(Instant::now());
    }

    fn sample(&mut self) -> Option<f32> {
        if self.scanned.map(|t| t.elapsed() > Duration::from_secs(10)).unwrap_or(true) {
            self.scan();
        }
        let mut clients: HashMap<String, u64> = HashMap::new();
        for p in &self.fds {
            let Ok(s) = std::fs::read_to_string(p) else { continue };
            let mut id = None;
            let mut ns = None;
            for l in s.lines() {
                if let Some(v) = l.strip_prefix("drm-client-id:") {
                    id = Some(v.trim().to_string());
                } else if let Some(v) = l.strip_prefix("drm-engine-gfx:") {
                    ns = v.trim().trim_end_matches("ns").trim().parse::<u64>().ok();
                }
            }
            if let (Some(i), Some(n)) = (id, ns) {
                clients.insert(i, n);
            }
        }
        let now = Instant::now();
        let out = match &self.last {
            Some((t, prev)) => {
                let dt = now.duration_since(*t).as_nanos() as f64;
                let mut busy = 0u64;
                for (k, v) in &clients {
                    if let Some(p) = prev.get(k) {
                        busy += v.saturating_sub(*p);
                    }
                }
                if dt > 0.0 { Some((busy as f64 / dt).clamp(0.0, 1.0) as f32) } else { None }
            }
            None => None,
        };
        self.last = Some((now, clients));
        out
    }
}

fn sys_loop(tx: Sender<Msg>) {
    let mut prev = cpu_times();
    let mut n = 0u64;
    let mut fdgpu = FdGpu { fds: Vec::new(), scanned: None, last: None };
    loop {
        std::thread::sleep(Duration::from_secs(2));
        let cur = cpu_times();
        let cpu = match (prev, cur) {
            (Some((i0, t0)), Some((i1, t1))) if t1 > t0 => 1.0 - (i1 - i0) as f32 / (t1 - t0) as f32,
            _ => 0.0,
        };
        prev = cur;
        let (used, total) = mem();
        let s = Sys {
            cpu: cpu.clamp(0.0, 1.0),
            gpu: gpu_busy().or_else(|| fdgpu.sample()),
            ram: if total > 0.0 { used / total } else { 0.0 },
            ram_used: used,
            ram_total: total,
            temp: hwmon_temp(&["k10temp", "coretemp", "zenpower", "cpu_thermal"]),
            gpu_temp: hwmon_temp(&["amdgpu"]),
        };
        if tx.send(Msg::Sys(s)).is_err() {
            return;
        }
        if n % 5 == 0 {
            let _ = tx.send(Msg::Batts(batteries()));
        }
        n += 1;
    }
}

// ---------------------------------------------------------------- music (MPRIS)
fn music_loop(tx: Sender<Msg>, rx: mpsc::Receiver<MusicCmd>) {
    let conn = loop {
        match zbus::blocking::Connection::session() {
            Ok(c) => break c,
            Err(e) => {
                log(&format!("D-Bus: {e}"));
                std::thread::sleep(Duration::from_secs(10));
            }
        }
    };
    let mut last: Option<Music> = None;
    let mut last_art = String::new();
    loop {
        let m = poll_music(&conn);
        if m != last {
            if let Some(mm) = &m {
                if mm.art != last_art {
                    last_art = mm.art.clone();
                    let t = tx.clone();
                    let url = mm.art.clone();
                    std::thread::spawn(move || load_art(t, url));
                }
            } else if !last_art.is_empty() {
                last_art.clear();
                let _ = tx.send(Msg::ArtColor(None));
            }
            last = m.clone();
            if tx.send(Msg::Music(m)).is_err() {
                return;
            }
        }
        match rx.recv_timeout(Duration::from_millis(1000)) {
            Ok(cmd) => {
                if let Some(m) = &last {
                    let method = match cmd {
                        MusicCmd::PlayPause => "PlayPause",
                        MusicCmd::Next => "Next",
                        MusicCmd::Prev => "Previous",
                    };
                    if let Err(e) = conn.call_method(
                        Some(m.bus.as_str()),
                        "/org/mpris/MediaPlayer2",
                        Some("org.mpris.MediaPlayer2.Player"),
                        method,
                        &(),
                    ) {
                        log(&format!("MPRIS {method}: {e}"));
                    }
                }
                std::thread::sleep(Duration::from_millis(200));
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(_) => return,
        }
    }
}

fn get_prop(conn: &zbus::blocking::Connection, bus: &str, name: &str) -> Option<zbus::zvariant::OwnedValue> {
    get_prop_in(conn, bus, "org.mpris.MediaPlayer2.Player", name)
}

fn get_prop_in(conn: &zbus::blocking::Connection, bus: &str, iface: &str, name: &str) -> Option<zbus::zvariant::OwnedValue> {
    let reply = conn
        .call_method(
            Some(bus),
            "/org/mpris/MediaPlayer2",
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &(iface, name),
        )
        .ok()?;
    let v: zbus::zvariant::OwnedValue = reply.body().deserialize().ok()?;
    Some(v)
}

fn val_str(v: &zbus::zvariant::Value) -> Option<String> {
    match v {
        zbus::zvariant::Value::Str(s) => Some(s.to_string()),
        zbus::zvariant::Value::ObjectPath(p) => Some(p.to_string()),
        zbus::zvariant::Value::Value(b) => val_str(b),
        zbus::zvariant::Value::Array(a) => {
            let parts: Vec<String> = a.iter().filter_map(val_str).collect();
            if parts.is_empty() {
                None
            } else {
                Some(parts.join(", "))
            }
        }
        _ => None,
    }
}

fn val_f64(v: &zbus::zvariant::Value) -> Option<f64> {
    match v {
        zbus::zvariant::Value::I64(x) => Some(*x as f64),
        zbus::zvariant::Value::U64(x) => Some(*x as f64),
        zbus::zvariant::Value::I32(x) => Some(*x as f64),
        zbus::zvariant::Value::U32(x) => Some(*x as f64),
        zbus::zvariant::Value::F64(x) => Some(*x),
        zbus::zvariant::Value::Value(b) => val_f64(b),
        _ => None,
    }
}

fn poll_music(conn: &zbus::blocking::Connection) -> Option<Music> {
    let reply = conn
        .call_method(Some("org.freedesktop.DBus"), "/org/freedesktop/DBus", Some("org.freedesktop.DBus"), "ListNames", &())
        .ok()?;
    let names: Vec<String> = reply.body().deserialize().ok()?;
    let mut best: Option<Music> = None;
    for bus in names.iter().filter(|n| n.starts_with("org.mpris.MediaPlayer2.")) {
        let status = get_prop(conn, bus, "PlaybackStatus").and_then(|v| val_str(&v)).unwrap_or_default();
        let Some(meta) = get_prop(conn, bus, "Metadata") else {
            continue;
        };
        let map: HashMap<String, zbus::zvariant::OwnedValue> = match HashMap::<String, zbus::zvariant::OwnedValue>::try_from(meta) {
            Ok(m) => m,
            Err(_) => continue,
        };
        let g = |k: &str| map.get(k).and_then(|v| val_str(v)).unwrap_or_default();
        let title = g("xesam:title");
        if title.is_empty() {
            continue;
        }
        let length = map.get("mpris:length").and_then(|v| val_f64(v)).unwrap_or(0.0) / 1e6;
        let position = get_prop(conn, bus, "Position").and_then(|v| val_f64(&v)).unwrap_or(0.0) / 1e6;
        let player = get_prop_in(conn, bus, "org.mpris.MediaPlayer2", "Identity")
            .and_then(|v| val_str(&v))
            .unwrap_or_else(|| bus.trim_start_matches("org.mpris.MediaPlayer2.").split('.').next().unwrap_or("").to_string());
        let m = Music {
            bus: bus.clone(),
            player,
            title,
            artist: g("xesam:artist"),
            album: g("xesam:album"),
            playing: status == "Playing",
            art: g("mpris:artUrl"),
            length,
            position: (position / 5.0).floor() * 5.0,
        };
        let better = match &best {
            None => true,
            Some(b) => m.playing && !b.playing,
        };
        if better {
            best = Some(m);
        }
    }
    best
}

fn load_art(tx: Sender<Msg>, url: String) {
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

fn photo_loop(tx: Sender<Msg>, rx: mpsc::Receiver<PhotoReq>) {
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
                for d in ["/usr/share/wallpapers", "/usr/share/backgrounds"] {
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
                .split('/')
                .skip_while(|c| *c != "wallpapers" && *c != "backgrounds")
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
