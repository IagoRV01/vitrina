//! ~/.config/vitrina/config.toml and the plain-text data files the widgets show.
use crate::util::{config_dir, log};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Reloj,
    Calendario,
    Tiempo,
    Monitor,
    Baterias,
    Notas,
    Recordatorios,
    Musica,
    Fotos,
    Ia,
}

pub const KINDS: [Kind; 10] = [
    Kind::Reloj,
    Kind::Calendario,
    Kind::Tiempo,
    Kind::Monitor,
    Kind::Baterias,
    Kind::Notas,
    Kind::Recordatorios,
    Kind::Musica,
    Kind::Fotos,
    Kind::Ia,
];

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Size {
    Pequeno,
    Mediano,
    Grande,
}

impl Size {
    pub fn name(self) -> &'static str {
        match self {
            Size::Pequeno => "Pequeño",
            Size::Mediano => "Mediano",
            Size::Grande => "Grande",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Place {
    pub nombre: String,
    #[serde(default)]
    pub pais: String,
    #[serde(default)]
    pub region: String,
    #[serde(default)]
    pub lat: f64,
    #[serde(default)]
    pub lon: f64,
    pub zona: String,
}

impl Place {
    pub fn key(&self) -> String {
        format!("{:.3},{:.3}", self.lat, self.lon)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct WidgetCfg {
    pub id: u64,
    pub tipo: Kind,
    pub tam: Size,
    pub x: f32,
    pub y: f32,
    /// Weather: location override. Clocks: unused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lugar: Option<Place>,
    /// Clocks: cities shown (empty = local time).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lugares: Vec<Place>,
    /// Photos: which photo (changes every hour and on click).
    #[serde(default)]
    pub semilla: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Config {
    /// "auto", "claro" or "oscuro"
    #[serde(default = "auto")]
    pub apariencia: String,
    /// Translucent background with KWin blur
    #[serde(default)]
    pub vidrio: bool,
    #[serde(default)]
    pub ubicacion: Option<Place>,
    #[serde(default)]
    pub fotos_dir: Option<String>,
    /// `x`, `y` are where they are now; the places on each screen size are in `disposiciones`
    #[serde(default)]
    pub widgets: Vec<WidgetCfg>,
    /// arrangement for each screen size the user has arranged, the latest one first
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disposiciones: Vec<crate::layout::Disposicion>,
}

fn auto() -> String {
    "auto".into()
}

impl Default for Config {
    fn default() -> Self {
        Config { apariencia: auto(), vidrio: false, ubicacion: None, fotos_dir: None, widgets: Vec::new(), disposiciones: Vec::new() }
    }
}

pub fn path() -> std::path::PathBuf {
    config_dir().join("config.toml")
}

impl Config {
    pub fn load() -> (Config, bool) {
        match std::fs::read_to_string(path()) {
            Ok(s) => match toml::from_str::<Config>(&s) {
                Ok(c) => (c, false),
                Err(e) => {
                    log(&format!("config.toml no válido ({e}); se usa la configuración por defecto"));
                    let _ = std::fs::copy(path(), config_dir().join("config.toml.roto"));
                    (Config::first_run(), true)
                }
            },
            Err(_) => (Config::first_run(), true),
        }
    }

    fn first_run() -> Config {
        let s = 170.0;
        let g = 24.0;
        let x0 = 32.0;
        let y0 = 32.0;
        let mk = |id, tipo, tam, x, y| WidgetCfg { id, tipo, tam, x, y, lugar: None, lugares: Vec::new(), semilla: 0 };
        Config {
            widgets: vec![
                mk(1, Kind::Reloj, Size::Pequeno, x0, y0),
                mk(2, Kind::Calendario, Size::Pequeno, x0 + s + g, y0),
                mk(3, Kind::Tiempo, Size::Mediano, x0, y0 + s + g),
                mk(4, Kind::Monitor, Size::Pequeno, x0, y0 + 2.0 * (s + g)),
                mk(5, Kind::Recordatorios, Size::Pequeno, x0 + s + g, y0 + 2.0 * (s + g)),
            ],
            ..Default::default()
        }
    }

    pub fn save(&self) {
        let dir = config_dir();
        let _ = std::fs::create_dir_all(&dir);
        match toml::to_string_pretty(self) {
            Ok(s) => {
                let tmp = dir.join("config.toml.tmp");
                if std::fs::write(&tmp, s).is_ok() {
                    let _ = std::fs::rename(&tmp, path());
                }
            }
            Err(e) => log(&format!("no se pudo guardar la configuración: {e}")),
        }
    }

    pub fn next_id(&self) -> u64 {
        self.widgets.iter().map(|w| w.id).max().unwrap_or(0) + 1
    }
}

pub fn notes_path() -> std::path::PathBuf {
    config_dir().join("notas.md")
}
pub fn reminders_path() -> std::path::PathBuf {
    config_dir().join("recordatorios.md")
}
pub fn events_path() -> std::path::PathBuf {
    config_dir().join("eventos.txt")
}

/// Creates the sample data files the first time.
pub fn ensure_files() {
    let _ = std::fs::create_dir_all(config_dir());
    let write_new = |p: std::path::PathBuf, s: &str| {
        if !p.exists() {
            let _ = std::fs::write(p, s);
        }
    };
    write_new(
        notes_path(),
        "Bienvenido a Vitrina\nEsta nota está en ~/.config/vitrina/notas.md. Haz clic en el widget para editarla: \
         la primera línea es el título y el resto aparece debajo.\n\nPuedes separar varias notas con una línea que \
         solo tenga ---\n---\nIdeas\nWidgets de escritorio estilo macOS para Linux.\n",
    );
    write_new(
        reminders_path(),
        "- [ ] Arrastrar los widgets para ordenarlos\n- [ ] Clic derecho en un widget para cambiar su tamaño\n\
         - [ ] Cambiar la ciudad del tiempo (clic derecho → Editar)\n- [ ] Añadir más widgets desde «Editar widgets»\n",
    );
    write_new(
        events_path(),
        "# Eventos del widget Calendario, uno por línea:\n# AAAA-MM-DD HH:MM Título   (o AAAA-MM-DD Título para todo el día)\n\
         # MM-DD Título se repite cada año.\n12-24 Nochebuena\n12-31 Nochevieja\n01-06 Reyes\n",
    );
}
