//! Behaviour: modes (desktop, context menu, widget gallery, widget settings), input, layout and rendering.
use crate::app::*;
use crate::config::{self, Kind, Place, Size, WidgetCfg, KINDS};
use crate::data::{self, Msg, MusicCmd, PhotoReq};
use crate::draw::{Align, Glass, Painter};
use crate::gpu::ImgData;
use crate::icons;
use crate::text::{TextSys, W};
use crate::theme::Theme;
use crate::util::*;
use crate::widgets::{self, dims, Act, Ctx, GAP, SMALL};
use chrono::{Local, Timelike};
use std::time::{Duration, Instant};

const MENU_ITEM_H: f32 = 24.0;
const MENU_SEP_H: f32 = 9.0;
const MENU_PAD: f32 = 5.0;

pub struct GalLayout {
    pub panel: Rect,
    pub search: Rect,
    pub cats: Vec<(Rect, Option<Kind>)>,
    pub area: Rect,
    pub scale: f32,
    pub previews: Vec<(Rect, Kind, Size)>,
    pub content_w: f32,
    pub done: Rect,
}

pub struct SetLayout {
    pub panel: Rect,
    pub slots: Vec<Rect>,
    pub field: Rect,
    pub results: Vec<Rect>,
    pub done: Rect,
}

impl App {
    // ------------------------------------------------------------ geometry helpers
    pub fn screen(&self) -> (f32, f32) {
        match &self.desk {
            Some(d) if d.w > 0 => (d.w as f32, d.h as f32),
            _ => (1920.0, 1080.0),
        }
    }

    pub fn wrect(&self, w: &WidgetCfg) -> Rect {
        if let Some(d) = &self.drag {
            if d.id == Some(w.id) {
                let (ww, hh) = dims(w.tam);
                return Rect::new(d.x, d.y, ww, hh);
            }
        }
        let (ww, hh) = dims(w.tam);
        Rect::new(w.x, w.y, ww, hh)
    }

    fn widget_at(&self, x: f32, y: f32) -> Option<u64> {
        self.cfg.widgets.iter().rev().find(|w| self.wrect(w).contains(x, y)).map(|w| w.id)
    }

    fn widget(&self, id: u64) -> Option<&WidgetCfg> {
        self.cfg.widgets.iter().find(|w| w.id == id)
    }

    fn widget_mut(&mut self, id: u64) -> Option<&mut WidgetCfg> {
        self.cfg.widgets.iter_mut().find(|w| w.id == id)
    }

    pub fn ctx(&self) -> Ctx<'_> {
        // the glass refracts the wallpaper itself, so it needs the picture
        let wall = if self.cfg.vidrio && self.images.contains_key(&data::IMG_WALL) { Some(self.screen()) } else { None };
        let th = if self.cfg.vidrio { Theme::glass_ref(self.theme.dark) } else { &self.theme };
        Ctx { now: Local::now(), th, d: &self.data, cfg: &self.cfg, imgs: &self.images, glass: self.cfg.vidrio, wall }
    }

    fn tm(&self) -> &TextSys {
        &self.tmeas
    }

    // ------------------------------------------------------------ placement
    fn others(&self, skip: Option<u64>) -> Vec<Rect> {
        self.cfg.widgets.iter().filter(|w| Some(w.id) != skip).map(|w| {
            let (ww, hh) = dims(w.tam);
            Rect::new(w.x, w.y, ww, hh)
        }).collect()
    }

    fn free(&self, others: &[Rect], r: &Rect) -> bool {
        !others.iter().any(|o| o.overlaps(r, 7.0))
    }

    pub fn snap(&self, skip: Option<u64>, size: Size, x: f32, y: f32) -> (f32, f32) {
        let (w, h) = dims(size);
        let (sw, sh) = self.screen();
        let others = self.others(skip);
        let thr = 20.0;
        let pick = |v: f32, cands: Vec<f32>| -> f32 {
            let mut best = (thr, None);
            for c in cands {
                let d = (v - c).abs();
                if d < best.0 {
                    best = (d, Some(c));
                }
            }
            best.1.unwrap_or((v / 8.0).round() * 8.0)
        };
        let mut nx = pick(x, others.iter().flat_map(|o| [o.x, o.right() + GAP, o.x - w - GAP, o.right() - w]).chain([32.0]).collect());
        let mut ny = pick(y, others.iter().flat_map(|o| [o.y, o.bottom() + GAP, o.y - h - GAP, o.bottom() - h]).chain([32.0]).collect());
        nx = nx.clamp(12.0, (sw - w - 12.0).max(12.0));
        ny = ny.clamp(12.0, (sh - h - 12.0).max(12.0));
        if self.free(&others, &Rect::new(nx, ny, w, h)) {
            return (nx, ny);
        }
        self.find_free(skip, size, Some((x, y)))
    }

    pub fn find_free(&self, skip: Option<u64>, size: Size, near: Option<(f32, f32)>) -> (f32, f32) {
        let (w, h) = dims(size);
        let (sw, sh) = self.screen();
        let others = self.others(skip);
        match near {
            Some((nx, ny)) => {
                let mut best: Option<(f32, f32, f32)> = None;
                let mut y = 12.0;
                while y + h <= sh - 12.0 {
                    let mut x = 12.0;
                    while x + w <= sw - 12.0 {
                        let d = (x - nx).powi(2) + (y - ny).powi(2);
                        if best.map(|b| d < b.2).unwrap_or(true) && self.free(&others, &Rect::new(x, y, w, h)) {
                            best = Some((x, y, d));
                        }
                        x += 8.0;
                    }
                    y += 8.0;
                }
                best.map(|b| (b.0, b.1)).unwrap_or((nx, ny))
            }
            None => {
                let step = (SMALL + GAP) * 0.5;
                let mut x = 32.0;
                while x + w <= sw - 12.0 {
                    let mut y = 32.0;
                    while y + h <= sh - 12.0 {
                        if self.free(&others, &Rect::new(x, y, w, h)) {
                            return (x, y);
                        }
                        y += step;
                    }
                    x += step;
                }
                (32.0, 32.0)
            }
        }
    }

    pub fn add_widget(&mut self, kind: Kind, size: Size, at: Option<(f32, f32)>) {
        let (x, y) = match at {
            Some((x, y)) => self.snap(None, size, x, y),
            None => self.find_free(None, size, None),
        };
        let id = self.cfg.next_id();
        self.cfg.widgets.push(WidgetCfg { id, tipo: kind, tam: size, x, y, lugar: None, lugares: Vec::new(), semilla: 0 });
        self.after_cfg_change();
    }

    fn remove_widget(&mut self, id: u64) {
        self.cfg.widgets.retain(|w| w.id != id);
        self.images.remove(&data::img_photo(id));
        self.photo_sent.remove(&id);
        self.after_cfg_change();
    }

    fn set_size(&mut self, id: u64, size: Size) {
        let Some(w) = self.widget(id) else { return };
        let (x, y) = (w.x, w.y);
        let (nx, ny) = {
            let others = self.others(Some(id));
            let (ww, hh) = dims(size);
            let (sw, sh) = self.screen();
            if x + ww <= sw && y + hh <= sh && self.free(&others, &Rect::new(x, y, ww, hh)) {
                (x, y)
            } else {
                self.find_free(Some(id), size, Some((x, y)))
            }
        };
        if let Some(w) = self.widget_mut(id) {
            w.tam = size;
            w.x = nx;
            w.y = ny;
        }
        self.after_cfg_change();
    }

    pub fn after_cfg_change(&mut self) {
        self.remember_layout();
        self.cfg.save();
        self.push_weather_places();
        self.desk_dirty = true;
        self.over_dirty = true;
        self.region_dirty = true;
    }

    pub fn push_weather_places(&mut self) {
        let mut places: Vec<Place> = Vec::new();
        for w in &self.cfg.widgets {
            if w.tipo == Kind::Tiempo {
                if let Some(p) = widgets::weather_place(w, &self.cfg) {
                    if !places.iter().any(|q| q.key() == p.key()) {
                        places.push(p.clone());
                    }
                }
            }
        }
        // the gallery preview uses the default place too
        if let Some(p) = &self.cfg.ubicacion {
            if !places.iter().any(|q| q.key() == p.key()) {
                places.push(p.clone());
            }
        }
        let _ = self.workers.weather.send(places);
    }

    // ------------------------------------------------------------ data & time
    pub fn on_msg(&mut self, m: Msg) {
        match m {
            Msg::Weather(k, w) => {
                self.data.weather.insert(k, w);
            }
            Msg::Sys(s) => {
                self.data.cpu_hist.push(s.cpu);
                if self.data.cpu_hist.len() > 120 {
                    self.data.cpu_hist.remove(0);
                }
                self.data.sys = s;
                if !self.cfg.widgets.iter().any(|w| w.tipo == Kind::Monitor) && !matches!(self.mode, Mode::Edit) {
                    return;
                }
            }
            Msg::Batts(b) => self.data.batts = b,
            Msg::Music(m) => self.data.music = m,
            Msg::ArtColor(c) => {
                self.data.art_color = c;
                if c.is_none() {
                    self.images.remove(&data::IMG_ART);
                }
            }
            Msg::Image { id, w, h, rgba } => {
                self.img_gen += 1;
                self.images.insert(id, ImgData { w, h, rgba, gen: self.img_gen });
                if id == data::IMG_WALL {
                    self.region_dirty = true;
                }
            }
            Msg::PhotoInfo(id, s) => {
                self.data.photo_info.insert(id, s);
            }
            Msg::Geo(seq, results) => {
                if let Mode::Settings(st) = &mut self.mode {
                    if st.seq == seq {
                        st.results = results;
                        st.searching = false;
                    }
                }
            }
            Msg::Ai(v) => {
                if v == self.data.ai {
                    return;
                }
                self.data.ai = v;
            }
            Msg::DefaultPlace(p) => {
                if self.cfg.ubicacion.is_none() {
                    log(&format!("ubicación por defecto: {}, {}", p.nombre, p.pais));
                    self.cfg.ubicacion = Some(p);
                    self.after_cfg_change();
                }
            }
            Msg::Ipc(cmd) => self.on_ipc(&cmd),
        }
        self.desk_dirty = true;
        if !matches!(self.mode, Mode::Normal) {
            self.over_dirty = true;
        }
    }

    fn on_ipc(&mut self, cmd: &str) {
        let parts: Vec<&str> = cmd.split_whitespace().collect();
        let num = |i: usize| parts.get(i).and_then(|s| s.parse::<f32>().ok()).unwrap_or(0.0);
        match parts.first().copied().unwrap_or("") {
            "edit" | "editar" => self.set_mode(Mode::Edit),
            "close" | "cerrar" => self.set_mode(Mode::Normal),
            "quit" | "salir" => self.exit = true,
            "reload" | "recargar" => {
                let (c, _) = config::Config::load();
                self.cfg = c;
                self.theme = Theme::resolve(&self.cfg.apariencia);
                self.after_cfg_change();
            }
            "add" | "anadir" => {
                let want = fold(parts.get(1).unwrap_or(&""));
                let kind = KINDS.iter().copied().find(|k| fold(widgets::name(*k)) == want || format!("{k:?}").to_lowercase() == want);
                let size = match parts.get(2).copied().unwrap_or("") {
                    "mediano" | "m" => Size::Mediano,
                    "grande" | "l" | "g" => Size::Grande,
                    _ => Size::Pequeno,
                };
                if let Some(k) = kind {
                    let size = if widgets::sizes(k).contains(&size) { size } else { Size::Pequeno };
                    self.add_widget(k, size, None);
                }
            }
            "theme" | "tema" => {
                self.cfg.apariencia = parts.get(1).unwrap_or(&"auto").to_string();
                self.theme = Theme::resolve(&self.cfg.apariencia);
                self.after_cfg_change();
            }
            "glass" | "vidrio" => {
                self.cfg.vidrio = matches!(parts.get(1).copied(), Some("on") | Some("si") | Some("1"));
                self.after_cfg_change();
            }
            // tests: pretends the screen is W×H pixels at that DPI
            "pantalla" => self.fake_screen(num(1) as i32, num(2) as i32, num(3) as u32),
            "menu" => {
                let id = num(1) as u64;
                if let Some(w) = self.widget(id) {
                    let r = self.wrect(w);
                    self.open_menu(Some(id), r.cx(), r.cy(), false);
                }
            }
            "settings" | "ajustes" => {
                let id = num(1) as u64;
                self.open_settings(id);
            }
            "type" | "escribir" => {
                let t = cmd.splitn(2, ' ').nth(1).unwrap_or("");
                for c in t.chars() {
                    self.on_key(Key::Other, Some(c.to_string()));
                }
            }
            "key" => match parts.get(1).copied() {
                Some("esc") => self.on_key(Key::Escape, None),
                Some("enter") => self.on_key(Key::Enter, None),
                Some("back") => self.on_key(Key::Backspace, None),
                _ => {}
            },
            // synthetic pointer for tests: click X Y [right] on the surface that is on top
            "click" => {
                let which = if self.over.is_some() { Which::Over } else { Which::Desk };
                let btn = if parts.get(3) == Some(&"right") { BTN_RIGHT } else { BTN_LEFT };
                let (x, y) = (num(1), num(2));
                self.on_motion(which, x, y);
                self.on_press(which, btn, x, y);
                self.on_release(which, btn, x, y);
            }
            "drag" => {
                let which = if self.over.is_some() { Which::Over } else { Which::Desk };
                let (x0, y0, x1, y1) = (num(1), num(2), num(3), num(4));
                self.on_motion(which, x0, y0);
                self.on_press(which, BTN_LEFT, x0, y0);
                for i in 1..=10 {
                    let t = i as f32 / 10.0;
                    self.on_motion(which, x0 + (x1 - x0) * t, y0 + (y1 - y0) * t);
                }
                self.on_release(which, BTN_LEFT, x1, y1);
            }
            "scroll" => {
                let which = if self.over.is_some() { Which::Over } else { Which::Desk };
                self.on_scroll(which, num(1), num(2), 0.0, num(3));
            }
            "move" => {
                let which = if self.over.is_some() { Which::Over } else { Which::Desk };
                self.on_motion(which, num(1), num(2));
            }
            "layer" | "capa" => self.set_desk_top(parts.get(1) == Some(&"top")),
            // test screenshot of a surface (Windows: from the last rendered frame)
            "shot" | "captura" => {
                let which = if parts.get(1) == Some(&"over") { Which::Over } else { Which::Desk };
                let path = parts.get(2).copied().unwrap_or("vitrina.png");
                if let Err(e) = self.shot(which, path) {
                    log(&format!("captura: {e}"));
                }
            }
            "refresh" | "actualizar" => {
                let _ = self.workers.ai.send(());
            }
            other => log(&format!("orden desconocida: {other}")),
        }
    }

    pub fn reload_files(&mut self, force: bool) {
        let today = Local::now().date_naive();
        let mut changed = false;
        let mut watched = vec![config::notes_path(), config::reminders_path(), config::events_path()];
        watched.extend(crate::theme::watch_path());
        for p in watched {
            let mt = std::fs::metadata(&p).and_then(|m| m.modified()).ok();
            let old = self.mtimes.get(&p).copied();
            if force || mt != old {
                if let Some(t) = mt {
                    self.mtimes.insert(p.clone(), t);
                }
                if p == config::notes_path() {
                    self.data.notes = data::load_notes();
                } else if p == config::reminders_path() {
                    self.data.reminders = data::load_reminders();
                } else if p == config::events_path() {
                    self.data.events = data::load_events(today);
                } else if self.cfg.apariencia == "auto" {
                    self.theme = Theme::resolve("auto");
                }
                changed = true;
            }
        }
        if changed {
            self.desk_dirty = true;
            self.over_dirty = true;
        }
    }

    pub fn tick(&mut self) {
        let now = Local::now();
        let sec = now.timestamp();
        if sec != self.last_sec {
            self.last_sec = sec;
            let clocks = self.cfg.widgets.iter().any(|w| w.tipo == Kind::Reloj);
            if clocks {
                self.desk_dirty = true;
            }
            if matches!(self.mode, Mode::Edit) {
                self.over_dirty = true;
            }
        }
        let min = sec / 60;
        if min != self.last_min {
            if self.last_min != 0 && now.hour() == 0 && now.minute() == 0 {
                self.data.events = data::load_events(now.date_naive());
            }
            self.last_min = min;
            self.desk_dirty = true;
        }
        self.plat_tick();
        if self.last_check.elapsed() > Duration::from_secs(2) {
            self.last_check = Instant::now();
            self.reload_files(false);
            self.request_photos();
            // Windows has no colour-scheme file to watch: poll the setting instead
            if crate::theme::watch_path().is_none() {
                let dark = crate::theme::system_is_dark();
                if dark != self.dark_sys {
                    self.dark_sys = dark;
                    if self.cfg.apariencia == "auto" {
                        self.theme = Theme::resolve("auto");
                        self.desk_dirty = true;
                        self.over_dirty = true;
                    }
                }
            }
        }
        // debounced city search
        let mut search: Option<(u64, String)> = None;
        if let Mode::Settings(st) = &mut self.mode {
            let q = st.query.trim().to_string();
            if q != st.sent && st.last_key.elapsed() > Duration::from_millis(350) {
                st.sent = q.clone();
                if q.chars().count() >= 2 {
                    self.geo_seq += 1;
                    st.seq = self.geo_seq;
                    st.searching = true;
                    search = Some((st.seq, q));
                } else {
                    st.results.clear();
                    st.searching = false;
                }
                self.over_dirty = true;
            }
        }
        if let Some((seq, q)) = search {
            data::geocode_async(self.tx.clone(), seq, q);
        }
    }

    fn request_photos(&mut self) {
        let hour = (Local::now().timestamp() / 3600) as u64;
        let scale = self.desk.as_ref().map(|d| d.scale).unwrap_or(1.0);
        let reqs: Vec<PhotoReq> = self
            .cfg
            .widgets
            .iter()
            .filter(|w| w.tipo == Kind::Fotos)
            .filter_map(|w| {
                let (ww, hh) = dims(w.tam);
                let (pw, ph) = ((ww * scale) as u32, (hh * scale) as u32);
                let seed = w.semilla.wrapping_add(hour);
                if self.photo_sent.get(&w.id) == Some(&(seed, pw, ph)) {
                    return None;
                }
                Some(PhotoReq { widget: w.id, w: pw, h: ph, seed, dir: self.cfg.fotos_dir.clone() })
            })
            .collect();
        for r in reqs {
            self.photo_sent.insert(r.widget, (r.seed, r.w, r.h));
            let _ = self.workers.photos.send(r);
        }
    }

    // ------------------------------------------------------------ actions
    fn run_act(&mut self, a: Act) {
        match a {
            Act::PlayPause => {
                let _ = self.workers.music.send(MusicCmd::PlayPause);
            }
            Act::Next => {
                let _ = self.workers.music.send(MusicCmd::Next);
            }
            Act::Prev => {
                let _ = self.workers.music.send(MusicCmd::Prev);
            }
            Act::Toggle(line) => {
                data::toggle_reminder(line);
                self.data.reminders = data::load_reminders();
                self.desk_dirty = true;
            }
            Act::Open(p) => open_path(&p),
            Act::NextPhoto(id) => {
                if let Some(w) = self.widget_mut(id) {
                    w.semilla = w.semilla.wrapping_add(1);
                }
                self.cfg.save();
                self.request_photos();
            }
            Act::Launch(cmd, args) => launch(cmd, args),
            Act::Refresh => {
                let _ = self.workers.ai.send(());
            }
        }
    }

    fn run_menu(&mut self, a: MenuAct, from_edit: bool) {
        let back = if from_edit { Mode::Edit } else { Mode::Normal };
        match a {
            MenuAct::Settings(id) => {
                self.open_settings(id);
                return;
            }
            MenuAct::Size(id, s) => self.set_size(id, s),
            MenuAct::Remove(id) => self.remove_widget(id),
            MenuAct::Edit => {
                self.set_mode(Mode::Edit);
                return;
            }
            MenuAct::Glass => {
                self.cfg.vidrio = !self.cfg.vidrio;
                self.after_cfg_change();
            }
            MenuAct::Theme => {
                self.cfg.apariencia = match self.cfg.apariencia.as_str() {
                    "auto" => "claro",
                    "claro" => "oscuro",
                    _ => "auto",
                }
                .to_string();
                self.theme = Theme::resolve(&self.cfg.apariencia);
                self.after_cfg_change();
            }
            MenuAct::NextPhoto(id) => self.run_act(Act::NextPhoto(id)),
            MenuAct::Open(p) => self.run_act(Act::Open(p)),
            MenuAct::Launch(c) => launch(c, &[]),
            MenuAct::Refresh => {
                let _ = self.workers.ai.send(());
            }
        }
        self.set_mode(back);
    }

    // ------------------------------------------------------------ menu
    pub fn open_menu(&mut self, wid: Option<u64>, x: f32, y: f32, from_edit: bool) {
        let mut items: Vec<MenuItem> = Vec::new();
        let mut push = |label: String, act: MenuAct, check: bool, sep: bool| items.push(MenuItem { label, act, check, sep });
        if let Some(id) = wid {
            if let Some(w) = self.cfg.widgets.iter().find(|w| w.id == id) {
                let k = w.tipo;
                if widgets::has_settings(k) {
                    push(format!("Editar «{}»…", widgets::name(k)), MenuAct::Settings(id), false, false);
                }
                match k {
                    Kind::Notas => push("Abrir notas".into(), MenuAct::Open(config::notes_path()), false, false),
                    Kind::Recordatorios => push("Abrir recordatorios".into(), MenuAct::Open(config::reminders_path()), false, false),
                    Kind::Calendario => push("Abrir eventos".into(), MenuAct::Open(config::events_path()), false, false),
                    Kind::Fotos => push("Siguiente foto".into(), MenuAct::NextPhoto(id), false, false),
                    Kind::Ia => push("Actualizar ahora".into(), MenuAct::Refresh, false, false),
                    Kind::Monitor => push("Abrir Monitor del sistema".into(), MenuAct::Launch("plasma-systemmonitor"), false, false),
                    _ => {}
                }
                for s in widgets::sizes(k) {
                    push(s.name().into(), MenuAct::Size(id, *s), w.tam == *s, false);
                }
                push("Eliminar widget".into(), MenuAct::Remove(id), false, true);
            }
        }
        let glass = self.cfg.vidrio;
        let tema = match self.cfg.apariencia.as_str() {
            "claro" => "Claro",
            "oscuro" => "Oscuro",
            _ => "Automático",
        };
        let has = wid.is_some();
        push("Fondo de vidrio".into(), MenuAct::Glass, glass, has);
        push(format!("Tema: {tema}"), MenuAct::Theme, false, false);
        push("Editar widgets…".into(), MenuAct::Edit, false, true);
        // the first size row gets a separator unless it is the very first item
        if let Some(first_size) = items.iter().position(|i| matches!(i.act, MenuAct::Size(..))) {
            items[first_size].sep = first_size > 0;
        }
        self.set_mode(Mode::Menu(MenuState { wid, x, y, items, hover: None, from_edit }));
    }

    fn menu_geom(&self, m: &MenuState) -> (Rect, Vec<Rect>) {
        let t = self.tm();
        let mut wmax: f32 = 0.0;
        let mut h = MENU_PAD * 2.0;
        for it in &m.items {
            wmax = wmax.max(t.measure(&it.label, 13.0, W::Regular));
            h += MENU_ITEM_H + if it.sep { MENU_SEP_H } else { 0.0 };
        }
        let w = (wmax + 50.0).max(190.0);
        let (sw, sh) = self.screen();
        let x = if m.x + w > sw - 8.0 { (m.x - w).max(8.0) } else { m.x };
        let y = if m.y + h > sh - 8.0 { (m.y - h).max(8.0) } else { m.y };
        let r = Rect::new(x, y, w, h);
        let mut rows = Vec::new();
        let mut yy = y + MENU_PAD;
        for it in &m.items {
            if it.sep {
                yy += MENU_SEP_H;
            }
            rows.push(Rect::new(x + MENU_PAD, yy, w - 2.0 * MENU_PAD, MENU_ITEM_H));
            yy += MENU_ITEM_H;
        }
        (r, rows)
    }

    /// Background of a menu or panel: a solid sheet or, in glass mode, the frostier glass
    /// macOS uses under text-heavy surfaces.
    fn panel(&self, p: &mut Painter, r: Rect, radius: f32, solid: Col, edge: Col) {
        if !self.cfg.vidrio {
            p.rrect(r, radius, solid);
            p.stroke(r, radius, 1.0, edge);
            return;
        }
        let (sw, sh) = self.screen();
        let id = if self.images.contains_key(&data::IMG_SCREEN) { data::IMG_SCREEN } else { data::IMG_WALL };
        let back = (cfg!(windows) && self.images.contains_key(&id)).then_some((id, sw, sh));
        let dark = self.theme.dark;
        let a = if back.is_some() { 0.56 } else { 0.68 };
        let tint = if dark { rgba(0x1C1C1F, a) } else { rgba(0xF8F8FB, a + 0.1) };
        p.glass(r, &Glass { radius: radius * 1.25, back, blur: 26.0, tint, dark: if dark { 0.6 } else { 0.0 } });
    }

    fn draw_menu(&self, p: &mut Painter, m: &MenuState) {
        let (r, rows) = self.menu_geom(m);
        let th = &self.theme;
        p.shadow(Rect::new(r.x, r.y + 6.0, r.w, r.h), 10.0, 18.0, rgba(0, if th.dark { 0.5 } else { 0.22 }));
        self.panel(p, r, 10.0, th.menu_bg, if th.dark { rgba(0xFFFFFF, 0.12) } else { rgba(0, 0.1) });
        for (i, (it, rr)) in m.items.iter().zip(rows.iter()).enumerate() {
            if it.sep {
                let y = rr.y - MENU_SEP_H * 0.5;
                p.line(r.x + 14.0, y, r.right() - 14.0, y, 1.0, th.sep);
            }
            let hot = m.hover == Some(i);
            if hot {
                p.rrect(*rr, 5.0, th.blue);
            }
            let tc = if hot { WHITE } else { th.text };
            if it.check {
                icons::check(p, rr.x + 7.0, rr.y + 7.0, 10.0, tc);
            }
            p.text(rr.x + 24.0, rr.y + 16.5, &it.label, 13.0, W::Regular, tc, Align::Left);
        }
    }

    // ------------------------------------------------------------ settings (city pickers)
    pub fn open_settings(&mut self, id: u64) {
        let Some(w) = self.widget(id) else { return };
        if !widgets::has_settings(w.tipo) {
            return;
        }
        // world clocks: materialise the four cities so a slot can be replaced
        if w.tipo == Kind::Reloj && w.tam == Size::Mediano && w.lugares.len() < 4 {
            let local = self.local_place();
            let defaults = widgets::default_world();
            if let Some(w) = self.widget_mut(id) {
                if w.lugares.is_empty() {
                    w.lugares.push(local);
                }
                let mut i = 0;
                while w.lugares.len() < 4 {
                    w.lugares.push(defaults[i].clone());
                    i += 1;
                }
            }
        }
        self.set_mode(Mode::Settings(SettingsState {
            wid: id,
            query: String::new(),
            sent: String::new(),
            results: Vec::new(),
            slot: 0,
            seq: 0,
            last_key: Instant::now(),
            searching: false,
            hover: None,
        }));
    }

    fn local_place(&self) -> Place {
        let zone = data::local_zone();
        match &self.cfg.ubicacion {
            Some(p) if p.zona == zone => p.clone(),
            _ => Place { nombre: data::zone_city(&zone), pais: String::new(), region: String::new(), lat: 0.0, lon: 0.0, zona: zone },
        }
    }

    fn slot_names(&self, w: &WidgetCfg) -> Vec<String> {
        match (w.tipo, w.tam) {
            (Kind::Tiempo, _) => vec![widgets::weather_place(w, &self.cfg).map(|p| p.nombre.clone()).unwrap_or("—".into())],
            (Kind::Reloj, Size::Pequeno) => vec![w.lugares.first().map(|p| p.nombre.clone()).unwrap_or_else(|| self.local_place().nombre)],
            _ => w.lugares.iter().take(4).map(|p| p.nombre.clone()).collect(),
        }
    }

    fn set_geom(&self, st: &SettingsState) -> Option<SetLayout> {
        let w = self.widget(st.wid)?;
        let wr = self.wrect(w);
        let (sw, sh) = self.screen();
        let pw = 340.0;
        let nslots = self.slot_names(w).len();
        let nres = st.results.len().min(6);
        let mut h = 70.0 + nslots as f32 * 32.0 + 14.0 + 34.0 + 8.0 + (nres.max(1)) as f32 * 32.0 + 56.0;
        if nres == 0 {
            h -= 4.0;
        }
        let x = if wr.right() + 16.0 + pw < sw - 8.0 { wr.right() + 16.0 } else { (wr.x - 16.0 - pw).max(8.0) };
        let y = wr.y.min(sh - h - 8.0).max(8.0);
        let panel = Rect::new(x, y, pw, h);
        let mut yy = y + 70.0;
        let mut slots = Vec::new();
        for _ in 0..nslots {
            slots.push(Rect::new(x + 12.0, yy, pw - 24.0, 30.0));
            yy += 32.0;
        }
        yy += 14.0;
        let field = Rect::new(x + 16.0, yy, pw - 32.0, 32.0);
        yy += 40.0;
        let mut results = Vec::new();
        for _ in 0..nres {
            results.push(Rect::new(x + 12.0, yy, pw - 24.0, 30.0));
            yy += 32.0;
        }
        let done = Rect::new(panel.right() - 16.0 - 76.0, panel.bottom() - 16.0 - 28.0, 76.0, 28.0);
        Some(SetLayout { panel, slots, field, results, done })
    }

    fn draw_settings(&self, p: &mut Painter, st: &SettingsState) {
        let Some(g) = self.set_geom(st) else { return };
        let Some(w) = self.widget(st.wid) else { return };
        let th = &self.theme;
        let r = g.panel;
        p.shadow(Rect::new(r.x, r.y + 8.0, r.w, r.h), 18.0, 24.0, rgba(0, if th.dark { 0.55 } else { 0.25 }));
        self.panel(p, r, 18.0, th.menu_bg, if th.dark { rgba(0xFFFFFF, 0.12) } else { rgba(0, 0.08) });
        let (title, sub) = match (w.tipo, w.tam) {
            (Kind::Tiempo, _) => ("Tiempo", "Ubicación"),
            (Kind::Reloj, Size::Pequeno) => ("Reloj", "Ciudad"),
            _ => ("Reloj mundial", "Elige una ciudad y busca otra para cambiarla"),
        };
        p.text(r.x + 18.0, r.y + 32.0, title, 17.0, W::Bold, th.text, Align::Left);
        p.text_fit(r.x + 18.0, r.y + 54.0, sub, 12.0, W::Medium, th.text2, Align::Left, r.w - 36.0);
        let names = self.slot_names(w);
        let multi = names.len() > 1;
        for (i, (rr, n)) in g.slots.iter().zip(names.iter()).enumerate() {
            let sel = multi && i == st.slot;
            if sel {
                p.rrect(*rr, 7.0, alpha(th.blue, 0.16));
            } else {
                p.rrect(*rr, 7.0, th.fill);
            }
            p.text_fit(rr.x + 12.0, rr.y + 20.0, n, 13.0, W::Semibold, if sel { th.blue } else { th.text }, Align::Left, rr.w - 24.0);
        }
        // search field
        let f = g.field;
        p.rrect(f, 8.0, if th.dark { rgba(0x000000, 0.35) } else { WHITE });
        p.stroke(f, 8.0, 1.0, alpha(th.blue, 0.7));
        search_glyph(p, f.x + 15.0, f.cy(), th.text2);
        let shown = if st.query.is_empty() { "Buscar ciudad".to_string() } else { st.query.clone() };
        let tw = p.text_fit(f.x + 30.0, f.y + 21.0, &shown, 13.0, W::Regular, if st.query.is_empty() { th.text3 } else { th.text }, Align::Left, f.w - 40.0);
        {
            let cxp = if st.query.is_empty() { f.x + 30.0 } else { f.x + 31.0 + tw };
            p.line(cxp, f.y + 8.0, cxp, f.bottom() - 8.0, 1.5, th.blue);
        }
        if g.results.is_empty() {
            let msg = if st.searching {
                "Buscando…"
            } else if st.query.trim().chars().count() >= 2 && st.sent == st.query.trim() {
                "Sin resultados"
            } else {
                "Escribe el nombre de una ciudad"
            };
            p.text(f.x + 4.0, f.bottom() + 26.0, msg, 12.0, W::Medium, th.text2, Align::Left);
        }
        for (i, (rr, pl)) in g.results.iter().zip(st.results.iter()).enumerate() {
            if st.hover == Some(i) {
                p.rrect(*rr, 7.0, th.blue);
            }
            let hot = st.hover == Some(i);
            let nw = p.text_fit(rr.x + 12.0, rr.y + 20.0, &pl.nombre, 13.0, W::Semibold, if hot { WHITE } else { th.text }, Align::Left, rr.w * 0.6);
            let extra = [pl.region.as_str(), pl.pais.as_str()].iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join(", ");
            p.text_fit(rr.x + 20.0 + nw, rr.y + 20.0, &extra, 12.0, W::Regular, if hot { rgba(0xFFFFFF, 0.8) } else { th.text2 }, Align::Left, rr.w - nw - 32.0);
        }
        button(p, g.done, "Listo", th);
    }

    fn apply_place(&mut self, id: u64, slot: usize, pl: Place) {
        if let Some(w) = self.widget_mut(id) {
            match (w.tipo, w.tam) {
                (Kind::Tiempo, _) => w.lugar = Some(pl),
                (Kind::Reloj, Size::Pequeno) => w.lugares = vec![pl],
                _ => {
                    if slot < w.lugares.len() {
                        w.lugares[slot] = pl;
                    }
                }
            }
        }
        self.after_cfg_change();
    }

    // ------------------------------------------------------------ gallery
    fn gallery_kinds(&self) -> Vec<Kind> {
        let q = fold(self.gal_query.trim());
        KINDS
            .iter()
            .copied()
            .filter(|k| q.is_empty() || fold(widgets::name(*k)).contains(&q) || fold(widgets::desc(*k)).contains(&q))
            .filter(|k| self.gal_cat.map(|c| c == *k).unwrap_or(true) || !q.is_empty())
            .collect()
    }

    pub fn gal_layout(&self) -> GalLayout {
        let (sw, sh) = self.screen();
        let pw = (sw - 80.0).min(1160.0);
        let ph = 452.0f32.min(sh - 100.0);
        let panel = Rect::new(((sw - pw) * 0.5).round(), (sh - ph - 40.0).round(), pw, ph);
        let side_w = 214.0;
        let search = Rect::new(panel.x + 16.0, panel.y + 16.0, side_w - 16.0, 30.0);
        let mut cats = Vec::new();
        let mut y = search.bottom() + 12.0;
        for c in std::iter::once(None).chain(KINDS.iter().map(|k| Some(*k))) {
            cats.push((Rect::new(panel.x + 10.0, y, side_w - 4.0, 32.0), c));
            y += 34.0;
        }
        let area = Rect::new(panel.x + side_w + 28.0, panel.y + 92.0, panel.right() - panel.x - side_w - 28.0 - 20.0, ph - 92.0 - 60.0);
        let scale = ((area.h - 40.0) / (SMALL * 2.0 + GAP)).min(0.66);
        let mut previews = Vec::new();
        let mut x = area.x - self.gal_scroll;
        let maxh = (SMALL * 2.0 + GAP) * scale;
        for k in self.gallery_kinds() {
            for s in widgets::sizes(k) {
                let (w, h) = dims(*s);
                let (w, h) = (w * scale, h * scale);
                previews.push((Rect::new(x, area.y + (maxh - h) * 0.5, w, h), k, *s));
                x += w + 30.0;
            }
        }
        let content_w = x + self.gal_scroll - area.x - 30.0;
        let done = Rect::new(panel.right() - 20.0 - 84.0, panel.bottom() - 20.0 - 30.0, 84.0, 30.0);
        GalLayout { panel, search, cats, area, scale, previews, content_w, done }
    }

    fn draw_gallery(&self, p: &mut Painter, cx: &Ctx) {
        let g = self.gal_layout();
        let th = &self.theme;
        let r = g.panel;
        p.shadow(Rect::new(r.x, r.y + 10.0, r.w, r.h), 26.0, 30.0, rgba(0, if th.dark { 0.55 } else { 0.28 }));
        self.panel(p, r, 26.0, th.panel_bg, if th.dark { rgba(0xFFFFFF, 0.12) } else { rgba(0xFFFFFF, 0.6) });
        // search
        let s = g.search;
        p.rrect(s, 8.0, th.fill);
        search_glyph(p, s.x + 14.0, s.cy(), th.text2);
        if self.gal_query.is_empty() {
            p.text(s.x + 28.0, s.y + 20.0, "Buscar widgets", 13.0, W::Regular, th.text3, Align::Left);
        } else {
            let tw = p.text_fit(s.x + 28.0, s.y + 20.0, &self.gal_query, 13.0, W::Regular, th.text, Align::Left, s.w - 36.0);
            p.line(s.x + 29.0 + tw, s.y + 7.0, s.x + 29.0 + tw, s.bottom() - 7.0, 1.5, th.blue);
        }
        // categories
        for (rr, c) in &g.cats {
            let sel = self.gal_query.is_empty() && *c == self.gal_cat;
            if sel {
                p.rrect(*rr, 8.0, th.fill);
            }
            let ir = Rect::new(rr.x + 8.0, rr.y + 5.0, 22.0, 22.0);
            match c {
                None => icons::all_icon(p, ir, rgb(0x8E8E93)),
                Some(k) => icons::kind_icon(p, *k, ir),
            }
            let label = c.map(widgets::name).unwrap_or("Todos los widgets");
            p.text(rr.x + 40.0, rr.y + 21.0, label, 13.0, W::Medium, th.text, Align::Left);
        }
        p.line(r.x + 228.0, r.y + 18.0, r.x + 228.0, r.bottom() - 18.0, 1.0, th.sep);
        // header
        let (title, desc) = match (self.gal_cat, self.gal_query.is_empty()) {
            (Some(k), true) => (widgets::name(k).to_string(), widgets::desc(k).to_string()),
            (None, true) => ("Todos los widgets".to_string(), "Haz clic en un widget para añadirlo o arrástralo al escritorio.".to_string()),
            (_, false) => (format!("Resultados de «{}»", self.gal_query.trim()), "Haz clic en un widget para añadirlo.".to_string()),
        };
        p.text(g.area.x, r.y + 44.0, &title, 22.0, W::Bold, th.text, Align::Left);
        p.text_fit(g.area.x, r.y + 68.0, &desc, 13.0, W::Regular, th.text2, Align::Left, g.area.w);
        // previews
        let clip = Rect::new(g.area.x - 14.0, g.area.y - 14.0, g.area.w + 28.0, g.area.h + 28.0);
        p.push_clip(clip, 12.0);
        let single = self.gal_cat.is_some() && self.gal_query.is_empty();
        for (rr, k, s) in &g.previews {
            if rr.right() < clip.x || rr.x > clip.right() {
                continue;
            }
            let fake = WidgetCfg { id: 0, tipo: *k, tam: *s, x: 0.0, y: 0.0, lugar: None, lugares: Vec::new(), semilla: 0 };
            let (w, h) = dims(*s);
            p.push_xf(rr.x, rr.y, g.scale);
            widgets::draw(p, &fake, Rect::new(0.0, 0.0, w, h), cx);
            p.pop_xf();
            let ly = rr.bottom() + 24.0;
            if single {
                p.text(rr.cx(), ly, widgets::variant_name(*k, *s), 12.0, W::Semibold, th.text, Align::Center);
                p.text(rr.cx(), ly + 16.0, s.name(), 11.0, W::Regular, th.text2, Align::Center);
            } else {
                p.text(rr.cx(), ly, widgets::name(*k), 12.0, W::Semibold, th.text, Align::Center);
                p.text(rr.cx(), ly + 16.0, widgets::variant_name(*k, *s), 11.0, W::Regular, th.text2, Align::Center);
            }
        }
        p.pop_clip();
        // scroll hints
        if g.content_w > g.area.w {
            let frac = g.area.w / g.content_w;
            let tw = g.area.w * frac;
            let tx = g.area.x + (self.gal_scroll / (g.content_w - g.area.w)).clamp(0.0, 1.0) * (g.area.w - tw);
            p.rrect(Rect::new(tx, r.bottom() - 30.0, tw, 5.0), 2.5, th.text3);
        }
        button(p, g.done, "Listo", th);
    }

    // ------------------------------------------------------------ rendering
    fn draw_widget(&self, p: &mut Painter, w: &WidgetCfg, cx: &Ctx, lift: bool) {
        let r = self.wrect(w);
        if lift {
            p.push_xf(r.cx(), r.cy(), 1.04);
            let rr = Rect::new(-r.w * 0.5, -r.h * 0.5, r.w, r.h);
            p.shadow(Rect::new(rr.x, rr.y + 14.0, rr.w, rr.h), widgets::RADIUS, 26.0, rgba(0, 0.35));
            widgets::draw(p, w, rr, cx);
            p.pop_xf();
        } else {
            widgets::draw(p, w, r, cx);
        }
    }

    fn draw_desk(&self, p: &mut Painter) {
        if matches!(self.mode, Mode::Edit) {
            return;
        }
        let cx = self.ctx();
        let dragging = self.drag.as_ref().and_then(|d| d.id);
        for w in &self.cfg.widgets {
            if Some(w.id) != dragging {
                self.draw_widget(p, w, &cx, false);
            }
        }
        if let Some(id) = dragging {
            if let Some(w) = self.widget(id) {
                self.draw_widget(p, w, &cx, true);
            }
        }
    }

    fn draw_over(&self, p: &mut Painter) {
        let cx = self.ctx();
        let (sw, sh) = self.screen();
        match &self.mode {
            Mode::Normal => {}
            Mode::Menu(m) => self.draw_menu(p, m),
            Mode::Settings(st) => {
                p.rrect(Rect::new(0.0, 0.0, sw, sh), 0.0, rgba(0, 0.12));
                if let Some(w) = self.widget(st.wid) {
                    let r = self.wrect(w);
                    p.stroke(Rect::new(r.x - 4.0, r.y - 4.0, r.w + 8.0, r.h + 8.0), widgets::RADIUS + 4.0, 3.0, alpha(self.theme.blue, 0.8));
                }
                self.draw_settings(p, st);
            }
            Mode::Edit => {
                p.rrect(Rect::new(0.0, 0.0, sw, sh), 0.0, rgba(0, 0.22));
                let dragging = self.drag.as_ref().and_then(|d| d.id);
                for w in &self.cfg.widgets {
                    if Some(w.id) == dragging {
                        continue;
                    }
                    self.draw_widget(p, w, &cx, false);
                    let r = self.wrect(w);
                    let (bx, by) = (r.x + 3.0, r.y + 3.0);
                    p.shadow(Rect::new(bx - 11.0, by - 9.0, 22.0, 22.0), 11.0, 4.0, rgba(0, 0.3));
                    p.circle(bx, by, 11.0, if self.theme.dark { rgb(0x5A5A5E) } else { rgb(0x8E8E93) });
                    p.line(bx - 5.0, by, bx + 5.0, by, 2.4, WHITE);
                }
                self.draw_gallery(p, &cx);
                if let Some(d) = &self.drag {
                    match d.id {
                        Some(id) => {
                            if let Some(w) = self.widget(id) {
                                self.draw_widget(p, w, &cx, true);
                            }
                        }
                        None => {
                            let fake = WidgetCfg { id: 0, tipo: d.kind, tam: d.size, x: d.x, y: d.y, lugar: None, lugares: Vec::new(), semilla: 0 };
                            let (w, h) = dims(d.size);
                            p.push_xf(d.x + w * 0.5, d.y + h * 0.5, 1.0);
                            let rr = Rect::new(-w * 0.5, -h * 0.5, w, h);
                            p.shadow(Rect::new(rr.x, rr.y + 14.0, w, h), widgets::RADIUS, 26.0, rgba(0, 0.35));
                            widgets::draw(p, &fake, rr, &cx);
                            p.pop_xf();
                        }
                    }
                }
            }
        }
    }

    pub fn overlay_blur_rects(&self) -> Vec<(Rect, f32)> {
        match &self.mode {
            Mode::Normal => Vec::new(),
            Mode::Menu(m) => vec![(self.menu_geom(m).0, 10.0)],
            Mode::Edit => vec![(self.gal_layout().panel, 26.0)],
            Mode::Settings(st) => self.set_geom(st).map(|g| vec![(g.panel, 18.0)]).unwrap_or_default(),
        }
    }

    pub fn flush(&mut self) {
        if self.region_dirty {
            self.region_dirty = false;
            self.update_regions();
            self.desk_dirty = true;
            self.over_dirty = true;
        }
        if self.desk_dirty || self.over_dirty {
            self.gpu.sync_images(&mut self.images);
        }
        if self.desk_dirty && self.ready(Which::Desk) {
            self.desk_dirty = false;
            self.render(Which::Desk);
        }
        if self.over_dirty && self.ready(Which::Over) {
            self.over_dirty = false;
            self.render(Which::Over);
        }
    }

    /// False while the previous frame has not been shown (frame callback pending).
    fn ready(&mut self, which: Which) -> bool {
        match self.surf_mut(which) {
            Some(s) => match s.frame_pending {
                // safety net in case a callback is lost while visible
                Some(t) => t.elapsed() > Duration::from_secs(30),
                None => true,
            },
            None => false,
        }
    }

    /// Draws a surface off-screen: (width, height, BGRA premultiplied). For test captures that
    /// must not disturb what is on the screen.
    #[allow(dead_code)]
    pub fn render_pixels(&mut self, which: Which) -> Option<(u32, u32, Vec<u8>)> {
        let (w, h, scale) = self.surf_mut(which).map(|s| (s.w, s.h, s.scale))?;
        let (pw, ph) = ((w as f32 * scale) as u32, (h as f32 * scale) as u32);
        self.gpu.sync_images(&mut self.images);
        let mut canvas = self.gpu.create_offscreen(pw, ph);
        let mut text = self.text.take()?;
        let mut p = Painter::new(&mut text, scale);
        match which {
            Which::Desk => self.draw_desk(&mut p),
            _ => self.draw_over(&mut p),
        }
        let mut px = vec![0u8; (pw * ph * 4) as usize];
        self.gpu.render(&mut canvas, &mut p, Some(&mut px));
        drop(p);
        self.text = Some(text);
        Some((pw, ph, px))
    }

    fn render(&mut self, which: Which) {
        let scale = match which {
            Which::Desk => self.desk.as_ref(),
            Which::Over => self.over.as_ref(),
            Which::None => None,
        }
        .filter(|s| s.canvas.is_some())
        .map(|s| s.scale);
        let Some(scale) = scale else { return };
        let mut text = self.text.take().unwrap();
        let mut p = Painter::new(&mut text, scale);
        // Painter borrows the text system; drawing code reads it through the painter.
        let me: &App = self;
        match which {
            Which::Desk => me.draw_desk(&mut p),
            _ => {
                // Windows: layered windows let clicks through fully transparent pixels, so the
                // overlay gets an invisible floor to catch clicks outside the menu or panels
                if cfg!(windows) {
                    let (sw, sh) = me.screen();
                    p.rrect(Rect::new(0.0, 0.0, sw, sh), 0.0, [0.0, 0.0, 0.0, 0.006]);
                }
                me.draw_over(&mut p)
            }
        }
        let overflow = p.text.overflow;
        self.present(which, &mut p);
        drop(p);
        self.text = Some(text);
        if overflow {
            match which {
                Which::Desk => self.desk_dirty = true,
                _ => self.over_dirty = true,
            }
        }
    }

    // ------------------------------------------------------------ input
    pub fn on_key(&mut self, sym: Key, utf8: Option<String>) {
        let typed: Option<String> = utf8.filter(|s| !s.is_empty() && s.chars().all(|c| !c.is_control()));
        match &mut self.mode {
            Mode::Settings(st) => {
                if sym == Key::Escape {
                    self.set_mode(Mode::Normal);
                    return;
                }
                if sym == Key::Backspace {
                    st.query.pop();
                } else if sym == Key::Enter {
                    st.last_key = Instant::now() - Duration::from_secs(1);
                    if let Some(first) = st.results.first().cloned() {
                        let (id, slot) = (st.wid, st.slot);
                        if st.sent == st.query.trim() {
                            self.apply_place(id, slot, first);
                            self.set_mode(Mode::Normal);
                            return;
                        }
                    }
                } else if let Some(t) = typed {
                    st.query.push_str(&t);
                }
                st.last_key = Instant::now();
                self.over_dirty = true;
            }
            Mode::Edit => {
                if sym == Key::Escape {
                    if self.gal_query.is_empty() {
                        self.set_mode(Mode::Normal);
                    } else {
                        self.gal_query.clear();
                    }
                } else if sym == Key::Backspace {
                    self.gal_query.pop();
                    self.gal_scroll = 0.0;
                } else if let Some(t) = typed {
                    self.gal_query.push_str(&t);
                    self.gal_scroll = 0.0;
                }
                self.over_dirty = true;
            }
            Mode::Menu(_) => {
                if sym == Key::Escape {
                    let back = if let Mode::Menu(m) = &self.mode { m.from_edit } else { false };
                    self.set_mode(if back { Mode::Edit } else { Mode::Normal });
                }
            }
            Mode::Normal => {}
        }
    }

    fn target_at(&self, which: Which, x: f32, y: f32) -> Target {
        match (&self.mode, which) {
            (Mode::Normal, Which::Desk) => self.widget_at(x, y).map(Target::Widget).unwrap_or(Target::Outside),
            (Mode::Menu(m), _) => {
                let (r, rows) = self.menu_geom(m);
                if let Some(i) = rows.iter().position(|rr| rr.contains(x, y)) {
                    Target::MenuItem(i)
                } else if r.contains(x, y) {
                    Target::Inside
                } else {
                    Target::Outside
                }
            }
            (Mode::Settings(st), _) => {
                let Some(g) = self.set_geom(st) else { return Target::Outside };
                if g.done.contains(x, y) {
                    Target::Done
                } else if let Some(i) = g.results.iter().position(|r| r.contains(x, y)) {
                    Target::SetResult(i)
                } else if let Some(i) = g.slots.iter().position(|r| r.contains(x, y)) {
                    Target::SetSlot(i)
                } else if g.panel.contains(x, y) {
                    Target::Inside
                } else {
                    Target::Outside
                }
            }
            (Mode::Edit, _) => {
                let g = self.gal_layout();
                if g.panel.contains(x, y) {
                    if g.done.contains(x, y) {
                        return Target::Done;
                    }
                    if g.search.contains(x, y) {
                        return Target::Search;
                    }
                    if let Some((_, c)) = g.cats.iter().find(|(r, _)| r.contains(x, y)) {
                        return Target::Category(*c);
                    }
                    if g.area.inset(-14.0).contains(x, y) {
                        if let Some((_, k, s)) = g.previews.iter().find(|(r, _, _)| r.contains(x, y)) {
                            return Target::Preview(*k, *s);
                        }
                    }
                    return Target::Inside;
                }
                for w in self.cfg.widgets.iter().rev() {
                    let r = self.wrect(w);
                    if (x - r.x - 3.0).powi(2) + (y - r.y - 3.0).powi(2) <= 13.0 * 13.0 {
                        return Target::Badge(w.id);
                    }
                    if r.contains(x, y) {
                        return Target::Widget(w.id);
                    }
                }
                Target::Outside
            }
            _ => Target::Outside,
        }
    }

    pub fn on_motion(&mut self, which: Which, x: f32, y: f32) {
        // drag start / update
        if let Some(pr) = &mut self.press {
            if pr.btn == BTN_LEFT && pr.which == which {
                if !pr.moved && ((x - pr.x).abs() > 5.0 || (y - pr.y).abs() > 5.0) {
                    pr.moved = true;
                    let start = match pr.target {
                        Target::Widget(id) => self.cfg.widgets.iter().find(|w| w.id == id).map(|w| (Some(id), w.tipo, w.tam, pr.gx, pr.gy)),
                        Target::Preview(k, s) => Some((None, k, s, pr.gx, pr.gy)),
                        _ => None,
                    };
                    if let Some((id, kind, size, gx, gy)) = start {
                        self.drag = Some(Drag { id, kind, size, gx, gy, x: x - gx, y: y - gy });
                    }
                }
            }
        }
        if let Some(d) = &mut self.drag {
            d.x = x - d.gx;
            d.y = y - d.gy;
            self.set_cursor(Cursor::Grabbing);
            match which {
                Which::Desk => self.desk_dirty = true,
                _ => self.over_dirty = true,
            }
            return;
        }
        let t = self.target_at(which, x, y);
        match &mut self.mode {
            Mode::Menu(m) => {
                let h = if let Target::MenuItem(i) = t { Some(i) } else { None };
                if m.hover != h {
                    m.hover = h;
                    self.over_dirty = true;
                }
            }
            Mode::Settings(st) => {
                let h = if let Target::SetResult(i) = t { Some(i) } else { None };
                if st.hover != h {
                    st.hover = h;
                    self.over_dirty = true;
                }
            }
            _ => {}
        }
        let icon = match t {
            Target::Preview(..) | Target::Badge(_) | Target::Done | Target::Category(_) | Target::SetResult(_) | Target::SetSlot(_) => Cursor::Pointer,
            Target::Search => Cursor::Text,
            _ => Cursor::Default,
        };
        self.set_cursor(icon);
    }

    pub fn on_press(&mut self, which: Which, btn: u32, x: f32, y: f32) {
        let target = self.target_at(which, x, y);
        // grab offsets
        let (gx, gy) = match target {
            Target::Widget(id) => self.widget(id).map(|w| (x - w.x, y - w.y)).unwrap_or((0.0, 0.0)),
            Target::Preview(k, s) => {
                let g = self.gal_layout();
                g.previews
                    .iter()
                    .find(|(_, kk, ss)| *kk == k && *ss == s)
                    .map(|(r, _, _)| ((x - r.x) / g.scale, (y - r.y) / g.scale))
                    .unwrap_or((0.0, 0.0))
            }
            _ => (0.0, 0.0),
        };
        match (&self.mode, btn) {
            (Mode::Normal, BTN_RIGHT) => {
                if let Target::Widget(id) = target {
                    self.open_menu(Some(id), x, y, false);
                }
                return;
            }
            (Mode::Edit, BTN_RIGHT) => {
                if let Target::Widget(id) = target {
                    self.open_menu(Some(id), x, y, true);
                }
                return;
            }
            (Mode::Menu(m), _) => {
                if target == Target::Outside {
                    let back = m.from_edit;
                    let wid = m.wid;
                    self.set_mode(if back { Mode::Edit } else { Mode::Normal });
                    // right-click on another widget re-opens its menu right away
                    let _ = wid;
                    return;
                }
            }
            (Mode::Settings(_), _) => {
                if target == Target::Outside {
                    self.set_mode(Mode::Normal);
                    return;
                }
            }
            _ => {}
        }
        self.press = Some(Press { which, btn, x, y, target, moved: false, gx, gy });
    }

    pub fn on_release(&mut self, which: Which, btn: u32, x: f32, y: f32) {
        let Some(pr) = self.press.take() else { return };
        if pr.btn != btn {
            return;
        }
        if let Some(d) = self.drag.take() {
            self.set_cursor(Cursor::Default);
            match d.id {
                Some(id) => {
                    let (nx, ny) = self.snap(Some(id), d.size, d.x, d.y);
                    if let Some(w) = self.widget_mut(id) {
                        w.x = nx;
                        w.y = ny;
                    }
                    self.after_cfg_change();
                }
                None => {
                    let g = self.gal_layout();
                    if !g.panel.contains(x, y) {
                        self.add_widget(d.kind, d.size, Some((d.x, d.y)));
                    }
                    self.over_dirty = true;
                }
            }
            return;
        }
        let target = self.target_at(which, x, y);
        if target != pr.target {
            return;
        }
        match &self.mode {
            Mode::Normal => {
                if let Target::Widget(id) = target {
                    let act = {
                        let cx = self.ctx();
                        self.widget(id).and_then(|w| widgets::hit(w, self.wrect(w), x, y, &cx))
                    };
                    if let Some(a) = act {
                        self.run_act(a);
                    }
                }
            }
            Mode::Menu(m) => {
                if let Target::MenuItem(i) = target {
                    if let Some(it) = m.items.get(i) {
                        let (a, fe) = (it.act.clone(), m.from_edit);
                        self.run_menu(a, fe);
                    }
                }
            }
            Mode::Settings(st) => {
                let (id, slot) = (st.wid, st.slot);
                match target {
                    Target::Done => self.set_mode(Mode::Normal),
                    Target::SetResult(i) => {
                        if let Some(pl) = st.results.get(i).cloned() {
                            self.apply_place(id, slot, pl);
                            let multi = self.widget(id).map(|w| w.tipo == Kind::Reloj && w.tam == Size::Mediano).unwrap_or(false);
                            if multi {
                                if let Mode::Settings(st) = &mut self.mode {
                                    st.query.clear();
                                    st.results.clear();
                                    st.sent.clear();
                                }
                            } else {
                                self.set_mode(Mode::Normal);
                            }
                        }
                    }
                    Target::SetSlot(i) => {
                        if let Mode::Settings(st) = &mut self.mode {
                            st.slot = i;
                        }
                    }
                    _ => {}
                }
                self.over_dirty = true;
            }
            Mode::Edit => {
                match target {
                    Target::Done | Target::Outside => self.set_mode(Mode::Normal),
                    Target::Badge(id) => self.remove_widget(id),
                    Target::Category(c) => {
                        self.gal_cat = c;
                        self.gal_query.clear();
                        self.gal_scroll = 0.0;
                    }
                    Target::Preview(k, s) => self.add_widget(k, s, None),
                    _ => {}
                }
                self.over_dirty = true;
            }
        }
    }

    pub fn on_scroll(&mut self, which: Which, x: f32, y: f32, dx: f32, dy: f32) {
        if !matches!(self.mode, Mode::Edit) || which != Which::Over {
            return;
        }
        let g = self.gal_layout();
        if g.panel.contains(x, y) {
            let max = (g.content_w - g.area.w).max(0.0);
            self.gal_scroll = (self.gal_scroll + dy + dx).clamp(0.0, max);
            self.over_dirty = true;
        }
    }
}

fn search_glyph(p: &mut Painter, x: f32, y: f32, c: Col) {
    p.circle_stroke(x - 1.0, y - 1.0, 4.6, 1.5, c);
    p.line(x + 2.4, y + 2.4, x + 5.5, y + 5.5, 1.6, c);
}

fn button(p: &mut Painter, r: Rect, label: &str, th: &Theme) {
    p.rrect(r, r.h * 0.5, th.blue);
    p.text(r.cx(), r.y + r.h * 0.5 + 4.5, label, 13.0, W::Semibold, WHITE, Align::Center);
}
