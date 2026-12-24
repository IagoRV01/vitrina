//! The wallpaper picture on Linux: KDE Plasma's settings, hyprpaper or swaybg. The glass
//! refracts it. Other wallpaper kinds (video, slideshow plug-ins) give None, and the
//! compositor's own blur is used instead.
use crate::util::home;
use std::path::{Path, PathBuf};

pub fn plasma_config() -> PathBuf {
    home().join(".config/plasma-org.kde.plasma.desktop-appletsrc")
}

/// (picture, Plasma fill mode: 0 stretch, 1 fit, 2 fill)
pub fn find(dark: bool) -> Option<(PathBuf, u32)> {
    plasma(dark).or_else(hyprpaper).or_else(swaybg)
}

fn plasma(dark: bool) -> Option<(PathBuf, u32)> {
    let s = std::fs::read_to_string(plasma_config()).ok()?;
    #[derive(Default, Clone)]
    struct Cont {
        id: String,
        screen0: bool,
        plugin: String,
        image: String,
        fill: Option<u32>,
    }
    let mut all: Vec<Cont> = Vec::new();
    let mut sec = String::new();
    for l in s.lines() {
        let l = l.trim();
        if l.starts_with('[') {
            sec = l.to_string();
            continue;
        }
        let Some(rest) = sec.strip_prefix("[Containments][") else { continue };
        let Some((id, tail)) = rest.split_once(']') else { continue };
        let Some((k, v)) = l.split_once('=') else { continue };
        if !all.iter().any(|c| c.id == id) {
            all.push(Cont { id: id.into(), ..Default::default() });
        }
        let c = all.iter_mut().find(|c| c.id == id).unwrap();
        match (tail, k) {
            ("", "lastScreen") => c.screen0 = v == "0",
            ("", "wallpaperplugin") => c.plugin = v.into(),
            ("[Wallpaper][org.kde.image][General]", "Image") => c.image = v.into(),
            ("[Wallpaper][org.kde.image][General]", "FillMode") => c.fill = v.parse().ok(),
            _ => {}
        }
    }
    // containments of old screens and activities stay in the file: the newest one wins
    let c = all.iter().rev().find(|c| c.screen0 && c.plugin == "org.kde.image" && !c.image.is_empty())?;
    let p = PathBuf::from(decode(c.image.strip_prefix("file://").unwrap_or(&c.image)));
    let p = if p.is_dir() { package_picture(&p, dark)? } else { p };
    p.is_file().then_some((p, c.fill.unwrap_or(2)))
}

/// Largest picture of a Plasma wallpaper package (contents/images/3840x2160.png…).
fn package_picture(dir: &Path, dark: bool) -> Option<PathBuf> {
    let c = dir.join("contents");
    let mut sets = vec![c.join("images")];
    if dark {
        sets.insert(0, c.join("images_dark"));
    }
    for d in sets {
        let best = std::fs::read_dir(d)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                let (w, h) = p.file_stem()?.to_str()?.split_once('x')?;
                let (w, h): (u64, u64) = (w.parse().ok()?, h.parse().ok()?);
                (w >= h).then_some((w * h, p))
            })
            .max();
        if let Some((_, p)) = best {
            return Some(p);
        }
    }
    None
}

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut o = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| s.get(i + 1..i + 3)).flatten().and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(v) => {
                o.push(v);
                i += 3;
            }
            None => {
                o.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&o).into_owned()
}

fn expand(p: &str) -> PathBuf {
    match p.trim().strip_prefix("~/") {
        Some(r) => home().join(r),
        None => PathBuf::from(p.trim()),
    }
}

fn hyprpaper() -> Option<(PathBuf, u32)> {
    let s = std::fs::read_to_string(home().join(".config/hypr/hyprpaper.conf")).ok()?;
    let l = s.lines().map(|l| l.trim()).find(|l| l.starts_with("wallpaper"))?;
    let p = expand(l.split_once('=')?.1.rsplit(',').next()?);
    p.is_file().then_some((p, 2))
}

fn swaybg() -> Option<(PathBuf, u32)> {
    for e in std::fs::read_dir("/proc").ok()?.flatten() {
        let Ok(cmd) = std::fs::read_to_string(e.path().join("cmdline")) else { continue };
        let args: Vec<&str> = cmd.split('\0').collect();
        if !args.first().map(|a| a.ends_with("swaybg")).unwrap_or(false) {
            continue;
        }
        let i = args.iter().position(|a| *a == "-i" || *a == "--image")?;
        let p = expand(args.get(i + 1)?);
        return p.is_file().then_some((p, 2));
    }
    None
}

/// The picture as it is shown on a w×h screen.
pub fn render(path: &Path, fill: u32, w: u32, h: u32) -> Option<image::RgbaImage> {
    use image::imageops::FilterType::Triangle;
    let img = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?.decode().ok()?;
    match fill {
        0 => Some(img.resize_exact(w, h, Triangle).to_rgba8()),
        1 => {
            let s = img.resize(w, h, Triangle).to_rgba8();
            let mut o = image::RgbaImage::from_pixel(w, h, image::Rgba([0, 0, 0, 255]));
            image::imageops::overlay(&mut o, &s, ((w - s.width()) / 2) as i64, ((h - s.height()) / 2) as i64);
            Some(o)
        }
        _ => Some(img.resize_to_fill(w, h, Triangle).to_rgba8()),
    }
}
