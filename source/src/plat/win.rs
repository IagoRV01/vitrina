//! Windows back-end. Two per-pixel-alpha layered windows: the desktop window (kept at the bottom
//! of the z-order, never activated), only as big as the area the widgets use, because every
//! frame lives in RAM several times; and, while a menu, the gallery or a settings panel is
//! open, a topmost overlay over the whole work area that takes the keyboard.
//! Frames are drawn off-screen with wgpu, read back and handed to UpdateLayeredWindow, which
//! also makes every fully transparent pixel click-through.
//!
//! The window procedure never touches `App`: it queues events that the main loop applies, so
//! re-entrant messages (sent while `App` is borrowed) are always safe.
use crate::app::{App, Cursor, Key, Mode, Which, BTN_LEFT, BTN_RIGHT};
use crate::data::{Msg, IMG_WALL};
use crate::draw::Painter;
use crate::gpu::Canvas;
use crate::util::log;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC, ClientToScreen, SelectObject, AC_SRC_ALPHA,
    AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_BACK, VK_ESCAPE, VK_RETURN,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

// ---------------------------------------------------------------- cross-thread wake-up
/// Sender used by worker threads: queues the message and wakes the GUI thread.
#[derive(Clone)]
pub struct Tx {
    tx: mpsc::Sender<Msg>,
    tid: u32,
}

const WM_WAKE: u32 = WM_APP + 1;
const WM_MOUSELEAVE: u32 = 0x02A3;

impl Tx {
    pub fn send(&self, m: Msg) -> Result<(), ()> {
        self.tx.send(m).map_err(|_| ())?;
        unsafe { PostThreadMessageW(self.tid, WM_WAKE, 0, 0) };
        Ok(())
    }
}

// ---------------------------------------------------------------- state
/// How much the widgets may shrink on a screen where they do not fit.
pub const MIN_ZOOM: f32 = 0.4;

pub struct Plat {
    rx: mpsc::Receiver<Msg>,
    /// test mode: windows live far off-screen and never take focus
    offscreen: bool,
    /// work area of the primary monitor, physical pixels
    area: RECT,
    /// of the primary monitor. Not GetDpiForWindow: Windows leaves a layered window that nobody
    /// moves with the DPI it had before the resolution changed
    dpi: u32,
    /// tests: a made-up screen (`ctl pantalla`)
    fake: Option<(RECT, u32)>,
    wall_sent: Option<String>,
}

impl Plat {
    /// Work area and DPI of the primary monitor at this moment.
    fn now(&self) -> (RECT, u32) {
        self.fake.unwrap_or_else(|| (work_area(), monitor_dpi()))
    }

    fn moved(&self) -> bool {
        let (a, dpi) = self.now();
        let b = self.area;
        dpi != self.dpi || (a.left, a.top, a.right, a.bottom) != (b.left, b.top, b.right, b.bottom)
    }

    /// The work area as our windows see it: position (moved away in test mode) and size.
    fn full(&self) -> (i32, i32, u32, u32) {
        let a = self.area;
        let d = if self.offscreen { -32000 } else { 0 };
        (a.left + d, a.top + d, (a.right - a.left).max(1) as u32, (a.bottom - a.top).max(1) as u32)
    }
}

struct Dib {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    w: u32,
    h: u32,
}

impl Drop for Dib {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bmp);
            DeleteDC(self.dc);
        }
    }
}

pub struct Surf {
    pub canvas: Option<Canvas>,
    pub hwnd: HWND,
    /// logical size
    pub w: u32,
    pub h: u32,
    pub scale: f32,
    pub frame_pending: Option<Instant>,
    /// the window itself, in physical screen pixels (`w`×`h` is always the whole work area)
    x: i32,
    y: i32,
    pw: u32,
    ph: u32,
    dib: Option<Dib>,
}

impl Drop for Surf {
    fn drop(&mut self) {
        self.dib = None;
        unsafe { DestroyWindow(self.hwnd) };
    }
}

enum Ev {
    Motion(HWND, f32, f32),
    Leave(HWND),
    Press(HWND, u32, f32, f32),
    Release(HWND, u32, f32, f32),
    Scroll(HWND, f32, f32, f32),
    Key(Key, Option<String>),
    Display,
    Wallpaper,
    Quit,
}

thread_local! {
    static EVENTS: RefCell<VecDeque<Ev>> = const { RefCell::new(VecDeque::new()) };
    static TRACKING: RefCell<Vec<isize>> = const { RefCell::new(Vec::new()) };
    static HIGH_SURROGATE: RefCell<Option<u16>> = const { RefCell::new(None) };
}
static DESK: AtomicIsize = AtomicIsize::new(0);
static DESK_TOP: AtomicBool = AtomicBool::new(false);
static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
static FIRST_FRAME: AtomicBool = AtomicBool::new(false);
/// Explorer's top-level desktop window (the one holding the icons, SHELLDLL_DefView).
static DESK_HOST: AtomicIsize = AtomicIsize::new(0);

unsafe extern "system" fn find_host_cb(h: HWND, out: LPARAM) -> windows_sys::Win32::Foundation::BOOL {
    let view = wide("SHELLDLL_DefView");
    if !FindWindowExW(h, std::ptr::null_mut(), view.as_ptr(), std::ptr::null()).is_null() {
        *(out as *mut isize) = h as isize;
        return 0;
    }
    1
}

/// Finds the desktop window: Progman, or the WorkerW that holds the icons on some setups.
fn desktop_host() -> HWND {
    let cur = DESK_HOST.load(Ordering::Relaxed) as HWND;
    if !cur.is_null() && unsafe { IsWindow(cur) } != 0 {
        return cur;
    }
    let mut found: isize = 0;
    unsafe { EnumWindows(Some(find_host_cb), &mut found as *mut isize as LPARAM) };
    if found == 0 {
        let pm = wide("Progman");
        found = unsafe { FindWindowW(pm.as_ptr(), std::ptr::null()) } as isize;
    }
    DESK_HOST.store(found, Ordering::Relaxed);
    found as HWND
}

/// Where the desktop window must go in the z-order: right above the desktop, so it shows over
/// the wallpaper but under every application. None = it is already there.
fn place_after(desk: HWND) -> Option<HWND> {
    let host = desktop_host();
    if host.is_null() {
        return Some(HWND_BOTTOM);
    }
    let prev = unsafe { GetWindow(host, GW_HWNDPREV) };
    if prev == desk {
        return None;
    }
    Some(if prev.is_null() { HWND_TOP } else { prev })
}
static CURSOR: AtomicIsize = AtomicIsize::new(0);

fn push(e: Ev) {
    EVENTS.with(|q| q.borrow_mut().push_back(e));
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn lo(v: isize) -> i32 {
    (v & 0xffff) as i16 as i32
}

fn hi(v: isize) -> i32 {
    ((v >> 16) & 0xffff) as i16 as i32
}

/// Mouse position of a message in screen pixels: the desktop window moves with its widgets, so
/// client coordinates would jump between queueing and handling.
fn at(hwnd: HWND, lp: LPARAM) -> (f32, f32) {
    let mut pt = POINT { x: lo(lp), y: hi(lp) };
    unsafe { ClientToScreen(hwnd, &mut pt) };
    (pt.x as f32, pt.y as f32)
}

// ---------------------------------------------------------------- window procedure
unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let is_desk = hwnd as isize == DESK.load(Ordering::Relaxed);
    match msg {
        WM_MOUSEMOVE => {
            let key = hwnd as isize;
            let tracked = TRACKING.with(|t| t.borrow().contains(&key));
            if !tracked {
                let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                TrackMouseEvent(&mut tme);
                TRACKING.with(|t| t.borrow_mut().push(key));
            }
            let (x, y) = at(hwnd, lp);
            push(Ev::Motion(hwnd, x, y));
            0
        }
        WM_MOUSELEAVE => {
            let key = hwnd as isize;
            TRACKING.with(|t| t.borrow_mut().retain(|k| *k != key));
            push(Ev::Leave(hwnd));
            0
        }
        WM_LBUTTONDOWN | WM_RBUTTONDOWN => {
            SetCapture(hwnd);
            let b = if msg == WM_LBUTTONDOWN { BTN_LEFT } else { BTN_RIGHT };
            let (x, y) = at(hwnd, lp);
            push(Ev::Press(hwnd, b, x, y));
            0
        }
        WM_LBUTTONUP | WM_RBUTTONUP => {
            ReleaseCapture();
            let b = if msg == WM_LBUTTONUP { BTN_LEFT } else { BTN_RIGHT };
            let (x, y) = at(hwnd, lp);
            push(Ev::Release(hwnd, b, x, y));
            0
        }
        WM_MOUSEWHEEL => {
            let delta = hi(wp as isize) as f32 / 120.0;
            push(Ev::Scroll(hwnd, lo(lp) as f32, hi(lp) as f32, -delta * 40.0));
            0
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let k = match wp as u16 {
                VK_ESCAPE => Some(Key::Escape),
                VK_RETURN => Some(Key::Enter),
                VK_BACK => Some(Key::Backspace),
                _ => None,
            };
            if let Some(k) = k {
                push(Ev::Key(k, None));
                return 0;
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_CHAR => {
            let u = wp as u16;
            if (0xD800..0xDC00).contains(&u) {
                HIGH_SURROGATE.with(|h| *h.borrow_mut() = Some(u));
            } else {
                let units: Vec<u16> = match HIGH_SURROGATE.with(|h| h.borrow_mut().take()) {
                    Some(h) if (0xDC00..0xE000).contains(&u) => vec![h, u],
                    _ => vec![u],
                };
                let s = String::from_utf16_lossy(&units);
                if s.chars().all(|c| !c.is_control()) {
                    push(Ev::Key(Key::Other, Some(s)));
                }
            }
            0
        }
        WM_SETCURSOR => {
            if (lp & 0xffff) as u32 == HTCLIENT {
                let c = CURSOR.load(Ordering::Relaxed);
                SetCursor(if c != 0 { c as HCURSOR } else { LoadCursorW(std::ptr::null_mut(), IDC_ARROW) });
                return 1;
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_MOUSEACTIVATE if is_desk => MA_NOACTIVATE as LRESULT,
        WM_WINDOWPOSCHANGING if is_desk && !DESK_TOP.load(Ordering::Relaxed) => {
            // keep the widgets just above the desktop (wallpaper + icons) and under every app
            let wp = &mut *(lp as *mut WINDOWPOS);
            if wp.flags & SWP_NOZORDER == 0 {
                match place_after(hwnd) {
                    Some(after) => wp.hwndInsertAfter = after,
                    None => wp.flags |= SWP_NOZORDER,
                }
            }
            0
        }
        WM_DISPLAYCHANGE | WM_DPICHANGED => {
            push(Ev::Display);
            0
        }
        WM_SETTINGCHANGE => {
            if wp as u32 == SPI_SETDESKWALLPAPER {
                push(Ev::Wallpaper);
            }
            if wp as u32 == SPI_SETWORKAREA {
                push(Ev::Display);
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_CLOSE => {
            if !is_desk {
                push(Ev::Key(Key::Escape, None));
            }
            0
        }
        WM_ENDSESSION => {
            if wp != 0 {
                push(Ev::Quit);
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

const CLASS: &str = "VitrinaWidgets";

fn register_class() {
    let name = wide(CLASS);
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: 0,
        lpfnWndProc: Some(wndproc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: unsafe { GetModuleHandleW(std::ptr::null()) },
        hIcon: std::ptr::null_mut(),
        hCursor: std::ptr::null_mut(),
        hbrBackground: std::ptr::null_mut(),
        lpszMenuName: std::ptr::null(),
        lpszClassName: name.as_ptr(),
        hIconSm: std::ptr::null_mut(),
    };
    unsafe { RegisterClassExW(&wc) };
}

fn work_area() -> RECT {
    let mut r = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
    unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut r as *mut RECT as *mut c_void, 0) };
    r
}

fn monitor_dpi() -> u32 {
    use windows_sys::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTOPRIMARY};
    use windows_sys::Win32::UI::HiDpi::MDT_EFFECTIVE_DPI;
    let (mut x, mut y) = (96u32, 96u32);
    unsafe { GetDpiForMonitor(MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY), MDT_EFFECTIVE_DPI, &mut x, &mut y) };
    x.max(96)
}

// ---------------------------------------------------------------- start-up
pub fn run(open_editor: bool) {
    START.get_or_init(Instant::now);
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let tid = unsafe { GetCurrentThreadId() };
    // make sure this thread has a message queue before anyone posts to it
    let mut msg: MSG = unsafe { std::mem::zeroed() };
    unsafe { PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_NOREMOVE) };
    let (stx, rx) = mpsc::channel::<Msg>();
    let tx = Tx { tx: stx, tid };
    if let Err(e) = crate::ipc::serve(tx.clone()) {
        log(&format!("control: {e}"));
        if e.contains("ya hay") {
            return;
        }
    }
    register_class();
    let offscreen = std::env::var_os("VITRINA_OFFSCREEN").is_some();
    let plat = Plat { rx, offscreen, area: work_area(), dpi: monitor_dpi(), fake: None, wall_sent: None };
    let mut app = App::new(plat, tx, open_editor);
    let desk = app.make_surf(true);
    DESK.store(desk.hwnd as isize, Ordering::Relaxed);
    app.desk = Some(desk);
    app.fit_surfaces();
    app.desk_ready();
    app.send_wallpaper();

    while !app.exit {
        while unsafe { PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) } != 0 {
            if msg.message == WM_QUIT {
                app.exit = true;
            }
            unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        app.apply_events();
        while let Ok(m) = app.plat.rx.try_recv() {
            app.on_msg(m);
        }
        app.tick();
        app.flush();
        if app.exit {
            break;
        }
        let now = chrono::Local::now();
        let ms = 1000 - now.timestamp_subsec_millis().min(999) + 3;
        unsafe { MsgWaitForMultipleObjectsEx(0, std::ptr::null(), ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
    }
    app.over = None;
    app.desk = None;
    crate::ipc::cleanup();
}

impl App {
    fn make_surf(&mut self, desk: bool) -> Surf {
        let (x, y, aw, ah) = self.plat.full();
        // the desktop window gets its real size with the first frame (see `present`)
        let (pw, ph) = if desk { (1, 1) } else { (aw, ah) };
        let mut ex = WS_EX_LAYERED | WS_EX_TOOLWINDOW;
        if desk || self.plat.offscreen {
            ex |= WS_EX_NOACTIVATE;
        }
        if !desk {
            ex |= WS_EX_TOPMOST;
        }
        let class = wide(CLASS);
        let title = wide(if desk { "Vitrina" } else { "Vitrina — editor" });
        let hwnd = unsafe {
            CreateWindowExW(
                ex,
                class.as_ptr(),
                title.as_ptr(),
                WS_POPUP,
                x,
                y,
                pw as i32,
                ph as i32,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null(),
            )
        };
        if hwnd.is_null() {
            log("no se pudo crear la ventana");
        }
        unsafe {
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            if desk {
                if let Some(after) = place_after(hwnd) {
                    SetWindowPos(hwnd, after, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                }
            } else if !self.plat.offscreen {
                SetForegroundWindow(hwnd);
            }
        }
        let scale = self.px_scale();
        let canvas = Some(self.gpu.create_offscreen(pw, ph));
        Surf {
            canvas,
            hwnd,
            w: (aw as f32 / scale).round() as u32,
            h: (ah as f32 / scale).round() as u32,
            scale,
            frame_pending: None,
            x,
            y,
            pw,
            ph,
            dib: None,
        }
    }

    /// Re-reads the work area and DPI; the next frame moves and resizes the windows to match.
    fn fit_surfaces(&mut self) {
        (self.plat.area, self.plat.dpi) = self.plat.now();
        let (_, _, pw, ph) = self.plat.full();
        let k = self.plat.dpi as f32 / 96.0;
        self.fit_widgets(((pw as f32 / k).round() as u32, (ph as f32 / k).round() as u32));
        let scale = self.px_scale();
        for s in [self.desk.as_mut(), self.over.as_mut()].into_iter().flatten() {
            s.scale = scale;
            s.w = (pw as f32 / scale).round() as u32;
            s.h = (ph as f32 / scale).round() as u32;
        }
        self.desk_dirty = true;
        self.over_dirty = true;
        self.region_dirty = true;
    }

    /// Physical pixels per widget unit.
    fn px_scale(&self) -> f32 {
        self.plat.dpi.max(96) as f32 / 96.0 * self.zoom
    }

    /// The resolution, the scale, the taskbar or the primary monitor may have changed.
    fn screen_changed(&mut self) {
        if self.plat.moved() {
            // an open menu or gallery was laid out for (and shows a picture of) the old screen
            self.press = None;
            self.drag = None;
            if !matches!(self.mode, Mode::Normal) {
                self.set_mode(Mode::Normal);
            }
        }
        self.fit_surfaces();
        self.plat.wall_sent = None;
        self.send_wallpaper();
    }

    /// Tests (`ctl pantalla ANCHO ALTO PPP`), only off-screen.
    pub fn fake_screen(&mut self, w: i32, h: i32, dpi: u32) {
        if self.plat.offscreen {
            self.plat.fake = (w > 0).then_some((RECT { left: 0, top: 0, right: w, bottom: h }, dpi.max(96)));
        }
    }

    fn which_hwnd(&self, h: HWND) -> Which {
        if self.desk.as_ref().map(|d| d.hwnd == h).unwrap_or(false) {
            Which::Desk
        } else if self.over.as_ref().map(|d| d.hwnd == h).unwrap_or(false) {
            Which::Over
        } else {
            Which::None
        }
    }

    fn apply_events(&mut self) {
        loop {
            let Some(e) = EVENTS.with(|q| q.borrow_mut().pop_front()) else { break };
            let (ox, oy, _, _) = self.plat.full();
            let (ox, oy) = (ox as f32, oy as f32);
            let sc = |app: &App, h: HWND| -> (Which, f32) {
                let w = app.which_hwnd(h);
                let s = match w {
                    Which::Desk => app.desk.as_ref().map(|s| s.scale),
                    Which::Over => app.over.as_ref().map(|s| s.scale),
                    Which::None => None,
                };
                (w, s.unwrap_or(1.0))
            };
            match e {
                Ev::Motion(h, x, y) => {
                    let (w, s) = sc(self, h);
                    if w == Which::None {
                        continue;
                    }
                    let (x, y) = ((x - ox) / s, (y - oy) / s);
                    if self.ptr_on != w {
                        self.ptr_on = w;
                        self.cursor = None;
                    }
                    self.ptr = (x, y);
                    self.on_motion(w, x, y);
                }
                Ev::Leave(h) => {
                    if self.ptr_on == self.which_hwnd(h) {
                        self.ptr_on = Which::None;
                    }
                }
                Ev::Press(h, b, x, y) => {
                    let (w, s) = sc(self, h);
                    if w != Which::None {
                        self.on_press(w, b, (x - ox) / s, (y - oy) / s);
                    }
                }
                Ev::Release(h, b, x, y) => {
                    let (w, s) = sc(self, h);
                    if w != Which::None {
                        self.on_release(w, b, (x - ox) / s, (y - oy) / s);
                    }
                }
                Ev::Scroll(h, x, y, dy) => {
                    let (w, s) = sc(self, h);
                    if w != Which::None {
                        self.on_scroll(w, (x - ox) / s, (y - oy) / s, 0.0, dy);
                    }
                }
                Ev::Key(k, t) => self.on_key(k, t),
                Ev::Display => self.screen_changed(),
                Ev::Wallpaper => {
                    self.plat.wall_sent = None;
                    self.send_wallpaper();
                }
                Ev::Quit => self.exit = true,
            }
        }
    }

    pub fn set_cursor(&mut self, c: Cursor) {
        if self.cursor == Some(c) {
            return;
        }
        self.cursor = Some(c);
        let id = match c {
            Cursor::Default => IDC_ARROW,
            Cursor::Pointer => IDC_HAND,
            Cursor::Text => IDC_IBEAM,
            Cursor::Grabbing => IDC_SIZEALL,
        };
        let h = unsafe { LoadCursorW(std::ptr::null_mut(), id) };
        CURSOR.store(h as isize, Ordering::Relaxed);
        if self.ptr_on != Which::None {
            unsafe { SetCursor(h) };
        }
    }

    /// Opens or closes the overlay window for the current mode.
    pub fn plat_mode_changed(&mut self) {
        if matches!(self.mode, Mode::Normal) {
            self.over = None;
            self.images.remove(&crate::data::IMG_SCREEN);
            return;
        }
        match &self.over {
            Some(o) => {
                if !self.plat.offscreen {
                    unsafe { SetForegroundWindow(o.hwnd) };
                }
            }
            None => {
                self.images.remove(&crate::data::IMG_SCREEN);
                if self.cfg.vidrio && !self.plat.offscreen {
                    self.grab_screen();
                }
                let s = self.make_surf(false);
                self.over = Some(s);
            }
        }
        self.over_dirty = true;
    }

    /// Explorer may restack the desktop (start-up, a full-screen game, "show desktop"): put the
    /// widgets back right above it, and show the window again if something hid it.
    pub fn plat_tick(&mut self) {
        // the messages about a new screen can come before Windows has finished changing it
        if self.plat.moved() {
            self.screen_changed();
        }
        if DESK_TOP.load(Ordering::Relaxed) {
            return;
        }
        let Some(d) = &self.desk else { return };
        unsafe {
            if IsWindowVisible(d.hwnd) == 0 {
                ShowWindow(d.hwnd, SW_SHOWNOACTIVATE);
                self.desk_dirty = true;
            }
            if let Some(after) = place_after(d.hwnd) {
                SetWindowPos(d.hwnd, after, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }
    }

    /// Windows hit-tests layered windows by their alpha, so no input region is needed.
    pub fn update_regions(&mut self) {}

    pub fn set_desk_top(&mut self, top: bool) {
        DESK_TOP.store(top, Ordering::Relaxed);
        if let Some(d) = &self.desk {
            unsafe {
                if top {
                    SetWindowPos(d.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                } else {
                    SetWindowPos(d.hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                    if let Some(after) = place_after(d.hwnd) {
                        SetWindowPos(d.hwnd, after, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                    }
                }
            }
        }
        self.desk_dirty = true;
    }

    /// Where the desktop window goes: around the widgets and their shadows. While one is being
    /// dragged it covers everything, so it does not have to be reallocated on every move.
    fn desk_rect(&self) -> (i32, i32, u32, u32) {
        let (x, y, w, h) = self.plat.full();
        if self.drag.is_some() {
            return (x, y, w, h);
        }
        if matches!(self.mode, Mode::Edit) || self.cfg.widgets.is_empty() {
            return (x, y, 1, 1);
        }
        const MARGIN: f32 = 32.0;
        let k = self.px_scale();
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for r in self.cfg.widgets.iter().map(|c| self.wrect(c)) {
            (x0, y0) = (x0.min(r.x - MARGIN), y0.min(r.y - MARGIN));
            (x1, y1) = (x1.max(r.right() + MARGIN), y1.max(r.bottom() + MARGIN));
        }
        let cl = |v: f32, max: u32| (v * k).clamp(0.0, max as f32);
        let (l, t) = (cl(x0, w).floor() as i32, cl(y0, h).floor() as i32);
        let (r, b) = (cl(x1, w).ceil() as i32, cl(y1, h).ceil() as i32);
        (x + l, y + t, (r - l).max(1) as u32, (b - t).max(1) as u32)
    }

    /// Renders off-screen and pushes the pixels to the layered window.
    pub fn present(&mut self, which: Which, p: &mut Painter) {
        let (fx, fy, fw, fh) = self.plat.full();
        let (x, y, w, h) = if which == Which::Desk { self.desk_rect() } else { (fx, fy, fw, fh) };
        let surf = match which {
            Which::Desk => self.desk.as_mut(),
            _ => self.over.as_mut(),
        };
        let Some(s) = surf else { return };
        let Some(c) = s.canvas.as_mut() else { return };
        self.gpu.resize(c, w, h);
        (s.x, s.y, s.pw, s.ph) = (x, y, w, h);
        c.origin = ((x - fx) as f32, (y - fy) as f32);
        unsafe {
            let screen = GetDC(std::ptr::null_mut());
            if s.dib.as_ref().map(|d| d.w != s.pw || d.h != s.ph).unwrap_or(true) {
                s.dib = None;
                let dc = CreateCompatibleDC(screen);
                let mut bmi: BITMAPINFO = std::mem::zeroed();
                bmi.bmiHeader = BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: s.pw as i32,
                    biHeight: -(s.ph as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    biSizeImage: 0,
                    biXPelsPerMeter: 0,
                    biYPelsPerMeter: 0,
                    biClrUsed: 0,
                    biClrImportant: 0,
                };
                let mut bits: *mut c_void = std::ptr::null_mut();
                let bmp = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
                if bmp.is_null() || bits.is_null() {
                    DeleteDC(dc);
                    ReleaseDC(std::ptr::null_mut(), screen);
                    log("CreateDIBSection falló");
                    return;
                }
                let old = SelectObject(dc, bmp);
                s.dib = Some(Dib { dc, bmp, old, bits: bits as *mut u8, w: s.pw, h: s.ph });
            }
            let d = s.dib.as_ref().unwrap();
            self.gpu.render(c, p, Some(std::slice::from_raw_parts_mut(d.bits, (d.w * d.h * 4) as usize)));
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
            let pos = POINT { x: s.x, y: s.y };
            let size = SIZE { cx: s.pw as i32, cy: s.ph as i32 };
            let src = POINT { x: 0, y: 0 };
            if UpdateLayeredWindow(s.hwnd, screen, &pos, &size, d.dc, &src, 0, &blend, ULW_ALPHA) == 0 {
                log("UpdateLayeredWindow falló");
            } else if !FIRST_FRAME.swap(true, Ordering::Relaxed) {
                log(&format!("primer fotograma a los {} ms", START.get().map(|t| t.elapsed().as_millis()).unwrap_or(0)));
            }
            ReleaseDC(std::ptr::null_mut(), screen);
        }
    }

    /// Copies what is on screen now (kept in memory only) so the menu and gallery glass can
    /// blur the windows under them: Windows offers no per-pixel compositor blur.
    fn grab_screen(&mut self) {
        use windows_sys::Win32::Graphics::Gdi::{SetStretchBltMode, StretchBlt, HALFTONE, SRCCOPY};
        let a = self.plat.area;
        let (aw, ah) = (a.right - a.left, a.bottom - a.top);
        let k = 96.0 / self.plat.dpi.max(96) as f32;
        let (w, h) = ((aw as f32 * k).max(8.0) as i32, (ah as f32 * k).max(8.0) as i32);
        let mut px = vec![0u8; (w * h * 4) as usize];
        let ok = unsafe {
            let screen = GetDC(std::ptr::null_mut());
            let dc = CreateCompatibleDC(screen);
            let mut bmi: BITMAPINFO = std::mem::zeroed();
            bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bmi.bmiHeader.biWidth = w;
            bmi.bmiHeader.biHeight = -h;
            bmi.bmiHeader.biPlanes = 1;
            bmi.bmiHeader.biBitCount = 32;
            bmi.bmiHeader.biCompression = BI_RGB;
            let mut bits: *mut c_void = std::ptr::null_mut();
            let bmp = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
            let mut ok = false;
            if !bmp.is_null() && !bits.is_null() {
                let old = SelectObject(dc, bmp);
                SetStretchBltMode(dc, HALFTONE as _);
                ok = StretchBlt(dc, 0, 0, w, h, screen, a.left, a.top, aw, ah, SRCCOPY) != 0;
                if ok {
                    std::ptr::copy_nonoverlapping(bits as *const u8, px.as_mut_ptr(), px.len());
                }
                SelectObject(dc, old);
                DeleteObject(bmp);
            }
            DeleteDC(dc);
            ReleaseDC(std::ptr::null_mut(), screen);
            ok
        };
        if !ok {
            return;
        }
        for c in px.chunks_exact_mut(4) {
            c.swap(0, 2);
            c[3] = 255;
        }
        self.img_gen += 1;
        self.images.insert(crate::data::IMG_SCREEN, crate::gpu::ImgData { w: w as u32, h: h as u32, rgba: px, gen: self.img_gen });
    }

    /// `ctl shot desk|over FILE.png`: the last frame, composited over the wallpaper.
    pub fn shot(&mut self, which: Which, path: &str) -> Result<(), String> {
        let s = match which {
            Which::Desk => self.desk.as_ref(),
            _ => self.over.as_ref(),
        }
        .ok_or("no hay superficie")?;
        if s.dib.is_none() {
            return Err("todavía no hay fotograma".into());
        }
        let (fx, fy, w, h) = self.plat.full();
        let mut bg = wallpaper_image(w, h, &self.plat).unwrap_or_else(|| image::RgbaImage::from_pixel(w, h, image::Rgba([90, 110, 140, 255])));
        // what each window really shows, where it is: the desktop one lies over the wallpaper,
        // the overlay also over the desktop widgets
        let desk = self.desk.as_ref().filter(|_| which == Which::Over);
        for s in desk.into_iter().chain([s]) {
            let Some(d) = &s.dib else { continue };
            let px = unsafe { std::slice::from_raw_parts(d.bits, (d.w * d.h * 4) as usize) };
            for (i, b) in px.chunks_exact(4).enumerate() {
                let (x, y) = (s.x - fx + (i as u32 % d.w) as i32, s.y - fy + (i as u32 / d.w) as i32);
                if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 {
                    continue;
                }
                let o = bg.get_pixel_mut(x as u32, y as u32);
                let a = b[3] as f32 / 255.0;
                for (k, src) in [b[2], b[1], b[0]].iter().enumerate() {
                    o[k] = (*src as f32 + o[k] as f32 * (1.0 - a)).round().min(255.0) as u8;
                }
            }
        }
        bg.save(path).map_err(|e| e.to_string())
    }

    /// Decodes the wallpaper in the background; it arrives as image IMG_WALL.
    fn send_wallpaper(&mut self) {
        let path = wallpaper_path();
        if self.plat.wall_sent.as_deref() == Some(path.as_str()) {
            return;
        }
        self.plat.wall_sent = Some(path);
        let tx = self.tx.clone();
        // one texel per logical pixel: the glass always blurs a little
        let k = 96.0 / self.plat.dpi.max(96) as f32;
        let (w, h) = (((self.plat.area.right - self.plat.area.left) as f32 * k).max(8.0) as u32, ((self.plat.area.bottom - self.plat.area.top) as f32 * k).max(8.0) as u32);
        let geo = WallGeo { area: self.plat.area };
        std::thread::spawn(move || {
            if let Some(img) = wallpaper_scaled(w, h, &geo) {
                let _ = tx.send(Msg::Image { id: IMG_WALL, w: img.width(), h: img.height(), rgba: img.into_raw() });
            }
        });
    }
}

struct WallGeo {
    area: RECT,
}

fn wallpaper_path() -> String {
    // tests: try the glass on another picture without touching the user's desktop
    if let Ok(p) = std::env::var("VITRINA_WALL") {
        return p;
    }
    let mut buf = [0u16; 520];
    unsafe { SystemParametersInfoW(SPI_GETDESKWALLPAPER, buf.len() as u32, buf.as_mut_ptr() as *mut c_void, 0) };
    let n = buf.iter().position(|c| *c == 0).unwrap_or(0);
    String::from_utf16_lossy(&buf[..n])
}

/// The wallpaper as Windows shows it with "Fill" (cover the monitor), cropped to the work area
/// and scaled to w×h. Solid-colour desktops give a flat image.
fn wallpaper_scaled(w: u32, h: u32, geo: &WallGeo) -> Option<image::RgbaImage> {
    let path = wallpaper_path();
    let mon = monitor_rect();
    let (mw, mh) = ((mon.right - mon.left).max(1) as f32, (mon.bottom - mon.top).max(1) as f32);
    let img = if path.is_empty() {
        None
    } else {
        image::ImageReader::open(&path).ok().and_then(|r| r.with_guessed_format().ok()).and_then(|r| r.decode().ok())
    };
    let Some(img) = img else {
        let c = reg_string(r"Control Panel\Colors", "Background")
            .map(|s| s.split_whitespace().filter_map(|v| v.parse::<u8>().ok()).collect::<Vec<u8>>())
            .filter(|v| v.len() == 3)
            .unwrap_or(vec![0, 0, 0]);
        return Some(image::RgbaImage::from_pixel(w, h, image::Rgba([c[0], c[1], c[2], 255])));
    };
    let (iw, ih) = (img.width() as f32, img.height() as f32);
    let s = (mw / iw).max(mh / ih);
    // area of the work area inside the scaled image
    let ox = (iw * s - mw) / 2.0 + (geo.area.left - mon.left) as f32;
    let oy = (ih * s - mh) / 2.0 + (geo.area.top - mon.top) as f32;
    let (aw, ah) = ((geo.area.right - geo.area.left) as f32, (geo.area.bottom - geo.area.top) as f32);
    let crop = img.crop_imm((ox / s).max(0.0) as u32, (oy / s).max(0.0) as u32, (aw / s).max(1.0) as u32, (ah / s).max(1.0) as u32);
    Some(crop.resize_exact(w, h, image::imageops::FilterType::Triangle).to_rgba8())
}

fn wallpaper_image(w: u32, h: u32, plat: &Plat) -> Option<image::RgbaImage> {
    wallpaper_scaled(w, h, &WallGeo { area: plat.area })
}

fn monitor_rect() -> RECT {
    unsafe { RECT { left: 0, top: 0, right: GetSystemMetrics(SM_CXSCREEN), bottom: GetSystemMetrics(SM_CYSCREEN) } }
}

// ---------------------------------------------------------------- small OS helpers
pub fn shell_open(target: &str) {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    let (op, t) = (wide("open"), wide(target));
    unsafe { ShellExecuteW(std::ptr::null_mut(), op.as_ptr(), t.as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL) };
}

pub fn allow_foreground(pid: u32) {
    unsafe { AllowSetForegroundWindow(pid) };
}

pub fn reg_dword(path: &str, name: &str) -> Option<u32> {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let (p, n) = (wide(path), wide(name));
    let mut v: u32 = 0;
    let mut sz = 4u32;
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, p.as_ptr(), n.as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), &mut v as *mut u32 as *mut c_void, &mut sz) };
    (r == 0).then_some(v)
}

pub fn reg_string(path: &str, name: &str) -> Option<String> {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
    let (p, n) = (wide(path), wide(name));
    let mut buf = [0u16; 1024];
    let mut sz = (buf.len() * 2) as u32;
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, p.as_ptr(), n.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr() as *mut c_void, &mut sz) };
    if r != 0 {
        return None;
    }
    let n = buf.iter().position(|c| *c == 0).unwrap_or(0);
    Some(String::from_utf16_lossy(&buf[..n]))
}

fn reg_set(path: &str, name: &str, value: Option<&str>) -> bool {
    use windows_sys::Win32::System::Registry::{RegDeleteKeyValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ};
    let (p, n) = (wide(path), wide(name));
    let r = unsafe {
        match value {
            Some(v) => {
                let w = wide(v);
                RegSetKeyValueW(HKEY_CURRENT_USER, p.as_ptr(), n.as_ptr(), REG_SZ, w.as_ptr() as *const c_void, (w.len() * 2) as u32)
            }
            None => RegDeleteKeyValueW(HKEY_CURRENT_USER, p.as_ptr(), n.as_ptr()),
        }
    };
    r == 0
}

fn reg_set_dword(path: &str, name: &str, value: Option<u32>) -> bool {
    use windows_sys::Win32::System::Registry::{RegDeleteKeyValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_DWORD};
    let (p, n) = (wide(path), wide(name));
    let r = unsafe {
        match value {
            Some(v) => RegSetKeyValueW(HKEY_CURRENT_USER, p.as_ptr(), n.as_ptr(), REG_DWORD, &v as *const u32 as *const c_void, 4),
            None => RegDeleteKeyValueW(HKEY_CURRENT_USER, p.as_ptr(), n.as_ptr()),
        }
    };
    r == 0
}

/// Explorer waits ~10 s (and for the system to go idle) before starting the apps of the Run key.
/// Vitrina asks it not to, for this user, so the widgets are there as soon as the desktop is.
/// Only values Vitrina created are removed again on uninstall.
const SERIALIZE_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Serialize";

fn fast_startup(on: bool) {
    for name in ["StartupDelayInMSec", "WaitForIdleState"] {
        let ours = reg_string(UNINSTALL_KEY, &format!("Creado{name}")).is_some();
        if on {
            if reg_dword(SERIALIZE_KEY, name).is_none() {
                reg_set_dword(SERIALIZE_KEY, name, Some(0));
                reg_set(UNINSTALL_KEY, &format!("Creado{name}"), Some("1"));
            } else if !ours {
                // the user (or another tool) set it already: leave their choice alone
            }
        } else if ours {
            reg_set_dword(SERIALIZE_KEY, name, None);
        }
    }
}

/// Command-line output for a GUI-subsystem exe started from a console.
pub fn attach_console() {
    use windows_sys::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
    unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
}

// ---------------------------------------------------------------- install / uninstall
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Vitrina";

pub fn install_dir() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("Programs").join("Vitrina")
}

fn start_menu_link() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default())
        .join(r"Microsoft\Windows\Start Menu\Programs")
        .join("Vitrina.lnk")
}

/// True when this exe is the installed copy.
pub fn is_installed_copy() -> bool {
    let me = std::env::current_exe().ok().and_then(|p| p.canonicalize().ok());
    let inst = install_dir().join("Vitrina.exe").canonicalize().ok();
    me.is_some() && me == inst
}

fn powershell(script: &str) -> bool {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script])
        .creation_flags(0x0800_0000)
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Copies the exe to %LOCALAPPDATA%\Programs\Vitrina, adds it to the Start menu, to the
/// apps list in Settings and to the programs started with Windows. No admin rights needed.
pub fn install() -> Result<std::path::PathBuf, String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = install_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let exe = dir.join("Vitrina.exe");
    // an older copy may be running: ask it to quit and wait for the file to be free
    if crate::ipc::send("quit").is_ok() {
        std::thread::sleep(Duration::from_millis(800));
    }
    let mut copied = false;
    for _ in 0..20 {
        if std::fs::copy(&me, &exe).is_ok() {
            copied = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    if !copied {
        return Err(format!("no se pudo copiar a {}", exe.display()));
    }
    let exe_s = exe.to_string_lossy().to_string();
    let link = start_menu_link();
    let ps = format!(
        "$s=(New-Object -ComObject WScript.Shell).CreateShortcut('{}');$s.TargetPath='{}';$s.WorkingDirectory='{}';$s.Description='Widgets de escritorio';$s.IconLocation='{},0';$s.Save()",
        link.to_string_lossy().replace('\'', "''"),
        exe_s.replace('\'', "''"),
        dir.to_string_lossy().replace('\'', "''"),
        exe_s.replace('\'', "''")
    );
    if !powershell(&ps) {
        log("no se pudo crear el acceso del menú Inicio");
    }
    reg_set(RUN_KEY, "Vitrina", Some(&format!("\"{exe_s}\" --daemon")));
    reg_set(UNINSTALL_KEY, "DisplayName", Some("Vitrina"));
    reg_set(UNINSTALL_KEY, "DisplayVersion", Some(env!("CARGO_PKG_VERSION")));
    reg_set(UNINSTALL_KEY, "Publisher", Some("Iago RV"));
    reg_set(UNINSTALL_KEY, "DisplayIcon", Some(&exe_s));
    reg_set(UNINSTALL_KEY, "InstallLocation", Some(&dir.to_string_lossy()));
    reg_set(UNINSTALL_KEY, "UninstallString", Some(&format!("\"{exe_s}\" --desinstalar")));
    fast_startup(true);
    Ok(exe)
}

/// Removes what `install` added. `all` also deletes the settings, notes and caches.
pub fn uninstall(all: bool) {
    let _ = crate::ipc::send("quit");
    fast_startup(false);
    reg_set(RUN_KEY, "Vitrina", None);
    {
        use windows_sys::Win32::System::Registry::{RegDeleteTreeW, HKEY_CURRENT_USER};
        let k = wide(UNINSTALL_KEY);
        unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, k.as_ptr()) };
    }
    let _ = std::fs::remove_file(start_menu_link());
    if all {
        let _ = std::fs::remove_dir_all(crate::util::config_dir());
        let _ = std::fs::remove_dir_all(crate::util::runtime_dir());
    }
    // the running exe cannot delete itself: let a hidden shell do it a moment later
    let dir = install_dir();
    if dir.exists() {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("cmd.exe")
            .args(["/C", &format!("ping -n 3 127.0.0.1 >NUL & rmdir /S /Q \"{}\"", dir.display())])
            .creation_flags(0x0800_0000)
            .spawn();
    }
}
