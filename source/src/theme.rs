//! macOS-like light/dark palettes; "auto" follows the KDE colour scheme.
use crate::util::{rgb, rgba, Col};

#[derive(Clone, Copy, Debug)]
pub struct Theme {
    pub dark: bool,
    pub bg: Col,
    pub bg_glass: Col,
    pub fill: Col,
    pub text: Col,
    pub text2: Col,
    pub text3: Col,
    pub sep: Col,
    pub blue: Col,
    pub red: Col,
    pub orange: Col,
    pub yellow: Col,
    pub green: Col,
    pub purple: Col,
    pub teal: Col,
    pub menu_bg: Col,
    pub panel_bg: Col,
    pub shadow: Col,
}

impl Theme {
    pub fn light() -> Theme {
        Theme {
            dark: false,
            bg: rgb(0xFFFFFF),
            bg_glass: rgba(0xF6F6F6, 0.62),
            fill: rgba(0x787880, 0.16),
            text: rgb(0x000000),
            text2: rgba(0x3C3C43, 0.62),
            text3: rgba(0x3C3C43, 0.32),
            sep: rgba(0x3C3C43, 0.18),
            blue: rgb(0x007AFF),
            red: rgb(0xFF3B30),
            orange: rgb(0xFF9500),
            yellow: rgb(0xFFCC00),
            green: rgb(0x34C759),
            purple: rgb(0xAF52DE),
            teal: rgb(0x30B0C7),
            menu_bg: rgba(0xF2F2F2, 0.94),
            panel_bg: rgba(0xECECEC, 0.985),
            shadow: rgba(0x000000, 0.20),
        }
    }
    pub fn dark() -> Theme {
        Theme {
            dark: true,
            bg: rgb(0x1E1E1E),
            bg_glass: rgba(0x262626, 0.58),
            fill: rgba(0x787880, 0.32),
            text: rgb(0xFFFFFF),
            text2: rgba(0xEBEBF5, 0.62),
            text3: rgba(0xEBEBF5, 0.30),
            sep: rgba(0xFFFFFF, 0.14),
            blue: rgb(0x0A84FF),
            red: rgb(0xFF453A),
            orange: rgb(0xFF9F0A),
            yellow: rgb(0xFFD60A),
            green: rgb(0x30D158),
            purple: rgb(0xBF5AF2),
            teal: rgb(0x40C8E0),
            menu_bg: rgba(0x2A2A2C, 0.94),
            panel_bg: rgba(0x232325, 0.985),
            shadow: rgba(0x000000, 0.38),
        }
    }

    /// Content colours on Liquid Glass: white in several opacities, whatever the appearance
    /// (`dark` only darkens the glass itself).
    pub fn glass(dark: bool) -> Theme {
        let w = |a: f32| rgba(0xFFFFFF, a);
        Theme {
            dark,
            fill: w(0.14),
            text: w(1.0),
            text2: w(0.74),
            text3: w(0.52),
            sep: w(0.2),
            blue: w(1.0),
            red: w(1.0),
            orange: w(1.0),
            yellow: w(1.0),
            green: w(1.0),
            purple: w(1.0),
            teal: w(1.0),
            ..Theme::dark()
        }
    }

    pub fn glass_ref(dark: bool) -> &'static Theme {
        use std::sync::OnceLock;
        static T: [OnceLock<Theme>; 2] = [OnceLock::new(), OnceLock::new()];
        T[dark as usize].get_or_init(|| Theme::glass(dark))
    }

    pub fn resolve(mode: &str) -> Theme {
        match mode {
            "claro" => Theme::light(),
            "oscuro" => Theme::dark(),
            _ => {
                if system_is_dark() {
                    Theme::dark()
                } else {
                    Theme::light()
                }
            }
        }
    }
}

/// File whose changes may flip the system colour scheme (None: poll `system_is_dark`).
pub fn watch_path() -> Option<std::path::PathBuf> {
    #[cfg(windows)]
    {
        None
    }
    #[cfg(not(windows))]
    {
        Some(crate::util::home().join(".config/kdeglobals"))
    }
}

/// Windows: "Choose your app mode" (AppsUseLightTheme = 0 means dark).
#[cfg(windows)]
pub fn system_is_dark() -> bool {
    crate::plat::reg_dword(
        r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
        "AppsUseLightTheme",
    )
    .map(|v| v == 0)
    .unwrap_or(false)
}

/// Reads the window background colour of the KDE colour scheme.
#[cfg(not(windows))]
pub fn system_is_dark() -> bool {
    let Some(p) = watch_path() else { return false };
    let Ok(s) = std::fs::read_to_string(p) else {
        return false;
    };
    let mut in_window = false;
    for line in s.lines() {
        let l = line.trim();
        if l.starts_with('[') {
            in_window = l == "[Colors:Window]";
            continue;
        }
        if in_window {
            if let Some(v) = l.strip_prefix("BackgroundNormal=") {
                let c: Vec<f32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
                if c.len() >= 3 {
                    let lum = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
                    return lum < 128.0;
                }
            }
        }
    }
    // Plasma 6 default (Breeze) is light; Breeze Dark always writes its colours.
    false
}
