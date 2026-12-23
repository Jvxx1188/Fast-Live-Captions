//! The caption bar and the tray icon.
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows::core::*;
use crate::steady::Text;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::DragDetect;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;


#[derive(Clone)]
pub struct Cfg {
    pub x: i32, pub y: i32, pub w: i32, pub size: i32, pub opacity: i32, pub lines: i32, pub lock: bool, pub hide: bool,
    /// Index into SPEEDS.
    pub speed: usize,
    /// Index into BLUES.
    pub blue: usize,
    pub device: String, pub placed: bool, pub explain_es: bool,
}

pub struct Shared {
    pub cfg: Mutex<Cfg>,
    pub path: PathBuf,
    pub dict: PathBuf,
    pub queue: Mutex<Vec<Text>>,
    pub status: Mutex<Option<String>>,
    pub hwnd: AtomicIsize,
    pub pause: AtomicBool,
    /// Samples captured but not yet recognized.
    pub backlog: AtomicIsize,
}
pub static SH: OnceLock<Shared> = OnceLock::new();

impl Shared {
    pub fn new(path: PathBuf) -> Self {
        let mut c = Cfg { x: 0, y: 0, w: 900, size: 22, opacity: 80, lines: 2, lock: false, hide: true, speed: 1, blue: 1, device: String::new(), placed: false, explain_es: true };
        for l in std::fs::read_to_string(&path).unwrap_or_default().lines() {
            let Some((k, v)) = l.split_once('=') else { continue };
            let n = v.parse::<i32>().unwrap_or(0);
            match k {
                "x" => { c.x = n; c.placed = true }
                "y" => c.y = n,
                "width" => c.w = n.clamp(300, 4000),
                "font" => c.size = n.clamp(12, 60),
                "background" => c.opacity = n.clamp(20, 100),
                "lines" => c.lines = n.clamp(1, MAX_LINES),
                "locked" => c.lock = n != 0,
                "autohide" => c.hide = n != 0,
                "speed" => c.speed = n.clamp(0, SPEEDS.len() as i32 - 1) as usize,
                "blue" => c.blue = n.clamp(0, BLUES.len() as i32 - 1) as usize,
                // Written by version 1.0.
                "economy" if n != 0 => c.speed = 0,
                "explain" => c.explain_es = v.trim() != "en",
                "device" => c.device = v.trim().into(),
                _ => {}
            }
        }
        Shared { cfg: Mutex::new(c), dict: path.with_file_name("dictionary").join("dictionary.tsv"), path, queue: Mutex::new(vec![]), status: Mutex::new(Some("Loading…".into())), hwnd: AtomicIsize::new(0), pause: AtomicBool::new(false), backlog: AtomicIsize::new(0) }
    }
    fn save(&self) {
        let c = self.cfg.lock().unwrap().clone();
        let _ = std::fs::write(&self.path, format!("x={}\ny={}\nwidth={}\nfont={}\nbackground={}\nlines={}\nlocked={}\nautohide={}\nspeed={}\nblue={}\nexplain={}\ndevice={}\n",
            c.x, c.y, c.w, c.size, c.opacity, c.lines, c.lock as i32, c.hide as i32, c.speed, c.blue, if c.explain_es { "es" } else { "en" }, c.device));
    }
    pub fn paused(&self) -> bool { self.pause.load(Relaxed) }
    pub fn push(&self, o: Text) { self.queue.lock().unwrap().push(o); self.poke() }
    pub fn set_status(&self, s: Option<&str>) { *self.status.lock().unwrap() = s.map(Into::into); self.poke() }
    fn poke(&self) {
        let h = self.hwnd.load(Relaxed);
        if h != 0 { unsafe { let _ = PostMessageW(Some(HWND(h as _)), WM_TEXT, WPARAM(0), LPARAM(0)); } }
    }
}

const WM_TEXT: u32 = WM_APP + 1;
const WM_TRAY: u32 = WM_APP + 2;
pub const WM_SHOW: u32 = WM_APP + 3;
/// The card closes by itself this long after the mouse leaves it and the bar.
const POPUP_FOR: Duration = Duration::from_secs(12);
const MAX_LINES: i32 = 40;
const HIDE_AFTER: Duration = Duration::from_secs(8);

/// Everything the window thread keeps.
struct View { settled: String,
    /// Words that may still change; drawn after the settled text in yellow.
    open: String,
    /// Settled words the recognizer was unsure of: where each starts in `settled`, and how sure it was (0 to 1).
    doubt: Vec<(usize, f32)>,
    last: Instant, visible: bool, taskbar: u32, devs: Vec<(String, String)>,
    /// Words on screen with their boxes, for clicks.
    words: Vec<(RECT, String)>,
    /// Word whose card is open: text, neighbours, box.
    chosen: Option<(String, Vec<String>, RECT)>, pop: isize, pop_seen: Instant, sizing: bool, scene: Scene }
thread_local!(static V: RefCell<View> = RefCell::new(View { settled: String::new(), open: String::new(), doubt: vec![], last: Instant::now(), visible: false, taskbar: 0, devs: vec![], words: vec![], chosen: None, pop: 0, pop_seen: Instant::now(), sizing: false, scene: Scene::default() }));

fn sh() -> &'static Shared { SH.get().unwrap() }

unsafe fn create() -> Result<HWND> {
    {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let inst: HINSTANCE = GetModuleHandleW(None)?.into();
        let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: inst, lpszClassName: w!("FastLiveCaptions"), hCursor: LoadCursorW(None, IDC_SIZEALL)?, ..Default::default() };
        RegisterClassW(&wc);
        {
            let mut c = sh().cfg.lock().unwrap();
            let r = RECT { left: c.x, top: c.y, right: c.x + c.w, bottom: c.y + 60 };
            // First run, or the monitor it was on is gone: bottom centre of the main monitor.
            if !c.placed || MonitorFromRect(&r, MONITOR_DEFAULTTONULL).is_invalid() {
                let mut wa = RECT::default();
                SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut wa as *mut _ as _), Default::default())?;
                c.w = c.w.min(wa.right - wa.left - 40);
                c.x = (wa.left + wa.right - c.w) / 2;
                c.y = wa.bottom - 140;
                c.placed = true;
            }
        }
        let c = sh().cfg.lock().unwrap().clone();
        // NOACTIVATE: it never takes the keyboard from a game.
        let mut ex = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
        if c.lock { ex |= WS_EX_TRANSPARENT }
        let h = CreateWindowExW(ex, w!("FastLiveCaptions"), w!("Fast Live Captions"), WS_POPUP, c.x, c.y, c.w, 60, None, None, Some(inst), None)?;
        V.with_borrow_mut(|v| v.taskbar = RegisterWindowMessageW(w!("TaskbarCreated")));
        let wp = WNDCLASSW { lpfnWndProc: Some(popproc), hInstance: inst, lpszClassName: w!("FastLiveCaptionsCard"), hCursor: LoadCursorW(None, IDC_ARROW)?, ..Default::default() };
        RegisterClassW(&wp);
        let p = CreateWindowExW(WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, w!("FastLiveCaptionsCard"), w!("Dictionary"), WS_POPUP, 0, 0, 10, 10, None, None, Some(inst), None)?;
        V.with_borrow_mut(|v| v.pop = p.0 as isize);
        sh().hwnd.store(h.0 as isize, Relaxed);
        Ok(h)
    }
}

pub fn main_loop() -> Result<()> {
    unsafe {
        let h = create()?;
        tray(h, NIM_ADD);
        SetTimer(Some(h), 1, 1000, None);
        wake(h);
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() { DispatchMessageW(&m); }
        tray(h, NIM_DELETE);
        Ok(())
    }
}

unsafe fn tray(h: HWND, op: NOTIFY_ICON_MESSAGE) {
    let mut d = NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: h, uID: 1, uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP, uCallbackMessage: WM_TRAY, ..Default::default() };
    let inst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
    d.hIcon = LoadIconW(Some(inst), PCWSTR(1 as _)).or_else(|_| LoadIconW(None, IDI_APPLICATION)).unwrap_or_default();
    for (a, b) in d.szTip.iter_mut().zip("Fast Live Captions".encode_utf16()) { *a = b }
    let _ = Shell_NotifyIconW(op, &d);
}

/// Shows the bar again and restarts the hide countdown.
unsafe fn wake(h: HWND) {
    V.with_borrow_mut(|v| v.last = Instant::now());
    paint(h);
    show(h, true);
}

unsafe fn show(h: HWND, on: bool) {
    if V.with_borrow_mut(|v| std::mem::replace(&mut v.visible, on)) != on {
        let _ = ShowWindow(h, if on { SW_SHOWNOACTIVATE } else { SW_HIDE });
    }
    if on { let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); }
}

/// Greedy word wrap. Returns the byte range of each line.
unsafe fn wrap(dc: HDC, s: &str, max: i32) -> Vec<(usize, usize)> {
    let width = |t: &str| text_width(dc, t);
    let mut v = vec![];
    let mut base = 0;
    for para in s.split('\n') {
        let (mut a, mut end) = (0, 0);
        for (i, w) in para.split(' ').scan(0, |p, w| { let i = *p; *p += w.len() + 1; Some((i, w)) }) {
            if end > a && width(&para[a..i + w.len()]) > max { v.push((base + a, base + end)); a = i; }
            end = i + w.len();
        }
        if end > a { v.push((base + a, base + end)) }
        base += para.len() + 1;
    }
    v
}

// Tests look at the last frame of each width.
#[cfg(test)]
thread_local!(static LAST: RefCell<Vec<(i32, i32, Vec<u32>)>> = const { RefCell::new(vec![]) });

/// Turns white-on-black text into coloured text over a translucent rounded box.
unsafe fn compose(bits: *mut core::ffi::c_void, w: i32, ht: i32, radius: i32, opacity: i32, colour: impl Fn(i32) -> u32) {
    let _ = GdiFlush();
    let p = std::slice::from_raw_parts_mut(bits as *mut u32, (w * ht) as usize);
    let bg = opacity as f32 / 100.0;
    let r = radius as f32;
    for y in 0..ht {
        let c = colour(y);
        for x in 0..w {
            let q = &mut p[(y * w + x) as usize];
            let v = *q;
            // Text is drawn in colours whose strongest channel is full, so that channel is the coverage.
            let t = (v >> 16 & 0xFF).max(v >> 8 & 0xFF).max(v & 0xFF) as f32 / 255.0;
            // Rounded corners.
            let dx = (r - x as f32 - 0.5).max(x as f32 + 0.5 - (w as f32 - r)).max(0.0);
            let dy = (r - y as f32 - 0.5).max(y as f32 + 0.5 - (ht as f32 - r)).max(0.0);
            let m = if dx > 0.0 && dy > 0.0 { (r - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0) } else { 1.0 };
            let ch = |s: u32| ((c >> s & 0xFF) as f32 * (v >> s & 0xFF) as f32 / 255.0 * m) as u32;
            *q = (((t + (1.0 - t) * bg) * m * 255.0) as u32) << 24 | ch(16) << 16 | ch(8) << 8 | ch(0);
        }
    }
    #[cfg(test)]
    LAST.with_borrow_mut(|l| { l.retain(|f| f.0 != w); l.push((w, ht, p.to_vec())) });
}

unsafe fn text_width(dc: HDC, t: &str) -> i32 {
    let u: Vec<u16> = t.encode_utf16().collect();
    let mut z = SIZE::default();
    let _ = GetTextExtentPoint32W(dc, &u, &mut z);
    z.cx
}

unsafe fn font(px: i32, weight: FONT_WEIGHT, italic: bool) -> HFONT {
    CreateFontW(-px, 0, 0, 0, weight.0 as i32, italic as u32, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, ANTIALIASED_QUALITY, 0, w!("Segoe UI"))
}

/// Height of one text line and of the empty margin, for the current text size.
unsafe fn metrics(h: HWND, size: i32) -> (i32, i32) {
    let dpi = GetDpiForWindow(h).max(96) as i32;
    let dc = GetDC(None);
    let f = font(size * dpi / 96, FW_SEMIBOLD, false);
    let old = SelectObject(dc, f.into());
    let mut tm = TEXTMETRICW::default();
    let _ = GetTextMetricsW(dc, &mut tm);
    SelectObject(dc, old);
    let _ = DeleteObject(f.into());
    ReleaseDC(None, dc);
    (tm.tmHeight, 8 * dpi / 96)
}

const POP_W: i32 = 400;

/// Opens (or redraws) the dictionary card for the chosen word, next to it.
unsafe fn popup() {
    let Some((word, ctx, at)) = V.with_borrow(|v| v.chosen.clone()) else { return };
    let h = HWND(V.with_borrow(|v| v.pop) as _);
    let es = sh().cfg.lock().unwrap().explain_es;
    let dpi = GetDpiForWindow(h).max(96) as i32;
    let px = |n: i32| n * dpi / 96;
    // (text, size, bold, italic, colour, space above)
    let mut rows: Vec<(String, i32, bool, bool, u32, i32)> = vec![];
    let shown = word.trim_matches(|c: char| !c.is_alphanumeric()).to_string();
    match crate::dict::lookup(&sh().dict, &word, &ctx) {
        None => {
            rows.push((shown, 20, true, false, 0xFFFFFF, 0));
            rows.push(("This word is not in the dictionary.".into(), 15, false, false, 0xC8CCD4, 4));
        }
        Some(senses) => {
            rows.push((shown.clone(), 20, true, false, 0xFFFFFF, 0));
            for (i, s) in senses.iter().enumerate() {
                let kind = crate::dict::pos_name(&s.pos, es);
                let base = if s.base.to_lowercase() == shown.to_lowercase() { kind.to_string() } else if kind.is_empty() { s.base.clone() } else { format!("{} · {}", s.base, kind) };
                if !base.is_empty() { rows.push((base, 13, false, false, 0x9AA3B2, if i > 0 { 12 } else { 0 })) }
                if !s.tr.is_empty() { rows.push((s.tr.clone(), 18, true, false, 0x7CC4FF, 2)) }
                let (a, b) = if es { (&s.es, &s.en) } else { (&s.en, &s.es) };
                let d = if a.is_empty() { b } else { a };
                if !d.is_empty() { rows.push((d.clone(), 15, false, false, 0xE6E8EC, 4)) }
                if !s.ex.is_empty() && (i == 0 || s.ex != senses[0].ex) {
                    rows.push((format!("“{}”", s.ex), 15, false, true, 0xFFE3A3, 6));
                    if !s.ex_tr.is_empty() { rows.push((s.ex_tr.clone(), 13, false, false, 0x9AA3B2, 1)) }
                }
            }
        }
    }
    let screen = GetDC(None);
    let dc = CreateCompatibleDC(Some(screen));
    let (w, pad) = (px(POP_W), px(14));
    // Lay out: (text, font index, y); then draw.
    let fonts: Vec<HFONT> = rows.iter().map(|r| font(px(r.1), if r.2 { FW_SEMIBOLD } else { FW_NORMAL }, r.3)).collect();
    let mut out: Vec<(String, usize, i32)> = vec![];
    let mut bands: Vec<(i32, u32)> = vec![];
    let mut y = px(10);
    let start = GetCurrentObject(dc, OBJ_FONT);
    for (i, r) in rows.iter().enumerate() {
        SelectObject(dc, fonts[i].into());
        let mut tm = TEXTMETRICW::default();
        let _ = GetTextMetricsW(dc, &mut tm);
        y += px(r.5);
        for (a, b) in wrap(dc, &r.0, w - 2 * pad) { out.push((r.0[a..b].to_string(), i, y)); y += tm.tmHeight; }
        bands.push((y, r.4));
    }
    let ht = y + px(12);
    let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -ht, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
    let mut bits = std::ptr::null_mut();
    if let Ok(bmp) = CreateDIBSection(Some(dc), &bi, DIB_RGB_COLORS, &mut bits, None, 0) {
        let old = SelectObject(dc, bmp.into());
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, COLORREF(0xFFFFFF));
        for (t, f, y) in &out {
            SelectObject(dc, fonts[*f].into());
            let u: Vec<u16> = t.encode_utf16().collect();
            let _ = TextOutW(dc, pad, *y, &u);
        }
        compose(bits, w, ht, px(10), 95, |y| bands.iter().find(|b| y < b.0).map_or(0xFFFFFF, |b| b.1));
        // Above the bar when it fits, otherwise below; always inside the monitor.
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromRect(&at, MONITOR_DEFAULTTONEAREST), &mut mi);
        let m = mi.rcMonitor;
        let mut bar = RECT::default();
        let _ = GetWindowRect(HWND(sh().hwnd.load(Relaxed) as _), &mut bar);
        let x = ((at.left + at.right - w) / 2).clamp(m.left, (m.right - w).max(m.left));
        let y = if bar.top - ht - px(6) >= m.top { bar.top - ht - px(6) } else { (bar.bottom + px(6)).min(m.bottom - ht) };
        let bf = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8, ..Default::default() };
        let _ = UpdateLayeredWindow(h, None, Some(&POINT { x, y }), Some(&SIZE { cx: w, cy: ht }), Some(dc), Some(&POINT::default()), COLORREF(0), Some(&bf), ULW_ALPHA);
        SelectObject(dc, old);
        let _ = DeleteObject(bmp.into());
    }
    SelectObject(dc, start);
    for f in fonts { let _ = DeleteObject(f.into()); }
    let _ = DeleteDC(dc);
    ReleaseDC(None, screen);
    V.with_borrow_mut(|v| v.pop_seen = Instant::now());
    let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
    let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
}

unsafe fn close_popup() {
    let h = V.with_borrow_mut(|v| { v.chosen = None; v.pop });
    let _ = ShowWindow(HWND(h as _), SW_HIDE);
}

/// The word under a screen point: its text and its box on the screen.
unsafe fn word_at(h: HWND, x: i32, y: i32) -> Option<(String, RECT)> {
    let mut r = RECT::default();
    let _ = GetWindowRect(h, &mut r);
    V.with_borrow(|v| v.words.iter().find(|(b, _)| PtInRect(b, POINT { x: x - r.left, y: y - r.top }).as_bool())
        .map(|(b, w)| (w.clone(), RECT { left: b.left + r.left, top: b.top + r.top, right: b.right + r.left, bottom: b.bottom + r.top })))
}

unsafe fn click(h: HWND, x: i32, y: i32) {
    let hit = word_at(h, x, y).filter(|(w, _)| !crate::dict::bare(w).is_empty());
    let Some((w, r)) = hit else { return close_popup() };
    // A second click on the same word closes its card.
    if V.with_borrow(|v| v.chosen.as_ref().is_some_and(|c| c.0 == w && c.2 == r)) { return close_popup() }
    V.with_borrow_mut(|v| {
        // The words nearest the click tell the language: captions can mix both.
        let i = v.words.iter().position(|(b, x)| *x == w && b.right - b.left == r.right - r.left).unwrap_or(0);
        let near = v.words[i.saturating_sub(6)..(i + 7).min(v.words.len())].iter().map(|x| crate::dict::bare(&x.1)).collect();
        v.chosen = Some((w, near, r));
    });
    popup();
}

unsafe extern "system" fn popproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_LBUTTONUP => close_popup(),
        WM_RBUTTONUP => menu(HWND(sh().hwnd.load(Relaxed) as _)),
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        _ => return DefWindowProcW(h, m, w, l),
    }
    LRESULT(0)
}

/// A word placed on the bar. `line` counts from the first visible line, so lines scrolling away are negative.
struct Placed { line: i32, x: i32, w: i32, text: String,
    /// When it starts to fade in, and when it was settled (None: it may still change).
    born: Instant, firm: Option<Instant>,
    /// 0 is white, 1 is the bluest.
    blue: f32 }

/// What the bar shows now, kept so animation frames only draw.
#[derive(Default)]
struct Scene {
    words: Vec<Placed>,
    /// Index of the first visible line in the whole text, and the layout it was computed for.
    first: usize,
    key: (i32, i32, i32),
    /// Lines still to scroll when the scroll began, and when that was.
    scroll: Option<(f32, Instant)>,
}

/// Lines slide up in this time.
const SLIDE: f32 = 0.20;
/// Each new word fades in this time, one shortly after the other.
const FADE: f32 = 0.16;
const STAGGER: f32 = 0.045;
const STAGGER_MAX: f32 = 0.27;
/// Open words, as red, green, blue.
const OPEN: [f32; 3] = [255.0, 214.0, 102.0];
/// A settled word the recognizer was very unsure of.
const UNSURE: [f32; 3] = [84.0, 152.0, 255.0];
/// How blue a word gets, by the strength chosen in the menu.
fn blue(sure: f32, strength: usize) -> f32 {
    let (_, below, most) = BLUES[strength];
    if sure >= below { 0.0 } else { ((below - sure) / 0.55).clamp(0.15, 1.0) * most }
}
const FRAME_TIMER: usize = 2;

impl Scene {
    /// Lines left to scroll now.
    fn offset(&self) -> f32 {
        self.scroll.map_or(0.0, |(n, t)| n * (1.0 - (t.elapsed().as_secs_f32() / SLIDE).min(1.0)).powi(3))
    }
}

/// Lays the text out again, starts the animations it calls for, and draws.
unsafe fn paint(h: HWND) {
    let c = sh().cfg.lock().unwrap().clone();
    let dpi = GetDpiForWindow(h).max(96) as i32;
    let px = |n: i32| n * dpi / 96;
    let status = if sh().paused() { Some("Captions paused".to_string()) } else { sh().status.lock().unwrap().clone() };
    let dc = CreateCompatibleDC(None);
    let font = font(px(c.size), FW_SEMIBOLD, false);
    let old_font = SelectObject(dc, font.into());
    let padx = px(16);
    V.with_borrow_mut(|v| {
        let View { settled, open, doubt, scene, words, .. } = v;
        words.clear();
        let note = status.or_else(|| (settled.trim().is_empty() && open.is_empty()).then(|| "Listening…".to_string()));
        if let Some(t) = note {
            *scene = Scene { words: vec![Placed { line: 0, x: padx, w: 0, text: t, born: Instant::now() - Duration::from_secs(1), firm: Some(Instant::now() - Duration::from_secs(1)), blue: 0.0 }], ..Default::default() };
            return;
        }
        let gap = if settled.is_empty() || settled.ends_with('\n') || open.is_empty() { "" } else { " " };
        let mut all = format!("{settled}{gap}{open}");
        let mut firm_to = settled.len();
        let mut l = wrap(dc, &all, c.w - 2 * padx);
        let mut first = l.len().saturating_sub(c.lines as usize);
        let key = (c.w, px(c.size), c.lines);
        let same = scene.key == key;
        // Drop only whole lines that scrolled away, so what is on screen never re-wraps.
        if l.len() > c.lines as usize + 120 {
            let n = first.saturating_sub(MAX_LINES as usize);
            let cut = l[n].0.min(settled.len());
            settled.drain(..cut);
            all.drain(..cut);
            firm_to -= cut;
            doubt.retain_mut(|d| { let keep = d.0 >= cut; d.0 = d.0.wrapping_sub(cut); keep });
            l.drain(..n);
            for x in l.iter_mut() { x.0 -= cut; x.1 -= cut }
            first -= n;
            scene.first = scene.first.saturating_sub(n);
        }
        // An open word that shrinks must not pull the lines back down.
        if same { first = first.max(scene.first.min(l.len().saturating_sub(1))) }
        if same && first > scene.first {
            // A line that arrives mid-scroll joins the movement instead of jumping.
            let n = (scene.offset() + (first - scene.first) as f32).min(c.lines as f32);
            scene.scroll = Some((n, Instant::now()));
        } else if !same || first < scene.first { scene.scroll = None }
        let old_first = scene.first;
        scene.first = first;
        scene.key = key;
        let back = scene.scroll.map_or(0, |x| x.0.ceil() as usize).min(first);
        let mut old = std::mem::take(&mut scene.words);
        // Where the text ended before: only words past this point are new.
        let end = old.iter().map(|o| (o.line + old_first as i32, o.x + o.w)).max().unwrap_or((i32::MIN, 0));
        let (now, mut new) = (Instant::now(), 0);
        for (i, &(a, b)) in l.iter().enumerate().skip(first - back) {
            let mut at = a;
            for w in all[a..b].split(' ') {
                if !w.is_empty() {
                    let x = padx + text_width(dc, &all[a..at]);
                    let firm = at < firm_to;
                    // The same word in the same place carries on; anything else fades in, one after the other.
                    let was = old.iter().position(|o| same && o.line + old_first as i32 == i as i32 && o.x == x && crate::dict::bare(&o.text) == crate::dict::bare(w)).map(|k| old.swap_remove(k));
                    let (born, was_firm) = match was {
                        Some(o) => (o.born, o.firm),
                        None if !same => (now - Duration::from_secs(1), firm.then(|| now - Duration::from_secs(1))),
                        // Another word in the place of an old one just takes over: fading it in would make the text blink.
                        None if (i as i32, x) < end => (now - Duration::from_secs(1), firm.then_some(now)),
                        None => {
                            new += 1;
                            let b = now + Duration::from_secs_f32((if c.speed > 1 { 0.0 } else { (new - 1) as f32 * STAGGER }).min(STAGGER_MAX));
                            (b, firm.then(|| now - Duration::from_secs(1)))
                        }
                    };
                    let firm = if firm { was_firm.or(Some(now)) } else { None };
                    scene.words.push(Placed { line: i as i32 - first as i32, x, w: text_width(dc, w), text: w.into(), born, firm, blue: doubt.binary_search_by_key(&at, |d| d.0).map_or(0.0, |k| blue(doubt[k].1, c.blue)) });
                }
                at += w.len() + 1;
            }
        }
    });
    SelectObject(dc, old_font);
    let _ = DeleteObject(font.into());
    let _ = DeleteDC(dc);
    if draw(h) { SetTimer(Some(h), FRAME_TIMER, 10, None); }
}

/// Draws one frame. Returns true while something is still moving.
unsafe fn draw(h: HWND) -> bool {
    let c = sh().cfg.lock().unwrap().clone();
    let dpi = GetDpiForWindow(h).max(96) as i32;
    let px = |n: i32| n * dpi / 96;
    let screen = GetDC(None);
    let dc = CreateCompatibleDC(Some(screen));
    let font = font(px(c.size), FW_SEMIBOLD, false);
    let old_font = SelectObject(dc, font.into());
    let mut tm = TEXTMETRICW::default();
    let _ = GetTextMetricsW(dc, &mut tm);
    let (th, pady) = (tm.tmHeight, px(8));
    let ht = th * c.lines + 2 * pady;
    let mut moving = false;
    let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: c.w, biHeight: -ht, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
    let mut bits = std::ptr::null_mut();
    if let Ok(bmp) = CreateDIBSection(Some(dc), &bi, DIB_RGB_COLORS, &mut bits, None, 0) {
        let old = SelectObject(dc, bmp.into());
        SetBkMode(dc, TRANSPARENT);
        IntersectClipRect(dc, 0, pady, c.w, ht - pady);
        V.with_borrow_mut(|v| {
            let View { scene, words, .. } = v;
            let off = scene.offset();
            if off > 0.0 { moving = true } else { scene.scroll = None }
            let shift = (off * th as f32).round() as i32;
            words.clear();
            for w in &scene.words {
                let y = pady + th * w.line + shift;
                let since = |t: Instant| (t.elapsed().as_secs_f32() / FADE).min(1.0);
                let level = since(w.born);
                // Yellow turns white, or blue by how unsure the word is, when it is settled.
                let done = w.firm.map_or(0.0, since);
                if level < 1.0 || (w.firm.is_some() && done < 1.0) { moving = true }
                if w.w > 0 && w.line >= 0 { words.push((RECT { left: w.x, top: y, right: w.x + w.w, bottom: y + th }, w.text.clone())) }
                if level > 0.0 {
                    let ch = |i: usize| { let to = 255.0 + (UNSURE[i] - 255.0) * w.blue; ((OPEN[i] + (to - OPEN[i]) * done) * level) as u32 };
                    SetTextColor(dc, COLORREF(ch(0) | ch(1) << 8 | ch(2) << 16));
                    let u: Vec<u16> = w.text.encode_utf16().collect();
                    let _ = TextOutW(dc, w.x, y, &u);
                }
            }
        });
        compose(bits, c.w, ht, px(10), c.opacity, |_| 0xFFFFFF);
        // Taller text must not push the bar off the bottom of its monitor.
        let mut r = RECT::default();
        let _ = GetWindowRect(h, &mut r);
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi);
        if !V.with_borrow(|v| v.sizing) && ht != r.bottom - r.top && r.top + ht > mi.rcMonitor.bottom {
            let _ = SetWindowPos(h, None, r.left, mi.rcMonitor.bottom - ht, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
        let bf = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8, ..Default::default() };
        let _ = UpdateLayeredWindow(h, None, None, Some(&SIZE { cx: c.w, cy: ht }), Some(dc), Some(&POINT::default()), COLORREF(0), Some(&bf), ULW_ALPHA);
        SelectObject(dc, old);
        let _ = DeleteObject(bmp.into());
    }
    SelectObject(dc, old_font);
    let _ = DeleteObject(font.into());
    let _ = DeleteDC(dc);
    ReleaseDC(None, screen);
    moving
}

const SIZES: [(&str, i32); 4] = [("Small", 17), ("Medium", 22), ("Large", 28), ("Very large", 36)];
/// What the menu says; what each does is in main.rs.
const SPEEDS: [&str; 4] = ["Economy for games and VR (one phrase at a time)", "Balanced", "Fast", "Real time (uses more CPU)"];
/// Words less sure than the first number turn blue, up to the second. On 2658 accented words these tint 0, 6, 12 and 18% of
/// the words, and 57, 42 and 34% of the tinted ones are wrong.
const BLUES: [(&str, f32, f32); 4] = [("Off", 0.0, 0.0), ("Light", 0.6, 0.6), ("Medium", 0.8, 0.8), ("Strong", 0.9, 1.0)];
const BACKS: [(&str, i32); 3] = [("Light", 50), ("Medium", 80), ("Solid", 100)];

unsafe fn menu(h: HWND) {
    let devs = crate::audio::devices();
    let c = sh().cfg.lock().unwrap().clone();
    let add = |m: HMENU, id: usize, s: &str, on: bool| { let _ = AppendMenuW(m, if on { MF_STRING | MF_CHECKED } else { MF_STRING }, id, &HSTRING::from(s.replace('&', "&&"))); };
    let sub = |m: HMENU, s: &str, n: HMENU| { let _ = AppendMenuW(m, MF_POPUP, n.0 as usize, &HSTRING::from(s)); };
    let line = |m: HMENU| { let _ = AppendMenuW(m, MF_SEPARATOR, 0, None); };
    let (Ok(m), Ok(sz), Ok(bk), Ok(ln), Ok(dv)) = (CreatePopupMenu(), CreatePopupMenu(), CreatePopupMenu(), CreatePopupMenu(), CreatePopupMenu()) else { return };
    add(m, 1, "Pause captions", sh().paused());
    if let Ok(sp) = CreatePopupMenu() {
        for (i, s) in SPEEDS.iter().enumerate() { add(sp, 50 + i, s, i == c.speed) }
        sub(m, "Speed", sp);
    }
    line(m);
    add(m, 3, "Lock the bar (clicks go through it)", c.lock);
    add(m, 4, "Hide when nobody is speaking", c.hide);
    for (i, (s, n)) in SIZES.iter().enumerate() { add(sz, 10 + i, s, *n == c.size) }
    sub(m, "Text size", sz);
    for (i, (s, n)) in BACKS.iter().enumerate() { add(bk, 20 + i, s, *n == c.opacity) }
    sub(m, "Background", bk);
    for i in [1, 2, 3, 4, 6, 9] { add(ln, 30 + i, &i.to_string(), i as i32 == c.lines) }
    sub(m, "Lines", ln);
    if let Ok(bl) = CreatePopupMenu() {
        for (i, (s, ..)) in BLUES.iter().enumerate() { add(bl, 60 + i, s, i == c.blue) }
        sub(m, "Blue on doubtful words", bl);
    }
    add(dv, 99, "Windows default", c.device.is_empty());
    for (i, (id, n)) in devs.iter().enumerate() { add(dv, 100 + i, n, *id == c.device) }
    sub(m, "Listen to", dv);
    if let Ok(xp) = CreatePopupMenu() {
        add(xp, 41, "Spanish", c.explain_es);
        add(xp, 42, "English", !c.explain_es);
        sub(m, "Explain words in", xp);
    }
    line(m);
    add(m, 9, "Exit", false);
    V.with_borrow_mut(|v| v.devs = devs);
    let mut p = POINT::default();
    let _ = GetCursorPos(&mut p);
    let _ = SetForegroundWindow(h);
    let _ = TrackPopupMenu(m, TPM_RIGHTBUTTON, p.x, p.y, None, h, None);
    let _ = DestroyMenu(m);
}

unsafe fn command(h: HWND, id: usize) {
    if id == 9 { let _ = DestroyWindow(h); return }
    {
        let mut c = sh().cfg.lock().unwrap();
        match id {
            1 => { sh().pause.fetch_xor(true, Relaxed); }
            3 => {
                c.lock ^= true;
                let s = GetWindowLongPtrW(h, GWL_EXSTYLE);
                let t = WS_EX_TRANSPARENT.0 as isize;
                SetWindowLongPtrW(h, GWL_EXSTYLE, if c.lock { s | t } else { s & !t });
            }
            4 => c.hide ^= true,
            10..=13 => c.size = SIZES[id - 10].1,
            20..=22 => c.opacity = BACKS[id - 20].1,
            50..=53 => c.speed = id - 50,
            60..=63 => c.blue = id - 60,
            41 | 42 => c.explain_es = id == 41,
            31..=39 => c.lines = (id - 30) as i32,
            99 => c.device.clear(),
            100.. => if let Some(d) = V.with_borrow(|v| v.devs.get(id - 100).cloned()) { c.device = d.0 },
            _ => {}
        }
    }
    sh().save();
    wake(h);
    if id == 3 { close_popup() } else { popup() }
}

unsafe extern "system" fn wndproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_TEXT => {
            let q = std::mem::take(&mut *sh().queue.lock().unwrap());
            let changed = V.with_borrow_mut(|v| {
                let mut ch = sh().status.lock().unwrap().is_some();
                for t in q {
                    ch |= !t.add.is_empty() || t.open != v.open;
                    let new_line = v.open.is_empty();
                    v.open = t.open;
                    if t.add.is_empty() && v.open.is_empty() { continue }
                    // A long silence starts a new line.
                    if new_line && v.last.elapsed() > Duration::from_secs(5) && !v.settled.is_empty() && !v.settled.ends_with('\n') { v.settled.push('\n') }
                    if t.add.is_empty() { continue }
                    if !v.settled.is_empty() && !v.settled.ends_with('\n') { v.settled.push(' ') }
                    for (i, (w, sure)) in t.add.iter().enumerate() {
                        if i > 0 { v.settled.push(' ') }
                        if *sure < 1.0 { v.doubt.push((v.settled.len(), *sure)) }
                        v.settled.push_str(w);
                    }
                }
                ch
            });
            if changed { wake(h) } else { paint(h) }
        }
        WM_TIMER if w.0 == FRAME_TIMER => { if !draw(h) { let _ = KillTimer(Some(h), FRAME_TIMER); } }
        WM_TIMER => {
            let hide = sh().cfg.lock().unwrap().hide && !sh().paused() && sh().status.lock().unwrap().is_none();
            let mut p = POINT::default();
            let mut r = RECT::default();
            let _ = GetCursorPos(&mut p);
            let _ = GetWindowRect(h, &mut r);
            let over = PtInRect(&r, p).as_bool() && !sh().cfg.lock().unwrap().lock;
            let pop = HWND(V.with_borrow(|v| v.pop) as _);
            let _ = GetWindowRect(pop, &mut r);
            if over || PtInRect(&r, p).as_bool() { V.with_borrow_mut(|v| v.pop_seen = Instant::now()) }
            if V.with_borrow(|v| v.chosen.is_some() && v.pop_seen.elapsed() > POPUP_FOR) { close_popup() }
            let reading = V.with_borrow(|v| v.chosen.is_some());
            if hide && !over && !reading && V.with_borrow(|v| v.visible && v.last.elapsed() > HIDE_AFTER) { show(h, false) }
        }
        WM_SHOW => wake(h),
        WM_TRAY => match l.0 as u32 {
            WM_LBUTTONUP => wake(h),
            WM_RBUTTONUP => menu(h),
            _ => {}
        },
        WM_COMMAND => command(h, w.0 & 0xFFFF),
        // Drag the middle to move, the borders to resize.
        WM_NCHITTEST => {
            let mut r = RECT::default();
            let _ = GetWindowRect(h, &mut r);
            let x = (l.0 & 0xFFFF) as i16 as i32;
            let y = (l.0 >> 16 & 0xFFFF) as i16 as i32;
            let (a, b, t, u) = (x < r.left + 10, x >= r.right - 10, y < r.top + 8, y >= r.bottom - 8);
            return LRESULT(match (a, b, t, u) {
                (true, _, true, _) => HTTOPLEFT, (_, true, true, _) => HTTOPRIGHT, (true, _, _, true) => HTBOTTOMLEFT, (_, true, _, true) => HTBOTTOMRIGHT,
                (true, ..) => HTLEFT, (_, true, ..) => HTRIGHT, (_, _, true, _) => HTTOP, (.., true) => HTBOTTOM,
                _ => HTCAPTION,
            } as isize);
        }
        WM_NCRBUTTONUP => menu(h),
        // A press that does not move is a click on a word; one that moves drags the bar.
        WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if w.0 as u32 == HTCAPTION => {
            let p = POINT { x: (l.0 & 0xFFFF) as i16 as i32, y: (l.0 >> 16 & 0xFFFF) as i16 as i32 };
            if DragDetect(h, p).as_bool() {
                close_popup();
                return DefWindowProcW(h, WM_NCLBUTTONDOWN, w, l);
            }
            click(h, p.x, p.y);
        }
        WM_NCLBUTTONDBLCLK => {}
        WM_SETCURSOR if (l.0 & 0xFFFF) as u32 == HTCAPTION => {
            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            SetCursor(LoadCursorW(None, if word_at(h, p.x, p.y).is_some() { IDC_HAND } else { IDC_SIZEALL }).ok());
            return LRESULT(1);
        }
        WM_GETMINMAXINFO => { (*(l.0 as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: 300, y: 20 }; }
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_SIZING => {
            // The height moves in whole lines of text.
            let r = &mut *(l.0 as *mut RECT);
            let mut c = sh().cfg.lock().unwrap();
            let (th, pad) = metrics(h, c.size);
            c.lines = ((r.bottom - r.top - 2 * pad + th / 2) / th).clamp(1, MAX_LINES);
            c.w = r.right - r.left;
            let ht = th * c.lines + 2 * pad;
            if matches!(w.0 as u32, WMSZ_TOP | WMSZ_TOPLEFT | WMSZ_TOPRIGHT) { r.top = r.bottom - ht } else { r.bottom = r.top + ht }
            return LRESULT(1);
        }
        WM_ENTERSIZEMOVE => { close_popup(); V.with_borrow_mut(|v| v.sizing = true) }
        WM_SIZE if V.with_borrow(|v| v.sizing) => paint(h),
        WM_EXITSIZEMOVE => {
            V.with_borrow_mut(|v| v.sizing = false);
            let mut r = RECT::default();
            let _ = GetWindowRect(h, &mut r);
            { let mut c = sh().cfg.lock().unwrap(); c.x = r.left; c.y = r.top; c.w = r.right - r.left; }
            sh().save();
            wake(h);
        }
        WM_DPICHANGED => paint(h),
        WM_DESTROY => PostQuitMessage(0),
        _ if m != 0 && m == V.with_borrow(|v| v.taskbar) => tray(h, NIM_ADD),
        _ => return DefWindowProcW(h, m, w, l),
    }
    LRESULT(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Saves the last frame drawn at this width as a 32-bit BMP over a plain backdrop. The screen itself is never read.
    unsafe fn shot(r: RECT, file: &str) {
        let (w, h, px) = LAST.with_borrow(|l| l.iter().rev().find(|f| f.0 == r.right - r.left).cloned().unwrap());
        let mut o = b"BM".to_vec();
        for x in [54 + w * h * 4, 0, 54, 40, w, -h, 1 | 32 << 16, 0, w * h * 4, 0, 0, 0, 0] { o.extend(x.to_le_bytes()) }
        for p in px {
            let a = 255 - (p >> 24);
            let ch = |s: u32, back: u32| ((p >> s & 0xFF) + back * a / 255).min(255);
            o.extend((ch(16, 70) << 16 | ch(8, 84) << 8 | ch(0, 104)).to_le_bytes());
        }
        std::fs::write(file, o).unwrap();
    }
    fn said(t: &str) -> Vec<(String, f32)> { t.split(' ').map(|w| (w.into(), 1.0)).collect() }
    unsafe fn rect(h: HWND) -> RECT { let mut r = RECT::default(); GetWindowRect(h, &mut r).unwrap(); r }
    unsafe fn pump() { let mut m = MSG::default(); while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() { DispatchMessageW(&m); } }

    #[test]
    fn click_and_resize() {
        assert!(blue(0.95, 3) == 0.0 && blue(0.5, 0) == 0.0 && blue(0.7, 1) == 0.0 && blue(0.7, 2) > 0.0);
        assert!((1..3).all(|s| blue(0.3, s) < blue(0.3, s + 1)));
        unsafe {
            let dir = std::env::temp_dir().join("fast-live-captions-test");
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let mut s = Shared::new(dir.join("config.ini"));
            s.dict = PathBuf::from("../dictionary/dictionary.tsv");
            s.set_status(None);
            assert!(SH.set(s).is_ok());
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let h = create().unwrap();
            let add = |t: &str| sh().push(Text { add: said(t), open: String::new() });
            for t in ["Old words from before.", "It was a long story about the city.", "And they do a lot of ceramics, right?", "Estoy discutiendo sobre el encuentro de boxeo.", "Don't worry, it's not an issue."] { add(t); }
            pump();
            let press = |want: &str| {
                let b = V.with_borrow(|v| v.words.iter().find(|w| w.1.contains(want)).unwrap().0);
                let r = rect(h);
                let (x, y) = (r.left + (b.left + b.right) / 2, r.top + (b.top + b.bottom) / 2);
                let _ = PostMessageW(Some(h), WM_LBUTTONUP, WPARAM(0), LPARAM(0));
                SendMessageW(h, WM_NCLBUTTONDOWN, Some(WPARAM(HTCAPTION as usize)), Some(LPARAM((y << 16 | x & 0xFFFF) as isize)));
                pump();
            };
            let pop = HWND(V.with_borrow(|v| v.pop) as _);
            press("issue");
            assert!(IsWindowVisible(pop).as_bool());
            let (a, b) = (rect(pop), rect(h));
            assert!(a.bottom <= b.top || a.top >= b.bottom, "card covers the bar");
            std::thread::sleep(Duration::from_millis(300));
            shot(a, "target/card_es.bmp");
            command(h, 42);
            assert!(!sh().cfg.lock().unwrap().explain_es && IsWindowVisible(pop).as_bool());
            std::thread::sleep(Duration::from_millis(300));
            shot(rect(pop), "target/card_en.bmp");
            press("issue");
            assert!(!IsWindowVisible(pop).as_bool(), "second click closes");
            press("encuentro");
            std::thread::sleep(Duration::from_millis(300));
            shot(rect(pop), "target/card_es_word.bmp");
            // Pull the bottom border down, then the top border up.
            let old = rect(h);
            SendMessageW(h, WM_ENTERSIZEMOVE, None, None);
            assert!(!IsWindowVisible(pop).as_bool());
            let mut r = RECT { top: old.top - 200, ..old };
            SendMessageW(h, WM_SIZING, Some(WPARAM(WMSZ_TOP as usize)), Some(LPARAM(&mut r as *mut _ as isize)));
            SetWindowPos(h, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE).unwrap();
            SendMessageW(h, WM_EXITSIZEMOVE, None, None);
            pump();
            let now = rect(h);
            assert_eq!((now.top, now.bottom), (r.top, old.bottom));
            assert!(sh().cfg.lock().unwrap().lines > 4);
            assert!(V.with_borrow(|v| v.words.iter().any(|w| w.1 == "Old")), "earlier text shows again");
            std::thread::sleep(Duration::from_millis(300));
            shot(now, "target/bar_tall.bmp");
            assert!(std::fs::read_to_string(&sh().path).unwrap().contains("explain=en"));
            // Two-line bar: a new line slides up without jumps, and words fade in where they will stay.
            command(h, 32);
            pump();
            std::thread::sleep(Duration::from_millis(600));
            pump();
            let top = |want: &str| V.with_borrow(|v| v.words.iter().find(|w| w.1 == want).map(|w| (w.0.left, w.0.top)));
            let (x0, y0) = top("issue.").unwrap();
            sh().push(Text { add: vec![], open: "Then somebody else came in and started talking about the leather.".into() });
            let t0 = Instant::now();
            let (mut ys, mut cost, mut n) = (vec![], Duration::ZERO, 0);
            while t0.elapsed() < Duration::from_millis(700) {
                pump();
                if let Some((x, y)) = top("issue.") { assert_eq!(x, x0); ys.push(y) }
                if n < 12 { shot(rect(h), &format!("target/f{n:02}.bmp")); n += 1 }
                std::thread::sleep(Duration::from_millis(12));
            }
            println!("line positions {ys:?} from {y0}");
            assert!(ys.windows(2).all(|w| w[1] <= w[0]) && ys.iter().any(|&y| y < y0 && y > ys[ys.len() - 1]), "not a smooth slide");
            for _ in 0..50 { let t = Instant::now(); assert!(!draw(h), "still moving"); cost += t.elapsed() }
            println!("one frame costs {:?}", cost / 50);
            // A rewritten word takes over at full strength: nothing already on screen goes dark.
            sh().push(Text { add: vec![], open: "Then somebody else came out and started talking about the leather.".into() });
            pump();
            assert!(V.with_borrow(|v| v.scene.words.iter().all(|w| w.born.elapsed().as_secs_f32() > FADE)), "a changed word blinks");
            sh().push(Text { add: vec![], open: "Then somebody else came in and started talking about the leather.".into() });
            pump();
            // Settling the start and fixing the end: settled words stay where they were, only the wrong one changes.
            let at = top("started").unwrap();
            shot(rect(h), "target/open.bmp");
            sh().push(Text { add: { let mut w = said("Then somebody else came in and started"); w[1].1 = 0.8; w[2].1 = 0.6; w[6].1 = 0.1; w }, open: "talking about the weather.".into() });
            pump();
            std::thread::sleep(Duration::from_millis(500));
            pump();
            assert!(!draw(h));
            assert_eq!(top("started"), Some(at));
            assert!(top("leather.").is_none() && top("weather.").is_some());
            assert!(V.with_borrow(|v| v.scene.words.iter().all(|w| w.firm.is_some() == !"talking about the weather.".split(' ').any(|x| x == w.text))));
            shot(rect(h), "target/half.bmp");
            command(h, 63);
            pump();
            let blue = |t: &str| V.with_borrow(|v| v.scene.words.iter().find(|w| w.text == t).unwrap().blue);
            assert!(blue("Then") == 0.0 && blue("somebody") < blue("else") && blue("else") < blue("started") && blue("talking") == 0.0);
            command(h, 60);
            pump();
            assert!(blue("started") == 0.0, "blue turns off for words already on screen");
            // An open line that goes away does not pull the text back.
            let y = top("started").unwrap().1;
            sh().push(Text { add: vec![], open: String::new() });
            pump();
            assert_eq!(top("started").unwrap().1, y);
            // Long history stays bounded.
            for i in 0..3000 { add(&format!("Sentence number {i} is here.")); if i % 50 == 0 { pump() } }
            pump();
            let t = Instant::now();
            paint(h);
            println!("paint {:?}, history {} chars", t.elapsed(), V.with_borrow(|v| v.settled.len()));
            assert!(V.with_borrow(|v| v.settled.len()) < 40000);
            DestroyWindow(h).unwrap();
        }
    }

    /// Draws a short scripted conversation for the README: `cargo test --release demo -- --ignored`, then `python tools/make_demo.py`.
    #[test]
    #[ignore]
    fn demo() {
        unsafe {
            let dir = PathBuf::from("target/demo");
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let mut s = Shared::new(dir.join("config.ini"));
            s.dict = PathBuf::from("../dictionary/dictionary.tsv");
            s.set_status(None);
            { let mut c = s.cfg.lock().unwrap(); c.explain_es = false; c.lines = 2; c.size = 22; c.w = 900; c.blue = 3; }
            assert!(SH.set(s).is_ok());
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let h = create().unwrap();
            let pop = HWND(V.with_borrow(|v| v.pop) as _);
            // Time in ms, settled words (a number after | is how sure the model is) and open words. "@word" clicks it.
            let script = [
                (0, "Are you coming to the match tonight?", ""), (900, "", "I would"), (1500, "", "I would love to, but"),
                (2100, "I would love to,", "but I have an"), (2700, "but I", "have an issue with"), (3300, "have an issue", "with my card"),
                (3900, "with", "my card."), (4500, "my car.|0.5", ""), (5600, "", "¿Quieres que"),
                (6200, "¿Quieres", "que te lleve al"), (6800, "que te lleve", "al encuentro?"), (7400, "al|0.8 encuentro?", ""),
                (8300, "@issue", ""), (11300, "@issue", ""), (12000, "", ""),
            ];
            let (t0, mut next, mut n, mut index) = (Instant::now(), 0, 0, String::new());
            while next < script.len() {
                let (at, add, open) = script[next];
                if t0.elapsed().as_millis() >= at {
                    next += 1;
                    if let Some(want) = add.strip_prefix('@') {
                        let b = V.with_borrow(|v| v.words.iter().find(|w| w.1.contains(want)).unwrap().0);
                        let r = rect(h);
                        let (x, y) = (r.left + (b.left + b.right) / 2, r.top + (b.top + b.bottom) / 2);
                        let _ = PostMessageW(Some(h), WM_LBUTTONUP, WPARAM(0), LPARAM(0));
                        SendMessageW(h, WM_NCLBUTTONDOWN, Some(WPARAM(HTCAPTION as usize)), Some(LPARAM((y << 16 | x & 0xFFFF) as isize)));
                    } else {
                        let add = add.split_whitespace().map(|w| match w.split_once('|') { Some((t, p)) => (t.into(), p.parse().unwrap()), None => (w.into(), 1.0) }).collect();
                        sh().push(Text { add, open: open.into() });
                    }
                }
                pump();
                let mut save = |win: HWND, tag: &str| {
                    let r = rect(win);
                    let Some((w, ht, px)) = LAST.with_borrow(|l| l.iter().find(|f| f.0 == r.right - r.left).cloned()) else { return };
                    let name = format!("{tag}{n:04}.raw");
                    std::fs::write(dir.join(&name), px.iter().flat_map(|p| p.to_le_bytes()).collect::<Vec<_>>()).unwrap();
                    index += &format!("{} {name} {w} {ht} {} {}\n", t0.elapsed().as_millis(), r.left, r.top);
                };
                save(h, "bar");
                if IsWindowVisible(pop).as_bool() { save(pop, "card") }
                n += 1;
                std::thread::sleep(Duration::from_millis(38));
            }
            std::fs::write(dir.join("index.txt"), index).unwrap();
            DestroyWindow(h).unwrap();
        }
    }

    /// Plays a `--bench` .seq file on the bar and reports how often words already on screen go dark: `SEQ=file cargo test --release replay -- --ignored`.
    #[test]
    #[ignore]
    fn replay() {
        unsafe {
            let dir = std::env::temp_dir().join(format!("fast-live-captions-replay{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let s = Shared::new(dir.join("config.ini"));
            s.set_status(None);
            { let mut c = s.cfg.lock().unwrap(); c.lines = 4; c.w = 1439; c.speed = 3; }
            assert!(SH.set(s).is_ok());
            let h = create().unwrap();
            let (mut dark, mut dips) = (0f32, 0);
            let (mut prev, mut total) = (0, 0);
            for l in std::fs::read_to_string(std::env::var("SEQ").unwrap()).unwrap().lines() {
                let f: Vec<&str> = l.split('\t').collect();
                let t: u64 = f[0].parse().unwrap();
                // Twice the real speed; the fades are watched by position, so it does not matter.
                let wait = Duration::from_millis(t.saturating_sub(prev).clamp(200, 700) / 2);
                prev = t;
                total += 1;
                let before = V.with_borrow(|v| v.scene.words.iter().map(|w| (w.line + v.scene.first as i32, w.x + w.w)).max());
                sh().push(Text { add: if f[1].is_empty() { vec![] } else { said(f[1]) }, open: f[2].into() });
                pump();
                // Width of text inside the old area that went back to dark.
                let was: f32 = V.with_borrow(|v| v.scene.words.iter().filter(|w| Some((w.line + v.scene.first as i32, w.x)) < before && w.born.elapsed().as_secs_f32() < 0.03).map(|w| w.w as f32).sum());
                if was > 0.0 { dips += 1 }
                dark += was;
                let t0 = Instant::now();
                while t0.elapsed() < wait { pump(); std::thread::sleep(Duration::from_millis(5)); }
            }
            println!("updates {total}, that darken shown text {dips}, darkened width {dark}");
            DestroyWindow(h).unwrap();
        }
    }
}
