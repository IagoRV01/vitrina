//! Windows system sources: CPU/RAM from kernel32, the system battery, and the media session
//! (GSMTC) for music. GPUs and drives: `hw_win.rs`.
use crate::data::{send_art, Batt, BattKind, Msg, Music, MusicCmd};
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

pub fn cpu_times() -> Option<(u64, u64)> {
    let (mut i, mut k, mut u) = (FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 }, FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 }, FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 });
    if unsafe { GetSystemTimes(&mut i, &mut k, &mut u) } == 0 {
        return None;
    }
    // kernel time includes idle time
    Some((ft(&i), ft(&k) + ft(&u)))
}

pub fn mem() -> (f32, f32) {
    let mut m: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    if unsafe { GlobalMemoryStatusEx(&mut m) } == 0 {
        return (0.0, 0.0);
    }
    let gb = 1024.0 * 1024.0 * 1024.0;
    ((m.ullTotalPhys - m.ullAvailPhys) as f32 / gb, m.ullTotalPhys as f32 / gb)
}

/// Windows has no public API for it (every monitoring tool installs a kernel driver).
pub fn cpu_temp() -> Option<f32> {
    None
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
