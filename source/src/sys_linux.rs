//! Linux system sources: /proc + hwmon + DRM fdinfo stats, power_supply batteries, MPRIS music.
use crate::data::{load_art, Batt, BattKind, Msg, Music, MusicCmd, Sys};
use crate::plat::Tx;
use crate::util::log;
use std::collections::HashMap;
use std::sync::mpsc;
use std::time::{Duration, Instant};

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

pub fn sys_loop(tx: Tx) {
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
pub fn music_loop(tx: Tx, rx: mpsc::Receiver<MusicCmd>) {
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

