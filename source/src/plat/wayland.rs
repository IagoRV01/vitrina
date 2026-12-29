//! Wayland back-end: two full-screen wlr-layer-shell surfaces (desktop layer + overlay),
//! KWin blur, seat (pointer/keyboard) and the calloop event loop.
use crate::app::{App, Cursor, Key, Mode, Which, BTN_LEFT, BTN_RIGHT};
use crate::data::Msg;
use crate::draw::Painter;
use crate::gpu::Canvas;
use crate::util::{log, Rect};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, Region},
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
use std::time::{Duration, Instant};
use wayland_client::{
    globals::registry_queue_init,
    protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_surface},
    Connection, Dispatch, Proxy, QueueHandle,
};
use wayland_protocols_plasma::blur::client::{org_kde_kwin_blur, org_kde_kwin_blur_manager};

pub type Tx = channel::Sender<Msg>;

pub struct Surf {
    // canvas first: it must be dropped before the wl_surface it renders to
    pub canvas: Option<Canvas>,
    pub blur: Option<org_kde_kwin_blur::OrgKdeKwinBlur>,
    pub blur_rects: Vec<(Rect, f32)>,
    pub layer: LayerSurface,
    pub w: u32,
    pub h: u32,
    pub scale: f32,
    /// a frame callback is outstanding: the compositor has not shown the last frame yet
    /// (it never answers while the surface is covered, so hidden widgets cost nothing)
    pub frame_pending: Option<Instant>,
}

/// The compositor scales the surface: the widgets are moved to fit, never shrunk.
pub const MIN_ZOOM: f32 = 1.0;

pub struct Plat {
    pub conn: Connection,
    pub qh: QueueHandle<App>,
    pub registry_state: RegistryState,
    pub output_state: OutputState,
    pub seat_state: SeatState,
    pub compositor: CompositorState,
    pub layer_shell: LayerShell,
    pub shm: Shm,
    pub blur_mgr: Option<org_kde_kwin_blur_manager::OrgKdeKwinBlurManager>,
    pub pointer: Option<ThemedPointer>,
    pub keyboard: Option<wl_keyboard::WlKeyboard>,
    /// settings time stamp, picture and size of the wallpaper last sent to the glass
    pub wall_stamp: Option<(Option<std::time::SystemTime>, bool, u32, u32)>,
    pub wall_key: Option<(std::path::PathBuf, u32, u32, u32)>,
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
    let plat = Plat {
        conn: conn.clone(),
        qh: qh.clone(),
        registry_state: RegistryState::new(&globals),
        output_state: OutputState::new(&globals, &qh),
        seat_state: SeatState::new(&globals, &qh),
        compositor,
        layer_shell,
        shm,
        blur_mgr,
        pointer: None,
        keyboard: None,
        wall_stamp: None,
        wall_key: None,
    };
    let mut app = App::new(plat, tx, open_editor);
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
    fn make_surf(&mut self, layer: Layer, kb: KeyboardInteractivity, ns: &str) -> Surf {
        let surface = self.plat.compositor.create_surface(&self.plat.qh);
        let ls = self.plat.layer_shell.create_layer_surface(&self.plat.qh, surface, layer, Some(ns), None);
        ls.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
        ls.set_exclusive_zone(-1);
        ls.set_keyboard_interactivity(kb);
        ls.set_size(0, 0);
        ls.commit();
        Surf { canvas: None, blur: None, blur_rects: Vec::new(), layer: ls, w: 0, h: 0, scale: 1.0, frame_pending: None }
    }

    fn which(&self, s: &wl_surface::WlSurface) -> Which {
        if self.desk.as_ref().map(|d| d.layer.wl_surface() == s).unwrap_or(false) {
            Which::Desk
        } else if self.over.as_ref().map(|d| d.layer.wl_surface() == s).unwrap_or(false) {
            Which::Over
        } else {
            Which::None
        }
    }

    pub fn set_cursor(&mut self, c: Cursor) {
        if self.cursor == Some(c) {
            return;
        }
        let icon = match c {
            Cursor::Default => CursorIcon::Default,
            Cursor::Pointer => CursorIcon::Pointer,
            Cursor::Text => CursorIcon::Text,
            Cursor::Grabbing => CursorIcon::Grabbing,
        };
        if let Some(p) = &self.plat.pointer {
            if p.set_cursor(&self.plat.conn, icon).is_ok() {
                self.cursor = Some(c);
            }
        }
    }

    fn configure_surf(&mut self, which: Which, w: u32, h: u32) {
        if which == Which::Desk {
            self.fit_widgets((w, h));
        }
        let display = self.plat.conn.backend().display_ptr() as *mut std::ffi::c_void;
        let Some(s) = (match which {
            Which::Desk => self.desk.as_mut(),
            Which::Over => self.over.as_mut(),
            Which::None => None,
        }) else {
            return;
        };
        s.w = w;
        s.h = h;
        let (pw, ph) = ((w as f32 * s.scale) as u32, (h as f32 * s.scale) as u32);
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
            Which::Desk => self.desk_ready(),
            Which::Over => {
                self.over_dirty = true;
                self.region_dirty = true;
            }
            Which::None => {}
        }
    }

    pub fn fake_screen(&mut self, _w: i32, _h: i32, _dpi: u32) {}

    /// Creates or drops the overlay surface for the current mode.
    pub fn plat_mode_changed(&mut self) {
        let kb = match &self.mode {
            Mode::Normal => None,
            Mode::Menu(_) => Some(KeyboardInteractivity::OnDemand),
            Mode::Edit | Mode::Settings(_) => Some(KeyboardInteractivity::Exclusive),
        };
        match kb {
            None => self.over = None,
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
    }

    /// Recreates the desktop layer after the compositor closed it (output hot-plug…).
    pub fn plat_tick(&mut self) {
        if self.desk.is_none() && self.desk_retry.map(|t| Instant::now() >= t).unwrap_or(false) {
            self.desk_retry = None;
            self.desk = Some(self.make_surf(Layer::Bottom, KeyboardInteractivity::None, "vitrina"));
        }
        if self.cfg.vidrio {
            self.check_wallpaper();
        }
    }

    /// Loads the wallpaper for the glass, again whenever the desktop settings change.
    fn check_wallpaper(&mut self) {
        let Some((w, h)) = self.desk.as_ref().map(|d| (d.w, d.h)).filter(|d| d.0 > 0) else { return };
        let mt = std::fs::metadata(crate::wallpaper::plasma_config()).and_then(|m| m.modified()).ok();
        let stamp = Some((mt, self.theme.dark, w, h));
        if self.plat.wall_stamp == stamp {
            return;
        }
        self.plat.wall_stamp = stamp;
        let found = crate::wallpaper::find(self.theme.dark);
        let key = found.map(|(p, f)| (p, f, w, h));
        if key == self.plat.wall_key {
            return;
        }
        self.plat.wall_key = key.clone();
        let Some((path, fill, w, h)) = key else {
            log("fondo de pantalla no legible: el vidrio usa el desenfoque del compositor");
            self.images.remove(&crate::data::IMG_WALL);
            self.region_dirty = true;
            return;
        };
        let tx = self.tx.clone();
        std::thread::spawn(move || match crate::wallpaper::render(&path, fill, w, h) {
            Some(img) => {
                let _ = tx.send(Msg::Image { id: crate::data::IMG_WALL, w: img.width(), h: img.height(), rgba: img.into_raw() });
            }
            None => log(&format!("no se pudo leer el fondo {}", path.display())),
        });
    }

    /// `ctl layer top|bottom`: lift the widgets above the windows (for screenshots in tests).
    pub fn set_desk_top(&mut self, top: bool) {
        if let Some(d) = &self.desk {
            d.layer.set_layer(if top { Layer::Top } else { Layer::Bottom });
            d.layer.wl_surface().commit();
        }
        self.desk_dirty = true;
    }

    /// `ctl shot desk|over FILE.png`: the surface drawn off-screen over the wallpaper.
    pub fn shot(&mut self, which: Which, path: &str) -> Result<(), String> {
        let (w, h, px) = self.render_pixels(which).ok_or("no hay superficie")?;
        let mut out = crate::wallpaper::find(self.theme.dark)
            .and_then(|(p, f)| crate::wallpaper::render(&p, f, w, h))
            .unwrap_or_else(|| image::RgbaImage::from_pixel(w, h, image::Rgba([90, 110, 140, 255])));
        for (o, b) in out.pixels_mut().zip(px.chunks_exact(4)) {
            let k = 1.0 - b[3] as f32 / 255.0;
            for (i, s) in [b[2], b[1], b[0]].iter().enumerate() {
                o[i] = (*s as f32 + o[i] as f32 * k).round().min(255.0) as u8;
            }
        }
        out.save(path).map_err(|e| e.to_string())
    }

    /// Hands a drawn frame to the compositor.
    pub fn present(&mut self, which: Which, p: &mut Painter) {
        let qh = self.plat.qh.clone();
        let surf = match which {
            Which::Desk => self.desk.as_mut(),
            _ => self.over.as_mut(),
        };
        if let Some(s) = surf {
            if let Some(c) = s.canvas.as_mut() {
                let ws = s.layer.wl_surface().clone();
                ws.frame(&qh, ws.clone());
                s.frame_pending = Some(Instant::now());
                self.gpu.render(c, p, None);
            }
        }
    }

    /// Input region of the desktop layer = the widgets; blur regions for the glass look.
    pub fn update_regions(&mut self) {
        let rects: Vec<Rect> = if matches!(self.mode, Mode::Edit) {
            Vec::new()
        } else {
            self.cfg.widgets.iter().map(|w| self.wrect(w)).collect()
        };
        if let Some(d) = &self.desk {
            if let Ok(region) = Region::new(&self.plat.compositor) {
                for r in &rects {
                    region.add(r.x as i32, r.y as i32, r.w as i32, r.h as i32);
                }
                d.layer.wl_surface().set_input_region(Some(region.wl_region()));
            }
        }
        // blur behind translucent widgets (desk) and panels (overlay)
        let desk_blur = self.glass_rects();
        let over_blur = self.overlay_blur_rects();
        self.apply_blur(Which::Desk, &desk_blur);
        self.apply_blur(Which::Over, &over_blur);
    }

    fn apply_blur(&mut self, which: Which, rects: &[(Rect, f32)]) {
        let Some(mgr) = self.plat.blur_mgr.clone() else {
            return;
        };
        let qh = self.plat.qh.clone();
        let comp_region = if rects.is_empty() { None } else { Region::new(&self.plat.compositor).ok() };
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
fn add_rounded(region: &Region, r: Rect, rad: f32) {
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

fn key_of(sym: Keysym) -> Key {
    if sym == Keysym::Escape {
        Key::Escape
    } else if sym == Keysym::Return || sym == Keysym::KP_Enter {
        Key::Enter
    } else if sym == Keysym::BackSpace {
        Key::Backspace
    } else {
        Key::Other
    }
}

// ---------------------------------------------------------------- handlers
impl CompositorHandler for App {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, surface: &wl_surface::WlSurface, new_factor: i32) {
        let which = self.which(surface);
        let (w, h) = if let Some(s) = self.surf_mut(which) {
            s.scale = new_factor.max(1) as f32;
            s.layer.wl_surface().set_buffer_scale(new_factor.max(1));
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
        &mut self.plat.output_state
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
        &mut self.plat.seat_state
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
    fn new_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat, capability: Capability) {
        if capability == Capability::Keyboard && self.plat.keyboard.is_none() {
            match self.plat.seat_state.get_keyboard(qh, &seat, None) {
                Ok(k) => self.plat.keyboard = Some(k),
                Err(e) => log(&format!("teclado: {e}")),
            }
        }
        if capability == Capability::Pointer && self.plat.pointer.is_none() {
            let surface = self.plat.compositor.create_surface(qh);
            match self.plat.seat_state.get_pointer_with_theme(qh, &seat, self.plat.shm.wl_shm(), surface, ThemeSpec::default()) {
                Ok(p) => self.plat.pointer = Some(p),
                Err(e) => log(&format!("puntero: {e}")),
            }
        }
    }
    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat, capability: Capability) {
        if capability == Capability::Keyboard {
            if let Some(k) = self.plat.keyboard.take() {
                k.release();
            }
        }
        if capability == Capability::Pointer {
            self.plat.pointer = None;
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl KeyboardHandler for App {
    fn enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: &wl_surface::WlSurface, _: u32, _: &[u32], _: &[Keysym]) {}
    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: &wl_surface::WlSurface, _: u32) {}
    fn press_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, event: KeyEvent) {
        self.on_key(key_of(event.keysym), event.utf8.clone());
    }
    fn release_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, _: KeyEvent) {}
    fn repeat_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, event: KeyEvent) {
        self.on_key(key_of(event.keysym), event.utf8.clone());
    }
    fn update_modifiers(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, _: Modifiers, _: RawModifiers, _: u32) {}
}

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
                    self.set_cursor(Cursor::Default);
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
        &mut self.plat.shm
    }
}

impl ProvidesRegistryState for App {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.plat.registry_state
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

// unused import guard for BTN constants on this platform (buttons arrive as evdev codes)
#[allow(dead_code)]
const _BTNS: (u32, u32) = (BTN_LEFT, BTN_RIGHT);
