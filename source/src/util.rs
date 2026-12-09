use std::path::PathBuf;

pub type Col = [f32; 4];

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Rect { x, y, w, h }
    }
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && py >= self.y && px < self.x + self.w && py < self.y + self.h
    }
    pub fn inset(&self, d: f32) -> Rect {
        Rect::new(self.x + d, self.y + d, self.w - 2.0 * d, self.h - 2.0 * d)
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    pub fn cx(&self) -> f32 {
        self.x + self.w * 0.5
    }
    pub fn cy(&self) -> f32 {
        self.y + self.h * 0.5
    }
    /// true if the rects overlap once both are grown by `gap`/2.
    pub fn overlaps(&self, o: &Rect, gap: f32) -> bool {
        self.x < o.right() + gap && o.x < self.right() + gap && self.y < o.bottom() + gap && o.y < self.bottom() + gap
    }
}

pub fn rgb(hex: u32) -> Col {
    rgba(hex, 1.0)
}

pub fn rgba(hex: u32, a: f32) -> Col {
    [
        ((hex >> 16) & 0xff) as f32 / 255.0,
        ((hex >> 8) & 0xff) as f32 / 255.0,
        (hex & 0xff) as f32 / 255.0,
        a,
    ]
}

pub fn alpha(c: Col, a: f32) -> Col {
    [c[0], c[1], c[2], c[3] * a]
}

pub fn mix(a: Col, b: Col, t: f32) -> Col {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
        a[3] + (b[3] - a[3]) * t,
    ]
}

pub const WHITE: Col = [1.0, 1.0, 1.0, 1.0];
pub const BLACK: Col = [0.0, 0.0, 0.0, 1.0];

pub fn home() -> PathBuf {
    #[cfg(windows)]
    let v = std::env::var_os("USERPROFILE");
    #[cfg(not(windows))]
    let v = std::env::var_os("HOME");
    v.map(PathBuf::from).unwrap_or_else(std::env::temp_dir)
}

/// Test override: keeps settings, caches and the control file under one folder.
fn test_home() -> Option<PathBuf> {
    std::env::var_os("VITRINA_HOME").map(PathBuf::from)
}

/// Settings and the user's text files: ~/.config/vitrina or %APPDATA%\Vitrina.
pub fn config_dir() -> PathBuf {
    if let Some(h) = test_home() {
        return h.join("config");
    }
    #[cfg(windows)]
    {
        std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| home().join("AppData/Roaming")).join("Vitrina")
    }
    #[cfg(not(windows))]
    {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| home().join(".config"));
        base.join("vitrina")
    }
}

/// Disposable data (weather and AI usage caches): ~/.cache/vitrina or %LOCALAPPDATA%\Vitrina\cache.
pub fn cache_dir() -> PathBuf {
    if let Some(h) = test_home() {
        return h.join("cache");
    }
    #[cfg(windows)]
    {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|| home().join("AppData/Local")).join("Vitrina").join("cache")
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| home().join(".cache"))
            .join("vitrina")
    }
}

pub fn runtime_dir() -> PathBuf {
    if let Some(h) = test_home() {
        return h.join("run");
    }
    #[cfg(windows)]
    {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("Vitrina")
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir)
    }
}

/// Starts a program without waiting for it (and without keeping it as our child for long).
pub fn spawn(cmd: &str, args: &[&str]) {
    let mut c = std::process::Command::new(cmd);
    c.args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    match c.spawn() {
        Ok(mut child) => {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
        Err(e) => log(&format!("no se pudo lanzar {cmd}: {e}")),
    }
}

/// Opens a file with the user's default application.
pub fn open_path(p: &std::path::Path) {
    #[cfg(windows)]
    {
        crate::plat::shell_open(&p.to_string_lossy());
    }
    #[cfg(not(windows))]
    {
        spawn("xdg-open", &[&p.to_string_lossy()]);
    }
}

/// Launches a desktop app by its Linux name, mapped to the Windows equivalent there.
pub fn launch(cmd: &str, args: &[&str]) {
    #[cfg(windows)]
    {
        let _ = args;
        let target = match cmd {
            "plasma-systemmonitor" => "taskmgr.exe",
            other => other,
        };
        crate::plat::shell_open(target);
    }
    #[cfg(not(windows))]
    {
        spawn(cmd, args);
    }
}

pub fn log(s: &str) {
    let line = format!("[vitrina] {} {s}", chrono::Local::now().format("%H:%M:%S"));
    eprintln!("{line}");
    // the Windows build has no console: keep a small log file next to the settings
    #[cfg(windows)]
    {
        use std::io::Write;
        let p = runtime_dir().join("vitrina.log");
        if std::fs::metadata(&p).map(|m| m.len() > 512 * 1024).unwrap_or(false) {
            let _ = std::fs::rename(&p, runtime_dir().join("vitrina.old.log"));
        }
        let _ = std::fs::create_dir_all(runtime_dir());
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
            let _ = writeln!(f, "{line}");
        }
    }
}

/// Lowercase and strip common Spanish accents, for search matching.
pub fn fold(s: &str) -> String {
    s.chars()
        .flat_map(|c| c.to_lowercase())
        .map(|c| match c {
            'á' | 'à' | 'ä' | 'â' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            c => c,
        })
        .collect()
}

pub const DIAS: [&str; 7] = ["lunes", "martes", "miércoles", "jueves", "viernes", "sábado", "domingo"];
pub const DIAS_CORTOS: [&str; 7] = ["lun", "mar", "mié", "jue", "vie", "sáb", "dom"];
pub const DIAS_LETRA: [&str; 7] = ["L", "M", "X", "J", "V", "S", "D"];
pub const MESES: [&str; 12] = [
    "enero", "febrero", "marzo", "abril", "mayo", "junio", "julio", "agosto", "septiembre", "octubre", "noviembre",
    "diciembre",
];

pub fn cap(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// Unpredictable 64-bit value (seeded by the OS through std's hasher keys).
pub fn random_u64() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
    h.finish()
}
