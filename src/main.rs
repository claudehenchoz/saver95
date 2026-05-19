#![windows_subsystem = "windows"]
#![allow(unsafe_op_in_unsafe_fn)]

use core::ffi::c_void;
use core::mem::{size_of, zeroed};
use core::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    AC_SRC_OVER, AlphaBlend, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, BitBlt, CreateCompatibleBitmap,
    CreateCompatibleDC, CreateDIBSection, CreateSolidBrush, DIB_RGB_COLORS, DeleteDC, DeleteObject,
    FillRect, GetDC, HBITMAP, HDC, HGDIOBJ, ReleaseDC, SRCCOPY, SelectObject,
};
use windows_sys::Win32::Storage::FileSystem::{GetFileAttributesW, INVALID_FILE_ATTRIBUTES};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows_sys::Win32::System::SystemInformation::GetTickCount64;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::SetActiveWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CREATESTRUCTW, CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DI_NORMAL, DefWindowProcW,
    DestroyIcon, DestroyWindow, DispatchMessageW, DrawIconEx, GWLP_USERDATA, GetClientRect,
    GetCursorPos, GetSystemMetrics, GetWindowLongPtrW, HICON, HMENU, IDC_ARROW,
    IsWindow, LoadCursorW, MB_ICONINFORMATION, MB_OK, MSG, MessageBoxW, MsgWaitForMultipleObjects,
    PM_REMOVE, PeekMessageW, PostQuitMessage, PrivateExtractIconsW, QS_ALLINPUT, RegisterClassExW,
    SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_SHOW,
    SetCursor, SetWindowLongPtrW, ShowCursor, ShowWindow, TranslateMessage,
    WA_INACTIVE, WM_ACTIVATE, WM_CREATE, WM_DESTROY, WM_KEYDOWN, WM_LBUTTONDOWN, WM_MBUTTONDOWN,
    WM_MOUSEMOVE, WM_QUIT, WM_RBUTTONDOWN, WM_SETCURSOR, WM_SYSKEYDOWN, WNDCLASSEXW, WS_CHILD,
    WS_POPUP, WS_VISIBLE,
};

// ---------- wide-string helpers ----------

fn to_wstr(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(core::iter::once(0)).collect()
}

const WCLASS: &[u16] = &[b's' as u16, b'a' as u16, b'v' as u16, b'e' as u16, b'r' as u16, b'9' as u16, b'5' as u16, 0];

// ---------- PRNG (xorshift64) ----------

struct Rng(u64);
impl Rng {
    fn new() -> Self {
        let mut qpc = 0i64;
        unsafe { QueryPerformanceCounter(&mut qpc) };
        let mut s = unsafe { GetTickCount64() } ^ (qpc as u64).wrapping_mul(0x9E3779B97F4A7C15);
        if s == 0 { s = 0xDEADBEEFCAFEBABE; }
        Self(s)
    }
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn range(&mut self, n: usize) -> usize { (self.next_u64() as usize) % n.max(1) }
    fn unit(&mut self) -> f32 { (self.next_u64() >> 40) as f32 / ((1u64 << 24) as f32) }
    fn range_f(&mut self, lo: f32, hi: f32) -> f32 { lo + (hi - lo) * self.unit() }
    fn signed(&mut self) -> f32 { self.unit() * 2.0 - 1.0 }
}

// ---------- icon sources ----------

const ICON_PATHS: &[&str] = &[
    "C:\\Windows\\System32\\shell32.dll",
    "C:\\Windows\\System32\\imageres.dll",
    "C:\\Windows\\System32\\moricons.dll",
    "C:\\Windows\\System32\\pifmgr.dll",
    "C:\\Windows\\explorer.exe",
    "C:\\Windows\\System32\\accessibilitycpl.dll",
];

struct IconSource {
    path: Vec<u16>,
    count: u32,
}

fn enumerate_sources() -> Vec<IconSource> {
    let mut out = Vec::new();
    for p in ICON_PATHS {
        let w = to_wstr(p);
        unsafe {
            let attrs = GetFileAttributesW(w.as_ptr());
            if attrs == INVALID_FILE_ATTRIBUTES { continue; }
            let count = PrivateExtractIconsW(w.as_ptr(), 0, 0, 0, null_mut(), null_mut(), 0, 0);
            if count > 0 {
                out.push(IconSource { path: w, count });
            }
        }
    }
    out
}

fn extract_icons(sources: &[IconSource], rng: &mut Rng, count: usize, size: i32) -> Vec<HICON> {
    let mut out = Vec::with_capacity(count);
    if sources.is_empty() { return out; }
    let mut attempts = 0;
    while out.len() < count && attempts < count * 6 {
        attempts += 1;
        let src = &sources[rng.range(sources.len())];
        let idx = rng.range(src.count as usize) as u32;
        let mut hicon: HICON = null_mut();
        let got = unsafe {
            PrivateExtractIconsW(
                src.path.as_ptr(),
                idx as i32,
                size,
                size,
                &mut hicon,
                null_mut(),
                1,
                0x00000000, // LR_DEFAULTCOLOR
            )
        };
        if got >= 1 && !hicon.is_null() {
            out.push(hicon);
        }
    }
    out
}

fn destroy_icons(icons: &mut Vec<HICON>) {
    for h in icons.drain(..) {
        unsafe { DestroyIcon(h); }
    }
}

// ---------- patterns ----------

#[derive(Clone, Copy, PartialEq)]
enum PatternKind {
    Spiral,
    Bounce,
    Pulse,
    Fireworks,
    Kaleidoscope,
    Attractor,
}
const PATTERNS: &[PatternKind] = &[
    PatternKind::Spiral,
    PatternKind::Bounce,
    PatternKind::Pulse,
    PatternKind::Fireworks,
    PatternKind::Kaleidoscope,
    PatternKind::Attractor,
];

struct Sprite {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    size: f32,
    life: f32, // 1.0 = full, 0.0 = dead (for fireworks/attractor history)
    icon: u32,
    phase: f32,
}

// ---------- app state ----------

enum Mode {
    Fullscreen,
    Preview(#[allow(dead_code)] HWND),
}

struct App {
    rng: Rng,
    mode: Mode,
    width: i32,
    height: i32,

    sources: Vec<IconSource>,
    icons: Vec<HICON>,
    icon_size: i32,

    pattern: PatternKind,
    sprites: Vec<Sprite>,
    pattern_t0: f64,

    mem_dc: HDC,
    mem_bmp: HBITMAP,
    mem_old: HGDIOBJ,
    dim_dc: HDC,
    dim_bmp: HBITMAP,
    dim_old: HGDIOBJ,

    qpf: i64,
    t_start: i64,

    initial_cursor: POINT,
    cursor_ready: bool,
}

unsafe impl Send for App {}
unsafe impl Sync for App {}

impl App {
    fn now_secs(&self) -> f64 {
        let mut c = 0i64;
        unsafe { QueryPerformanceCounter(&mut c) };
        (c - self.t_start) as f64 / self.qpf as f64
    }

    fn pick_new_set(&mut self) {
        destroy_icons(&mut self.icons);
        let n = 1 + self.rng.range(10); // 1..=10
        self.icons = extract_icons(&self.sources, &mut self.rng, n, self.icon_size);
        // pattern picker: skip current
        let cur = self.pattern;
        let mut next = PATTERNS[self.rng.range(PATTERNS.len())];
        if next == cur && PATTERNS.len() > 1 {
            let mut tries = 0;
            while next == cur && tries < 4 {
                next = PATTERNS[self.rng.range(PATTERNS.len())];
                tries += 1;
            }
        }
        self.pattern = next;
        self.sprites.clear();
        self.init_sprites();
        self.pattern_t0 = self.now_secs();
    }

    fn init_sprites(&mut self) {
        let w = self.width as f32;
        let h = self.height as f32;
        let icon_n = self.icons.len().max(1);
        match self.pattern {
            PatternKind::Bounce => {
                for i in 0..icon_n {
                    self.sprites.push(Sprite {
                        x: self.rng.range_f(0.0, w),
                        y: self.rng.range_f(0.0, h),
                        vx: self.rng.range_f(-220.0, 220.0).signum() * self.rng.range_f(120.0, 320.0),
                        vy: self.rng.range_f(-220.0, 220.0).signum() * self.rng.range_f(120.0, 320.0),
                        size: self.rng.range_f(64.0, 160.0),
                        life: 1.0,
                        icon: i as u32,
                        phase: 0.0,
                    });
                }
            }
            PatternKind::Attractor => {
                // Multiple attractor walkers, one per icon
                let n = icon_n.min(4).max(1);
                for i in 0..n {
                    self.sprites.push(Sprite {
                        x: self.rng.range_f(-1.5, 1.5),
                        y: self.rng.range_f(-1.5, 1.5),
                        vx: 0.0, vy: 0.0,
                        size: self.rng.range_f(36.0, 64.0),
                        life: 1.0,
                        icon: (i % icon_n) as u32,
                        // params a,b,c,d packed via phase + others
                        phase: self.rng.range_f(-2.0, 2.0),
                    });
                }
            }
            _ => {}
        }
    }
}

// ---------- WindowProc ----------

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_CREATE {
        let cs = lp as *const CREATESTRUCTW;
        let app_ptr = (*cs).lpCreateParams as isize;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, app_ptr);
        return 0;
    }
    let app_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut App;
    if app_ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    let app = &mut *app_ptr;

    match msg {
        WM_MOUSEMOVE => {
            if matches!(app.mode, Mode::Preview(_)) {
                return 0;
            }
            let mut p = POINT { x: 0, y: 0 };
            GetCursorPos(&mut p);
            if !app.cursor_ready {
                app.initial_cursor = p;
                app.cursor_ready = true;
            } else {
                let dx = (p.x - app.initial_cursor.x).abs();
                let dy = (p.y - app.initial_cursor.y).abs();
                if dx > 4 || dy > 4 {
                    DestroyWindow(hwnd);
                }
            }
        }
        WM_KEYDOWN | WM_SYSKEYDOWN | WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
            if !matches!(app.mode, Mode::Preview(_)) {
                DestroyWindow(hwnd);
            }
        }
        WM_ACTIVATE => {
            let lo = (wp & 0xFFFF) as u32;
            if lo == WA_INACTIVE && !matches!(app.mode, Mode::Preview(_)) {
                DestroyWindow(hwnd);
            }
        }
        WM_SETCURSOR => {
            if !matches!(app.mode, Mode::Preview(_)) {
                SetCursor(null_mut());
                return 1;
            }
        }
        WM_DESTROY => {
            ShowCursor(1);
            PostQuitMessage(0);
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

// ---------- rendering ----------

unsafe fn create_backbuffer(app: &mut App, hwnd: HWND) {
    let dc = GetDC(hwnd);
    app.mem_dc = CreateCompatibleDC(dc);
    app.mem_bmp = CreateCompatibleBitmap(dc, app.width, app.height);
    app.mem_old = SelectObject(app.mem_dc, app.mem_bmp as HGDIOBJ);

    // 1x1 DIB for AlphaBlend dim source
    app.dim_dc = CreateCompatibleDC(dc);
    let mut bi: BITMAPINFO = zeroed();
    bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    bi.bmiHeader.biWidth = 1;
    bi.bmiHeader.biHeight = 1;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    let mut bits: *mut c_void = null_mut();
    app.dim_bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
    if !bits.is_null() {
        *(bits as *mut u32) = 0x00000000; // black, alpha=0 (we use SourceConstantAlpha)
    }
    app.dim_old = SelectObject(app.dim_dc, app.dim_bmp as HGDIOBJ);

    // Initial clear
    let brush = CreateSolidBrush(0x000000);
    let r = RECT { left: 0, top: 0, right: app.width, bottom: app.height };
    FillRect(app.mem_dc, &r, brush);
    DeleteObject(brush as HGDIOBJ);

    ReleaseDC(hwnd, dc);
}

unsafe fn destroy_backbuffer(app: &mut App) {
    if !app.mem_dc.is_null() {
        SelectObject(app.mem_dc, app.mem_old);
        DeleteObject(app.mem_bmp as HGDIOBJ);
        DeleteDC(app.mem_dc);
        app.mem_dc = null_mut();
        app.mem_bmp = null_mut();
    }
    if !app.dim_dc.is_null() {
        SelectObject(app.dim_dc, app.dim_old);
        DeleteObject(app.dim_bmp as HGDIOBJ);
        DeleteDC(app.dim_dc);
        app.dim_dc = null_mut();
        app.dim_bmp = null_mut();
    }
}

#[inline]
fn fsin(x: f32) -> f32 { x.sin() }
#[inline]
fn fcos(x: f32) -> f32 { x.cos() }

unsafe fn draw_icon(mem_dc: HDC, icons: &[HICON], idx: usize, cx: f32, cy: f32, size: f32) {
    if icons.is_empty() { return; }
    let h = icons[idx % icons.len()];
    if h.is_null() { return; }
    let s = size.max(8.0) as i32;
    let x = (cx - size * 0.5) as i32;
    let y = (cy - size * 0.5) as i32;
    DrawIconEx(mem_dc, x, y, h, s, s, 0, null_mut(), DI_NORMAL);
}

unsafe fn dim_backbuffer(app: &App, alpha: u8) {
    let bf = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: alpha,
        AlphaFormat: 0,
    };
    AlphaBlend(
        app.mem_dc, 0, 0, app.width, app.height,
        app.dim_dc, 0, 0, 1, 1, bf,
    );
}

unsafe fn clear_backbuffer(app: &App) {
    let brush = CreateSolidBrush(0x000000);
    let r = RECT { left: 0, top: 0, right: app.width, bottom: app.height };
    FillRect(app.mem_dc, &r, brush);
    DeleteObject(brush as HGDIOBJ);
}

unsafe fn render_frame(hwnd: HWND, app: &mut App) {
    // Pattern cycle every 30s
    let t = app.now_secs();
    let elapsed = t - app.pattern_t0;
    if elapsed > 30.0 {
        app.pick_new_set();
    }

    let icon_n = app.icons.len();
    if icon_n == 0 {
        // Nothing to draw — just black-fill and present.
        clear_backbuffer(app);
    } else {
        let dt = 1.0 / 60.0;
        let pt = (t - app.pattern_t0) as f32;
        let w = app.width as f32;
        let h = app.height as f32;
        let cx = w * 0.5;
        let cy = h * 0.5;

        match app.pattern {
            PatternKind::Spiral => {
                clear_backbuffer(app);
                // Each icon traces its own arm; multiple beads per arm.
                let arms = icon_n.max(1);
                let beads = 28usize;
                let omega = 0.6_f32;
                let base = pt * omega;
                let r_max = (w.min(h)) * 0.48;
                for arm in 0..arms {
                    let arm_off = (arm as f32) * core::f32::consts::TAU / arms as f32;
                    for k in 0..beads {
                        let s = k as f32 / beads as f32; // 0..1 outward
                        let theta = arm_off + base + s * 6.0;
                        let r = r_max * s;
                        let x = cx + r * fcos(theta);
                        let y = cy + r * fsin(theta);
                        let sz = 24.0 + 80.0 * (1.0 - s) + 10.0 * fsin(pt * 1.7 + s * 4.0);
                        draw_icon(app.mem_dc, &app.icons,arm, x, y, sz);
                    }
                }
            }
            PatternKind::Bounce => {
                clear_backbuffer(app);
                for s in app.sprites.iter_mut() {
                    s.x += s.vx * dt;
                    s.y += s.vy * dt;
                    if s.x < s.size * 0.5 { s.x = s.size * 0.5; s.vx = -s.vx; }
                    if s.y < s.size * 0.5 { s.y = s.size * 0.5; s.vy = -s.vy; }
                    if s.x > w - s.size * 0.5 { s.x = w - s.size * 0.5; s.vx = -s.vx; }
                    if s.y > h - s.size * 0.5 { s.y = h - s.size * 0.5; s.vy = -s.vy; }
                }
                for s in app.sprites.iter() {
                    let pulse = 1.0 + 0.08 * fsin(pt * 3.0 + s.phase);
                    draw_icon(app.mem_dc, &app.icons,s.icon as usize, s.x, s.y, s.size * pulse);
                }
            }
            PatternKind::Pulse => {
                clear_backbuffer(app);
                let rings = icon_n.max(1);
                let r_max = (w.min(h)) * 0.45;
                for i in 0..rings {
                    let frac = (i as f32 + 1.0) / rings as f32;
                    let base_r = r_max * frac;
                    let pulse = 1.0 + 0.18 * fsin(pt * (0.8 + 0.4 * i as f32) + i as f32);
                    let r = base_r * pulse;
                    let n_dots = (8 + i * 3).min(28);
                    let omega = if i % 2 == 0 { 0.35 } else { -0.5 };
                    let theta0 = pt * omega + i as f32 * 0.7;
                    let sz = 36.0 + 60.0 * (1.0 - frac);
                    for k in 0..n_dots {
                        let th = theta0 + k as f32 * core::f32::consts::TAU / n_dots as f32;
                        let x = cx + r * fcos(th);
                        let y = cy + r * fsin(th);
                        draw_icon(app.mem_dc, &app.icons,i, x, y, sz);
                    }
                }
            }
            PatternKind::Fireworks => {
                dim_backbuffer(app, 40);
                // spawn bursts
                let spawn_rate = 1.6_f32; // bursts/sec
                if app.rng.unit() < spawn_rate * dt {
                    let bx = app.rng.range_f(w * 0.15, w * 0.85);
                    let by = app.rng.range_f(h * 0.20, h * 0.65);
                    let icon = app.rng.range(icon_n);
                    let n = 14 + app.rng.range(10);
                    let speed = app.rng.range_f(180.0, 360.0);
                    for k in 0..n {
                        let th = k as f32 * core::f32::consts::TAU / n as f32 + app.rng.signed() * 0.1;
                        app.sprites.push(Sprite {
                            x: bx, y: by,
                            vx: speed * fcos(th),
                            vy: speed * fsin(th) - 60.0,
                            size: app.rng.range_f(40.0, 90.0),
                            life: 1.0,
                            icon: icon as u32,
                            phase: 0.0,
                        });
                    }
                }
                // update + draw
                let gravity = 220.0_f32;
                let drag = 0.985_f32;
                app.sprites.retain_mut(|s| {
                    s.vy += gravity * dt;
                    s.vx *= drag;
                    s.vy *= drag;
                    s.x += s.vx * dt;
                    s.y += s.vy * dt;
                    s.life -= dt * 0.55;
                    s.life > 0.05 && s.y < h + 60.0
                });
                for s in app.sprites.iter() {
                    let sz = s.size * s.life.max(0.15);
                    draw_icon(app.mem_dc, &app.icons,s.icon as usize, s.x, s.y, sz);
                }
            }
            PatternKind::Kaleidoscope => {
                dim_backbuffer(app, 22);
                let fold = 6 + (icon_n % 5);
                let omega = 0.45;
                for arm in 0..fold {
                    let arm_off = (arm as f32) * core::f32::consts::TAU / fold as f32;
                    for i in 0..icon_n {
                        let phase = i as f32 * 0.9;
                        let r = (w.min(h)) * (0.10 + 0.35 * (0.5 + 0.5 * fsin(pt * 0.6 + phase)));
                        let th = arm_off + pt * omega + phase * 0.3;
                        let x = cx + r * fcos(th);
                        let y = cy + r * fsin(th);
                        let sz = 48.0 + 32.0 * fsin(pt * 1.3 + phase);
                        draw_icon(app.mem_dc, &app.icons,i, x, y, sz);
                    }
                }
            }
            PatternKind::Attractor => {
                dim_backbuffer(app, 14);
                // Clifford attractor: x' = sin(a*y) + c*cos(a*x); y' = sin(b*x) + d*cos(b*y)
                // Use fixed-ish wild params, slow-modulated by time, per-walker variations.
                let a = -1.7 + 0.3 * fsin(pt * 0.06);
                let b = 1.3 + 0.4 * fcos(pt * 0.05);
                let scale = (w.min(h)) * 0.22;
                // step many small iterations per frame for richer trail
                let steps = 90;
                for s in app.sprites.iter_mut() {
                    let c = 1.4 + 0.3 * fcos(pt * 0.04 + s.phase);
                    let d = 1.7 + 0.2 * fsin(pt * 0.03 - s.phase);
                    for _ in 0..steps {
                        let nx = fsin(a * s.y) + c * fcos(a * s.x);
                        let ny = fsin(b * s.x) + d * fcos(b * s.y);
                        s.x = nx;
                        s.y = ny;
                        let px = cx + s.x * scale;
                        let py = cy + s.y * scale;
                        draw_icon(app.mem_dc, &app.icons,s.icon as usize, px, py, s.size);
                    }
                }
            }
        }
    }

    // Present
    let dc = GetDC(hwnd);
    BitBlt(dc, 0, 0, app.width, app.height, app.mem_dc, 0, 0, SRCCOPY);
    ReleaseDC(hwnd, dc);
}

// ---------- CLI parsing ----------

enum CliMode {
    Fullscreen,
    Preview(usize),
    Config,
}

fn parse_cli() -> CliMode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        return CliMode::Fullscreen;
    }
    let mut iter = args.iter().peekable();
    while let Some(raw) = iter.next() {
        let a = raw.trim();
        if a.is_empty() { continue; }
        let lower = a.to_ascii_lowercase();
        // /p HWND  or  /p<HWND>  or  /p:HWND
        if lower.starts_with("/p") || lower.starts_with("-p") {
            let tail = &a[2..];
            let tail = tail.trim_start_matches(':').trim();
            let hwnd_str = if tail.is_empty() {
                iter.next().map(|s| s.as_str()).unwrap_or("")
            } else {
                tail
            };
            if let Some(h) = parse_hwnd(hwnd_str) {
                return CliMode::Preview(h);
            }
            return CliMode::Fullscreen;
        }
        if lower.starts_with("/c") || lower.starts_with("-c") {
            return CliMode::Config;
        }
        if lower.starts_with("/s") || lower.starts_with("-s") {
            return CliMode::Fullscreen;
        }
        // unknown — fall through, treat as fullscreen
    }
    CliMode::Fullscreen
}

fn parse_hwnd(s: &str) -> Option<usize> {
    let t = s.trim().trim_start_matches(':');
    if let Some(rest) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        usize::from_str_radix(rest, 16).ok()
    } else {
        t.parse::<usize>().ok()
    }
}

// ---------- mode entry points ----------

unsafe fn run_config() {
    let title = to_wstr("saver95");
    let body = to_wstr("saver95 has no settings — it picks 1–10 random icons and patterns each run.");
    MessageBoxW(null_mut(), body.as_ptr(), title.as_ptr(), MB_OK | MB_ICONINFORMATION);
}

unsafe fn register_class() {
    let hinst = GetModuleHandleW(null());
    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(wnd_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinst,
        hIcon: null_mut(),
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        hbrBackground: null_mut(),
        lpszMenuName: null(),
        lpszClassName: WCLASS.as_ptr(),
        hIconSm: null_mut(),
    };
    RegisterClassExW(&wc);
}

unsafe fn build_app(mode: Mode, width: i32, height: i32) -> Box<App> {
    let mut qpf = 0i64;
    QueryPerformanceFrequency(&mut qpf);
    let mut t_start = 0i64;
    QueryPerformanceCounter(&mut t_start);

    let icon_size = match &mode {
        Mode::Preview(_) => 32,
        Mode::Fullscreen => 64,
    };

    let mut app = Box::new(App {
        rng: Rng::new(),
        mode,
        width, height,
        sources: enumerate_sources(),
        icons: Vec::new(),
        icon_size,
        pattern: PatternKind::Spiral,
        sprites: Vec::new(),
        pattern_t0: 0.0,
        mem_dc: null_mut(), mem_bmp: null_mut(), mem_old: null_mut(),
        dim_dc: null_mut(), dim_bmp: null_mut(), dim_old: null_mut(),
        qpf,
        t_start,
        initial_cursor: POINT { x: 0, y: 0 },
        cursor_ready: false,
    });
    app.pick_new_set();
    app
}

unsafe fn run_fullscreen() {
    register_class();
    let hinst = GetModuleHandleW(null());

    let x = GetSystemMetrics(SM_XVIRTUALSCREEN);
    let y = GetSystemMetrics(SM_YVIRTUALSCREEN);
    let w = GetSystemMetrics(SM_CXVIRTUALSCREEN);
    let h = GetSystemMetrics(SM_CYVIRTUALSCREEN);

    let mut app = build_app(Mode::Fullscreen, w, h);
    let app_ptr: *mut App = &mut *app;

    let hwnd = CreateWindowExW(
        0,
        WCLASS.as_ptr(),
        WCLASS.as_ptr(),
        WS_POPUP | WS_VISIBLE,
        x, y, w, h,
        null_mut(),
        null_mut() as HMENU,
        hinst,
        app_ptr as *const c_void,
    );
    if hwnd.is_null() { return; }

    create_backbuffer(&mut app, hwnd);
    ShowWindow(hwnd, SW_SHOW);
    SetActiveWindow(hwnd);
    ShowCursor(0);

    // capture initial cursor
    let mut p = POINT { x: 0, y: 0 };
    GetCursorPos(&mut p);
    app.initial_cursor = p;
    app.cursor_ready = true;

    message_loop(hwnd, &mut app, null_mut());
    destroy_backbuffer(&mut app);
    ShowCursor(1);
    // Box drops, releasing icons
    destroy_icons(&mut app.icons);
}

unsafe fn run_preview(parent: HWND) {
    if parent.is_null() || IsWindow(parent) == 0 { return; }
    register_class();
    let hinst = GetModuleHandleW(null());

    let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    GetClientRect(parent, &mut r);
    let w = (r.right - r.left).max(16);
    let h = (r.bottom - r.top).max(16);

    let mut app = build_app(Mode::Preview(parent), w, h);
    let app_ptr: *mut App = &mut *app;

    let hwnd = CreateWindowExW(
        0,
        WCLASS.as_ptr(),
        WCLASS.as_ptr(),
        WS_CHILD | WS_VISIBLE,
        0, 0, w, h,
        parent,
        null_mut() as HMENU,
        hinst,
        app_ptr as *const c_void,
    );
    if hwnd.is_null() { return; }

    create_backbuffer(&mut app, hwnd);
    ShowWindow(hwnd, SW_SHOW);

    message_loop(hwnd, &mut app, parent);
    destroy_backbuffer(&mut app);
    destroy_icons(&mut app.icons);
}

unsafe fn message_loop(hwnd: HWND, app: &mut App, preview_parent: HWND) {
    loop {
        let mut msg: MSG = zeroed();
        while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
            if msg.message == WM_QUIT { return; }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        // Preview: bail when parent dies
        if !preview_parent.is_null() && IsWindow(preview_parent) == 0 {
            DestroyWindow(hwnd);
            return;
        }

        render_frame(hwnd, app);

        // ~16ms wait or until a message arrives
        MsgWaitForMultipleObjects(0, null(), 0, 16, QS_ALLINPUT);
    }
}

// ---------- entry ----------

fn main() {
    let mode = parse_cli();
    unsafe {
        match mode {
            CliMode::Fullscreen => run_fullscreen(),
            CliMode::Preview(h) => run_preview(h as HWND),
            CliMode::Config => run_config(),
        }
    }
}
