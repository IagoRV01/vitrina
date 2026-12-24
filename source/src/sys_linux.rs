//! Linux system sources: /proc and hwmon, power_supply batteries, MPRIS music. GPUs and drives:
//! `hw_linux.rs`.
use crate::data::{load_art, Batt, BattKind, Msg, Music, MusicCmd};
use crate::plat::Tx;
use crate::util::log;
use std::collections::HashMap;
use std::sync::mpsc;
use std::time::Duration;

// ---------------------------------------------------------------- system
fn read(p: &str) -> Option<String> {
    std::fs::read_to_string(p).ok()
}

pub fn cpu_times() -> Option<(u64, u64)> {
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

pub fn cpu_temp() -> Option<f32> {
    hwmon_temp(&["k10temp", "coretemp", "zenpower", "cpu_thermal", "soc_thermal"])
}

pub fn mem() -> (f32, f32) {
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

