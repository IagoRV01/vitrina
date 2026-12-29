//! Platform-neutral application state. The windowing back-ends (Wayland layer-shell,
//! Win32 layered windows) live in plat/ and implement the few `plat_*` hooks used here.
use crate::config::{Config, Kind, Place, Size};
use crate::data::{self, Data, Workers};
use crate::gpu::{Gpu, ImgData};
use crate::text::TextSys;
use crate::theme::Theme;
pub use crate::plat::{Surf, Tx};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Which {
    None,
    Desk,
    Over,
}

pub enum Mode {
    Normal,
    Menu(MenuState),
    Edit,
    Settings(SettingsState),
}

pub struct MenuState {
    pub wid: Option<u64>,
    pub x: f32,
    pub y: f32,
    pub items: Vec<MenuItem>,
    pub hover: Option<usize>,
    pub from_edit: bool,
}

pub struct MenuItem {
    pub label: String,
    pub act: MenuAct,
    pub check: bool,
    pub sep: bool,
}

#[derive(Clone)]
pub enum MenuAct {
    Settings(u64),
    Size(u64, Size),
    Remove(u64),
    Edit,
    Glass,
    Theme,
    NextPhoto(u64),
    Open(PathBuf),
    Launch(&'static str),
    Refresh,
}

pub struct SettingsState {
    pub wid: u64,
    pub query: String,
    pub sent: String,
    pub results: Vec<Place>,
    pub slot: usize,
    pub seq: u64,
    pub last_key: Instant,
    pub searching: bool,
    pub hover: Option<usize>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Target {
    Widget(u64),
    Badge(u64),
    Preview(Kind, Size),
    Done,
    Category(Option<Kind>),
    Search,
    MenuItem(usize),
    Inside,
    Outside,
    SetResult(usize),
    SetSlot(usize),
}

pub struct Press {
    pub which: Which,
    pub btn: u32,
    pub x: f32,
    pub y: f32,
    pub target: Target,
    pub moved: bool,
    /// grab point inside the widget/preview, in widget logical units
    pub gx: f32,
    pub gy: f32,
}

pub struct Drag {
    pub id: Option<u64>,
    pub kind: Kind,
    pub size: Size,
    pub gx: f32,
    pub gy: f32,
    pub x: f32,
    pub y: f32,
}

/// Keys the UI cares about; text arrives separately as UTF-8.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Key {
    Escape,
    Enter,
    Backspace,
    Other,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Cursor {
    Default,
    Pointer,
    Text,
    Grabbing,
}

/// Linux evdev button codes; the Windows back-end maps its buttons to these.
pub const BTN_LEFT: u32 = 0x110;
pub const BTN_RIGHT: u32 = 0x111;

pub struct App {
    pub plat: crate::plat::Plat,
    // surfaces before the GPU: their canvases must be dropped first
    pub over: Option<Surf>,
    pub desk: Option<Surf>,
    pub gpu: Gpu,
    pub text: Option<TextSys>,
    pub tmeas: TextSys,
    pub cursor: Option<Cursor>,
    pub cfg: Config,
    pub theme: Theme,
    pub data: Data,
    pub images: HashMap<u64, ImgData>,
    pub img_gen: u64,
    pub tx: Tx,
    pub workers: Workers,
    pub mode: Mode,
    pub ptr: (f32, f32),
    pub ptr_on: Which,
    pub press: Option<Press>,
    pub drag: Option<Drag>,
    pub gal_cat: Option<Kind>,
    pub gal_scroll: f32,
    pub gal_query: String,
    pub desk_dirty: bool,
    pub over_dirty: bool,
    pub region_dirty: bool,
    pub exit: bool,
    pub last_sec: i64,
    pub last_min: i64,
    pub last_check: Instant,
    pub mtimes: HashMap<PathBuf, std::time::SystemTime>,
    pub photo_sent: HashMap<u64, (u64, u32, u32)>,
    pub open_edit_when_ready: bool,
    pub desk_retry: Option<Instant>,
    pub geo_seq: u64,
    pub dark_sys: bool,
    /// logical size of the work area the widgets are arranged for
    pub fitted: Option<(u32, u32)>,
    /// 1 unless the widgets have to shrink to fit (see `layout.rs`)
    pub zoom: f32,
    /// (widget, x, y) as `fit_widgets` left them, to notice what the user moves
    pub placed: Vec<(u64, f32, f32)>,
}

impl App {
    pub fn new(plat: crate::plat::Plat, tx: Tx, open_editor: bool) -> App {
        crate::config::ensure_files();
        let (cfg, fresh) = Config::load();
        if fresh {
            cfg.save();
        }
        let workers = data::start(tx.clone());
        let theme = Theme::resolve(&cfg.apariencia);
        let tsys = TextSys::new();
        let mut app = App {
            plat,
            over: None,
            desk: None,
            gpu: {
                let t = Instant::now();
                let g = Gpu::new();
                crate::util::log(&format!("GPU lista en {} ms", t.elapsed().as_millis()));
                g
            },
            tmeas: tsys.measurer(),
            text: Some(tsys),
            cursor: None,
            cfg,
            theme,
            data: Data::default(),
            images: HashMap::new(),
            img_gen: 0,
            tx: tx.clone(),
            workers,
            mode: Mode::Normal,
            ptr: (0.0, 0.0),
            ptr_on: Which::None,
            press: None,
            drag: None,
            gal_cat: None,
            gal_scroll: 0.0,
            gal_query: String::new(),
            desk_dirty: true,
            over_dirty: false,
            region_dirty: true,
            exit: false,
            last_sec: 0,
            last_min: 0,
            last_check: Instant::now() - Duration::from_secs(10),
            mtimes: HashMap::new(),
            photo_sent: HashMap::new(),
            open_edit_when_ready: open_editor,
            desk_retry: None,
            geo_seq: 0,
            dark_sys: crate::theme::system_is_dark(),
            fitted: None,
            zoom: 1.0,
            placed: Vec::new(),
        };
        app.reload_files(true);
        if app.cfg.ubicacion.is_none() {
            data::resolve_default_place(tx);
        }
        app.push_weather_places();
        app
    }

    pub fn surf_mut(&mut self, w: Which) -> Option<&mut Surf> {
        match w {
            Which::Desk => self.desk.as_mut(),
            Which::Over => self.over.as_mut(),
            Which::None => None,
        }
    }

    pub fn set_mode(&mut self, m: Mode) {
        self.mode = m;
        self.press = None;
        self.drag = None;
        self.plat_mode_changed();
        self.desk_dirty = true;
        self.over_dirty = true;
        self.region_dirty = true;
        self.cursor = None;
    }

    /// Rects (and corner radii) that get the frosted-glass look on the desktop layer.
    pub fn glass_rects(&self) -> Vec<(crate::util::Rect, f32)> {
        // with the wallpaper loaded the glass is drawn by us and needs no compositor blur
        if !self.cfg.vidrio || matches!(self.mode, Mode::Edit) || self.images.contains_key(&data::IMG_WALL) {
            return Vec::new();
        }
        self.cfg
            .widgets
            .iter()
            .filter(|w| crate::widgets::glass_card(w.tipo, w.tam))
            .map(|w| (self.wrect(w), crate::widgets::GLASS_RADIUS - 4.0))
            .collect()
    }

    /// Called once the desktop surface has its size.
    pub fn desk_ready(&mut self) {
        self.desk_dirty = true;
        self.region_dirty = true;
        if self.open_edit_when_ready {
            self.open_edit_when_ready = false;
            self.set_mode(Mode::Edit);
        }
    }
}
