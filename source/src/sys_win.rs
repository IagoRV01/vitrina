//! Windows system sources: CPU/RAM from kernel32, GPU load and temperature from NVML when an
//! NVIDIA driver is present, the system battery, and the media session (GSMTC) for music.
use crate::data::{send_art, Batt, BattKind, Msg, Music, MusicCmd, Sys};
use crate::plat::Tx;
use crate::util::log;
use std::sync::mpsc;
use std::time::Duration;
use windows_sys::Win32::Foundation::FILETIME;
use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows_sys::Win32::System::Threading::GetSystemTimes;

fn ft(f: &FILETIME) -> u64 {
    ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64
}

fn cpu_times() -> Option<(u64, u64)> {
    let (mut i, mut k, mut u) = (FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 }, FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 }, FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 });
    if unsafe { GetSystemTimes(&mut i, &mut k, &mut u) } == 0 {
        return None;
    }
    // kernel time includes idle time
    Some((ft(&i), ft(&k) + ft(&u)))
}

fn mem() -> (f32, f32) {
    let mut m: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    if unsafe { GlobalMemoryStatusEx(&mut m) } == 0 {
        return (0.0, 0.0);
    }
    let gb = 1024.0 * 1024.0 * 1024.0;
    ((m.ullTotalPhys - m.ullAvailPhys) as f32 / gb, m.ullTotalPhys as f32 / gb)
}

/// NVIDIA Management Library, loaded at run time (ships with the NVIDIA driver).
struct Nvml {
    util: unsafe extern "C" fn(*mut std::ffi::c_void, *mut [u32; 2]) -> i32,
    temp: unsafe extern "C" fn(*mut std::ffi::c_void, u32, *mut u32) -> i32,
    devs: Vec<*mut std::ffi::c_void>,
}

impl Nvml {
    fn load() -> Option<Nvml> {
        use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
        let name: Vec<u16> = "nvml.dll\0".encode_utf16().collect();
        let lib = unsafe { LoadLibraryW(name.as_ptr()) };
        if lib.is_null() {
            return None;
        }
        let sym = |n: &[u8]| unsafe { GetProcAddress(lib, n.as_ptr()) };
        unsafe {
            let init: unsafe extern "C" fn() -> i32 = std::mem::transmute(sym(b"nvmlInit_v2\0")?);
            let count: unsafe extern "C" fn(*mut u32) -> i32 = std::mem::transmute(sym(b"nvmlDeviceGetCount_v2\0")?);
            let handle: unsafe extern "C" fn(u32, *mut *mut std::ffi::c_void) -> i32 = std::mem::transmute(sym(b"nvmlDeviceGetHandleByIndex_v2\0")?);
            let util = std::mem::transmute(sym(b"nvmlDeviceGetUtilizationRates\0")?);
            let temp = std::mem::transmute(sym(b"nvmlDeviceGetTemperature\0")?);
            if init() != 0 {
                return None;
            }
            let mut n = 0u32;
            if count(&mut n) != 0 || n == 0 {
                return None;
            }
            let mut devs = Vec::new();
            for i in 0..n {
                let mut h = std::ptr::null_mut();
                if handle(i, &mut h) == 0 {
                    devs.push(h);
                }
            }
            Some(Nvml { util, temp, devs })
        }
    }

    /// (load 0..1, temperature °C) of the busiest GPU.
    fn sample(&self) -> Option<(f32, Option<f32>)> {
        let mut best: Option<(f32, Option<f32>)> = None;
        for d in &self.devs {
            let mut u = [0u32; 2];
            if unsafe { (self.util)(*d, &mut u) } != 0 {
                continue;
            }
            let mut t = 0u32;
            let temp = if unsafe { (self.temp)(*d, 0, &mut t) } == 0 { Some(t as f32) } else { None };
            let load = u[0] as f32 / 100.0;
            if best.map(|b| load >= b.0).unwrap_or(true) {
                best = Some((load, temp));
            }
        }
        best
    }
}

pub fn sys_loop(tx: Tx) {
    let mut prev = cpu_times();
    let nvml = Nvml::load();
    if nvml.is_none() {
        log("sin NVML: el monitor no mostrará la GPU");
    }
    let mut n = 0u64;
    loop {
        std::thread::sleep(Duration::from_secs(2));
        let cur = cpu_times();
        let cpu = match (prev, cur) {
            (Some((i0, t0)), Some((i1, t1))) if t1 > t0 => 1.0 - (i1 - i0) as f32 / (t1 - t0) as f32,
            _ => 0.0,
        };
        prev = cur;
        let (used, total) = mem();
        let g = nvml.as_ref().and_then(|n| n.sample());
        let s = Sys {
            cpu: cpu.clamp(0.0, 1.0),
            gpu: g.map(|g| g.0),
            ram: if total > 0.0 { used / total } else { 0.0 },
            ram_used: used,
            ram_total: total,
            temp: None,
            gpu_temp: g.and_then(|g| g.1),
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

pub fn batteries() -> Vec<Batt> {
    let mut s: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
    if unsafe { GetSystemPowerStatus(&mut s) } == 0 || s.BatteryFlag & 128 != 0 || s.BatteryLifePercent > 100 {
        return Vec::new();
    }
    vec![Batt {
        name: "Equipo".into(),
        level: s.BatteryLifePercent as f32 / 100.0,
        charging: s.BatteryFlag & 8 != 0 || s.ACLineStatus == 1,
        kind: BattKind::System,
    }]
}

// ---------------------------------------------------------------- music (media sessions)
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session, GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};

fn player_name(app_id: &str) -> String {
    // "Spotify.exe", "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify", "Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic"
    let s = app_id.rsplit('!').next().unwrap_or(app_id);
    let s = s.trim_end_matches(".exe").trim_end_matches(".EXE");
    let s = s.rsplit('.').next().unwrap_or(s);
    match s.to_lowercase().as_str() {
        "zunemusic" => "Reproductor multimedia".into(),
        "msedge" => "Microsoft Edge".into(),
        "chrome" => "Google Chrome".into(),
        "firefox" | "308046b0af4a39cb" => "Firefox".into(),
        _ => s.to_string(),
    }
}

fn session_info(s: &Session) -> windows::core::Result<Music> {
    let props = s.TryGetMediaPropertiesAsync()?.get()?;
    let info = s.GetPlaybackInfo()?;
    let tl = s.GetTimelineProperties()?;
    let title = props.Title()?.to_string();
    let artist = props.Artist()?.to_string();
    let album = props.AlbumTitle()?.to_string();
    let len = tl.EndTime()?.Duration as f64 / 1e7 - tl.StartTime()?.Duration as f64 / 1e7;
    let pos = tl.Position()?.Duration as f64 / 1e7;
    let id = s.SourceAppUserModelId()?.to_string();
    Ok(Music {
        bus: id.clone(),
        player: player_name(&id),
        art: format!("{title}|{artist}|{album}"),
        title,
        artist,
        album,
        playing: info.PlaybackStatus()? == Status::Playing,
        length: len.max(0.0),
        position: (pos / 5.0).floor() * 5.0,
    })
}

fn thumbnail(s: &Session) -> Option<Vec<u8>> {
    use windows::Storage::Streams::DataReader;
    let props = s.TryGetMediaPropertiesAsync().ok()?.get().ok()?;
    let stream = props.Thumbnail().ok()?.OpenReadAsync().ok()?.get().ok()?;
    let size = stream.Size().ok()? as u32;
    if size == 0 || size > 16 << 20 {
        return None;
    }
    let reader = DataReader::CreateDataReader(&stream).ok()?;
    reader.LoadAsync(size).ok()?.get().ok()?;
    let mut buf = vec![0u8; size as usize];
    reader.ReadBytes(&mut buf).ok()?;
    Some(buf)
}

pub fn music_loop(tx: Tx, rx: mpsc::Receiver<MusicCmd>) {
    unsafe {
        windows_sys::Win32::System::Com::CoInitializeEx(std::ptr::null(), windows_sys::Win32::System::Com::COINIT_MULTITHREADED as u32);
    }
    let mgr = loop {
        match Manager::RequestAsync().and_then(|op| op.get()) {
            Ok(m) => break m,
            Err(e) => {
                log(&format!("sesiones multimedia: {e}"));
                std::thread::sleep(Duration::from_secs(30));
            }
        }
    };
    let mut last: Option<Music> = None;
    let mut last_art = String::new();
    loop {
        let session = mgr.GetCurrentSession().ok();
        let m = session.as_ref().and_then(|s| session_info(s).ok()).filter(|m| !m.title.is_empty());
        if m != last {
            match (&m, &session) {
                (Some(mm), Some(s)) if mm.art != last_art => {
                    last_art = mm.art.clone();
                    // the thumbnail often arrives a moment after the title
                    std::thread::sleep(Duration::from_millis(300));
                    let t = tx.clone();
                    send_art(t, thumbnail(s));
                }
                (None, _) if !last_art.is_empty() => {
                    last_art.clear();
                    let _ = tx.send(Msg::ArtColor(None));
                }
                _ => {}
            }
            last = m.clone();
            if tx.send(Msg::Music(m)).is_err() {
                return;
            }
        }
        match rx.recv_timeout(Duration::from_millis(1000)) {
            Ok(cmd) => {
                if let Some(s) = &session {
                    let r = match cmd {
                        MusicCmd::PlayPause => s.TryTogglePlayPauseAsync().and_then(|o| o.get()),
                        MusicCmd::Next => s.TrySkipNextAsync().and_then(|o| o.get()),
                        MusicCmd::Prev => s.TrySkipPreviousAsync().and_then(|o| o.get()),
                    };
                    if let Err(e) = r {
                        log(&format!("control multimedia: {e}"));
                    }
                }
                std::thread::sleep(Duration::from_millis(200));
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(_) => return,
        }
    }
}
