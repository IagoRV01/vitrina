//! Wayland plumbing: layer-shell surfaces, seat (pointer/keyboard), event loop.
use crate::config::{Config, Kind, Place, Size};
use crate::data::{self, Data, Msg, Workers};
use crate::gpu::{Canvas, Gpu, ImgData};
use crate::text::TextSys;
use crate::theme::Theme;
use crate::util::log;
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_compositor, delegate_keyboard, delegate_layer, delegate_output, delegate_pointer, delegate_registry,
    delegate_seat, delegate_shm,
    output::{OutputHandler, OutputState},
    reexports::calloop::{channel, EventLoop},
    reexports::calloop_wayland_source::WaylandSource,
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers},
        pointer::{CursorIcon, PointerEvent, PointerEventKind, PointerHandler, ThemeSpec, ThemedPointer},
        Capability, SeatHandler, SeatState,
    },
    shell::{
        wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure},
        WaylandSurface,
    },
    shm::{Shm, ShmHandler},
};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use wayland_client::{
    globals::registry_queue_init,
    protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_surface},
    Connection, Dispatch, Proxy, QueueHandle,
};
use wayland_protocols_plasma::blur::client::{org_kde_kwin_blur, org_kde_kwin_blur_manager};

pub struct Surf {
    // canvas first: it must be dropped before the wl_surface it renders to
    pub canvas: Option<Canvas>,
    pub blur: Option<org_kde_kwin_blur::OrgKdeKwinBlur>,
    pub blur_rects: Vec<(crate::util::Rect, f32)>,
    pub layer: LayerSurface,
    pub w: u32,
    pub h: u32,
    pub scale: i32,
    /// a frame callback is outstanding: the compositor has not shown the last frame yet
    /// (it never answers while the surface is covered, so hidden widgets cost nothing)
    pub frame_pending: Option<std::time::Instant>,
}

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

pub struct App {
    pub conn: Connection,
    pub qh: QueueHandle<App>,
    pub registry_state: RegistryState,
    pub output_state: OutputState,
    pub seat_state: SeatState,
    pub compositor: CompositorState,
    pub layer_shell: LayerShell,
    pub shm: Shm,
    pub blur_mgr: Option<org_kde_kwin_blur_manager::OrgKdeKwinBlurManager>,
    pub over: Option<Surf>,
    pub desk: Option<Surf>,
    pub gpu: Gpu,
    pub text: Option<TextSys>,
    pub tmeas: TextSys,
    pub pointer: Option<ThemedPointer>,
    pub cursor: Option<CursorIcon>,
    pub keyboard: Option<wl_keyboard::WlKeyboard>,
    pub cfg: Config,
    pub theme: Theme,
    pub data: Data,
    pub images: HashMap<u64, ImgData>,
    pub img_gen: u64,
    pub tx: channel::Sender<Msg>,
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
}

pub fn run(open_editor: bool) {
    let conn = match Connection::connect_to_env() {
        Ok(c) => c,
        Err(e) => {
            log(&format!("no hay sesión Wayland: {e}"));
            std::process::exit(1);
        }
    };
    let (globals, queue) = registry_queue_init::<App>(&conn).expect("registro Wayland");
    let qh = queue.handle();
    let mut event_loop: EventLoop<App> = EventLoop::try_new().expect("calloop");
    let lh = event_loop.handle();
    WaylandSource::new(conn.clone(), queue).insert(lh.clone()).expect("fuente Wayland");
    let (tx, rx) = channel::channel::<Msg>();
    lh.insert_source(rx, |ev, _, app: &mut App| {
        if let channel::Event::Msg(m) = ev {
            app.on_msg(m);
        }
    })
    .expect("canal");
    if let Err(e) = crate::ipc::serve(tx.clone()) {
        log(&format!("control: {e}"));
        if e.contains("ya hay") {
            return;
        }
    }

    let compositor = CompositorState::bind(&globals, &qh).expect("wl_compositor");
    let layer_shell = match LayerShell::bind(&globals, &qh) {
        Ok(l) => l,
        Err(_) => {
            log("el compositor no soporta wlr-layer-shell (KDE Plasma, Hyprland, Sway, niri… sí lo soportan)");
            crate::ipc::cleanup();
            std::process::exit(2);
        }
    };
    let shm = Shm::bind(&globals, &qh).expect("wl_shm");
    let blur_mgr = globals.bind::<org_kde_kwin_blur_manager::OrgKdeKwinBlurManager, App, ()>(&qh, 1..=1, ()).ok();
    if blur_mgr.is_none() {
        log("sin org_kde_kwin_blur: el fondo de vidrio no tendrá desenfoque");
    }

    crate::config::ensure_files();
    let (cfg, fresh) = Config::load();
    if fresh {
        cfg.save();
    }
    let workers = data::start(tx.clone());
    let theme = Theme::resolve(&cfg.apariencia);
    let tsys = TextSys::new();
    let mut app = App {
        conn: conn.clone(),
        qh: qh.clone(),
        registry_state: RegistryState::new(&globals),
        output_state: OutputState::new(&globals, &qh),
        seat_state: SeatState::new(&globals, &qh),
        compositor,
        layer_shell,
        shm,
        blur_mgr,
        over: None,
        desk: None,
        gpu: Gpu::new(),
        tmeas: tsys.measurer(),
        text: Some(tsys),
        pointer: None,
        cursor: None,
        keyboard: None,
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
    };
    app.reload_files(true);
    if app.cfg.ubicacion.is_none() {
        data::resolve_default_place(tx.clone());
    }
    app.push_weather_places();
    app.desk = Some(app.make_surf(Layer::Bottom, KeyboardInteractivity::None, "vitrina"));

    while !app.exit {
        let now = chrono::Local::now();
        let ms = 1000 - now.timestamp_subsec_millis().min(999);
        if let Err(e) = event_loop.dispatch(Some(Duration::from_millis(ms as u64 + 3)), &mut app) {
            log(&format!("bucle de eventos: {e}"));
            break;
        }
        app.tick();
        app.flush();
    }
    crate::ipc::cleanup();
}

impl App {
    pub fn make_surf(&mut self, layer: Layer, kb: KeyboardInteractivity, ns: &str) -> Surf {
        let surface = self.compositor.create_surface(&self.qh);
        let ls = self.layer_shell.create_layer_surface(&self.qh, surface, layer, Some(ns), None);
        ls.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
        ls.set_exclusive_zone(-1);
        ls.set_keyboard_interactivity(kb);
        ls.set_size(0, 0);
        ls.commit();
        Surf { canvas: None, blur: None, blur_rects: Vec::new(), layer: ls, w: 0, h: 0, scale: 1, frame_pending: None }
    }

    pub fn which(&self, s: &wl_surface::WlSurface) -> Which {
        if self.desk.as_ref().map(|d| d.layer.wl_surface() == s).unwrap_or(false) {
            Which::Desk
        } else if self.over.as_ref().map(|d| d.layer.wl_surface() == s).unwrap_or(false) {
            Which::Over
        } else {
            Which::None
        }
    }

    pub fn surf_mut(&mut self, w: Which) -> Option<&mut Surf> {
        match w {
            Which::Desk => self.desk.as_mut(),
            Which::Over => self.over.as_mut(),
            Which::None => None,
        }
    }

    pub fn set_cursor(&mut self, icon: CursorIcon) {
        if self.cursor == Some(icon) {
            return;
        }
        if let Some(p) = &self.pointer {
            if p.set_cursor(&self.conn, icon).is_ok() {
                self.cursor = Some(icon);
            }
        }
    }

    fn configure_surf(&mut self, which: Which, w: u32, h: u32) {
        let display = self.conn.backend().display_ptr() as *mut std::ffi::c_void;
        let Some(s) = (match which {
            Which::Desk => self.desk.as_mut(),
            Which::Over => self.over.as_mut(),
            Which::None => None,
        }) else {
            return;
        };
        s.w = w;
        s.h = h;
        let (pw, ph) = (w * s.scale as u32, h * s.scale as u32);
        match &mut s.canvas {
            Some(c) => self.gpu.resize(c, pw, ph),
            None => {
                let sp = s.layer.wl_surface().id().as_ptr() as *mut std::ffi::c_void;
                s.canvas = unsafe { self.gpu.create_canvas(display, sp, pw, ph) };
                if s.canvas.is_none() {
                    log("no se pudo crear la superficie GPU");
                }
            }
        }
        match which {
            Which::Desk => {
                self.desk_dirty = true;
                self.region_dirty = true;
                if self.open_edit_when_ready {
                    self.open_edit_when_ready = false;
                    self.set_mode(Mode::Edit);
                }
            }
            Which::Over => {
                self.over_dirty = true;
                self.region_dirty = true;
            }
            Which::None => {}
        }
    }

    pub fn set_mode(&mut self, m: Mode) {
        let kb = match &m {
            Mode::Normal => None,
            Mode::Menu(_) => Some(KeyboardInteractivity::OnDemand),
            Mode::Edit | Mode::Settings(_) => Some(KeyboardInteractivity::Exclusive),
        };
        self.mode = m;
        self.press = None;
        self.drag = None;
        match kb {
            None => {
                self.over = None;
            }
            Some(k) => {
                if let Some(o) = &self.over {
                    o.layer.set_keyboard_interactivity(k);
                    o.layer.commit();
                } else {
                    let s = self.make_surf(Layer::Overlay, k, "vitrina-editor");
                    self.over = Some(s);
                }
            }
        }
        self.desk_dirty = true;
        self.over_dirty = true;
        self.region_dirty = true;
        self.cursor = None;
    }

    /// Input region of the desktop layer = the widgets; blur regions for the glass look.
    pub fn update_regions(&mut self) {
        use smithay_client_toolkit::compositor::Region;
        let rects: Vec<crate::util::Rect> = if matches!(self.mode, Mode::Edit) {
            Vec::new()
        } else {
            self.cfg.widgets.iter().map(|w| self.wrect(w)).collect()
        };
        let glass = self.cfg.vidrio;
        if let Some(d) = &self.desk {
            if let Ok(region) = Region::new(&self.compositor) {
                for r in &rects {
                    region.add(r.x as i32, r.y as i32, r.w as i32, r.h as i32);
                }
                d.layer.wl_surface().set_input_region(Some(region.wl_region()));
            }
        }
        // blur behind translucent widgets (desk) and panels (overlay)
        let desk_blur: Vec<(crate::util::Rect, f32)> = if glass {
            self.cfg
                .widgets
                .iter()
                .filter(|w| !matches!(w.tipo, Kind::Tiempo | Kind::Musica | Kind::Fotos) && !(w.tipo == Kind::Reloj && w.tam == Size::Pequeno))
                .map(|w| (self.wrect(w), crate::widgets::RADIUS))
                .filter(|_| !matches!(self.mode, Mode::Edit))
                .collect()
        } else {
            Vec::new()
        };
        let over_blur = self.overlay_blur_rects();
        self.apply_blur(Which::Desk, &desk_blur);
        self.apply_blur(Which::Over, &over_blur);
    }

    fn apply_blur(&mut self, which: Which, rects: &[(crate::util::Rect, f32)]) {
        use smithay_client_toolkit::compositor::Region;
        let Some(mgr) = self.blur_mgr.clone() else {
            return;
        };
        let qh = self.qh.clone();
        let comp_region = if rects.is_empty() { None } else { Region::new(&self.compositor).ok() };
        let Some(s) = self.surf_mut(which) else {
            return;
        };
        if s.blur_rects == rects {
            return;
        }
        s.blur_rects = rects.to_vec();
        // KWin only re-reads the blur region when a new blur object is created
        if let Some(old) = s.blur.take() {
            old.release();
        }
        match comp_region {
            None => mgr.unset(s.layer.wl_surface()),
            Some(region) => {
                for (r, rad) in rects {
                    add_rounded(&region, *r, *rad);
                }
                let b = mgr.create(s.layer.wl_surface(), &qh, ());
                b.set_region(Some(region.wl_region()));
                b.commit();
                s.blur = Some(b);
            }
        }
    }
}

/// Adds a rounded rectangle to a region as a stack of thin rectangles.
fn add_rounded(region: &smithay_client_toolkit::compositor::Region, r: crate::util::Rect, rad: f32) {
    let (x, y, w, h) = (r.x.round() as i32, r.y.round() as i32, r.w.round() as i32, r.h.round() as i32);
    let rad = (rad.round() as i32).min(w / 2).min(h / 2);
    let step = 2;
    let mut dy = 0;
    while dy < rad {
        let yy = (rad - dy) as f32 - step as f32 * 0.5;
        let inset = rad - ((rad * rad) as f32 - yy * yy).max(0.0).sqrt().round() as i32;
        region.add(x + inset, y + dy, w - 2 * inset, step);
        region.add(x + inset, y + h - dy - step, w - 2 * inset, step);
        dy += step;
    }
    region.add(x, y + rad, w, h - 2 * rad);
}

// ---------------------------------------------------------------- handlers
impl CompositorHandler for App {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, surface: &wl_surface::WlSurface, new_factor: i32) {
        let which = self.which(surface);
        let (w, h) = if let Some(s) = self.surf_mut(which) {
            s.scale = new_factor.max(1);
            s.layer.wl_surface().set_buffer_scale(s.scale);
            (s.w, s.h)
        } else {
            return;
        };
        if w > 0 {
            self.configure_surf(which, w, h);
        }
    }
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: wl_output::Transform) {}
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, surface: &wl_surface::WlSurface, _: u32) {
        let which = self.which(surface);
        if let Some(s) = self.surf_mut(which) {
            s.frame_pending = None;
        }
    }
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
}

impl OutputHandler for App {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {
        if self.desk.is_none() && self.desk_retry.is_some() {
            self.desk_retry = Some(Instant::now() + Duration::from_millis(500));
        }
    }
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl LayerShellHandler for App {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        match self.which(layer.wl_surface()) {
            Which::Desk => {
                log("el compositor cerró la capa del escritorio; se volverá a crear");
                self.desk = None;
                self.desk_retry = Some(Instant::now() + Duration::from_secs(3));
            }
            Which::Over => self.set_mode(Mode::Normal),
            Which::None => {}
        }
    }
    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface, configure: LayerSurfaceConfigure, _serial: u32) {
        let which = self.which(layer.wl_surface());
        let (mut w, mut h) = configure.new_size;
        if w == 0 || h == 0 {
            w = 1920;
            h = 1080;
        }
        self.configure_surf(which, w, h);
    }
}

impl SeatHandler for App {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
    fn new_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat, capability: Capability) {
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            match self.seat_state.get_keyboard(qh, &seat, None) {
                Ok(k) => self.keyboard = Some(k),
                Err(e) => log(&format!("teclado: {e}")),
            }
        }
        if capability == Capability::Pointer && self.pointer.is_none() {
            let surface = self.compositor.create_surface(qh);
            match self.seat_state.get_pointer_with_theme(qh, &seat, self.shm.wl_shm(), surface, ThemeSpec::default()) {
                Ok(p) => self.pointer = Some(p),
                Err(e) => log(&format!("puntero: {e}")),
            }
        }
    }
    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat, capability: Capability) {
        if capability == Capability::Keyboard {
            if let Some(k) = self.keyboard.take() {
                k.release();
            }
        }
        if capability == Capability::Pointer {
            self.pointer = None;
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl KeyboardHandler for App {
    fn enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: &wl_surface::WlSurface, _: u32, _: &[u32], _: &[Keysym]) {}
    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: &wl_surface::WlSurface, _: u32) {}
    fn press_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, event: KeyEvent) {
        self.on_key(event.keysym, event.utf8.clone());
    }
    fn release_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, _: KeyEvent) {}
    fn repeat_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, event: KeyEvent) {
        self.on_key(event.keysym, event.utf8.clone());
    }
    fn update_modifiers(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, _: Modifiers, _: RawModifiers, _: u32) {}
}

pub const BTN_LEFT: u32 = 0x110;
pub const BTN_RIGHT: u32 = 0x111;

impl PointerHandler for App {
    fn pointer_frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_pointer::WlPointer, events: &[PointerEvent]) {
        for ev in events {
            let which = self.which(&ev.surface);
            let (x, y) = (ev.position.0 as f32, ev.position.1 as f32);
            match ev.kind {
                PointerEventKind::Enter { .. } => {
                    self.cursor = None;
                    self.ptr_on = which;
                    self.ptr = (x, y);
                    self.set_cursor(CursorIcon::Default);
                    self.on_motion(which, x, y);
                }
                PointerEventKind::Leave { .. } => {
                    if self.ptr_on == which {
                        self.ptr_on = Which::None;
                    }
                }
                PointerEventKind::Motion { .. } => {
                    self.ptr = (x, y);
                    self.on_motion(which, x, y);
                }
                PointerEventKind::Press { button, .. } => self.on_press(which, button, x, y),
                PointerEventKind::Release { button, .. } => self.on_release(which, button, x, y),
                PointerEventKind::Axis { vertical, horizontal, .. } => {
                    let dy = if vertical.discrete != 0 { vertical.discrete as f32 * 40.0 } else { vertical.absolute as f32 * 2.0 };
                    let dx = if horizontal.discrete != 0 { horizontal.discrete as f32 * 40.0 } else { horizontal.absolute as f32 * 2.0 };
                    self.on_scroll(which, x, y, dx, dy);
                }
            }
        }
    }
}

impl ShmHandler for App {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for App {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState, SeatState];
}

impl Dispatch<org_kde_kwin_blur_manager::OrgKdeKwinBlurManager, ()> for App {
    fn event(
        _: &mut Self,
        _: &org_kde_kwin_blur_manager::OrgKdeKwinBlurManager,
        _: org_kde_kwin_blur_manager::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<org_kde_kwin_blur::OrgKdeKwinBlur, ()> for App {
    fn event(
        _: &mut Self,
        _: &org_kde_kwin_blur::OrgKdeKwinBlur,
        _: org_kde_kwin_blur::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_compositor!(App);
delegate_output!(App);
delegate_shm!(App);
delegate_seat!(App);
delegate_keyboard!(App);
delegate_pointer!(App);
delegate_layer!(App);
delegate_registry!(App);
