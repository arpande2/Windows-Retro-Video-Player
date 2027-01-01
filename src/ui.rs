use crate::mpv::{self, Mpv};
use std::{cell::Cell, ffi::c_void, mem::{size_of, zeroed}, ptr::{null, null_mut}, sync::OnceLock};
use windows_sys::Win32::{Foundation::*, Graphics::Dwm::*, Graphics::Gdi::*, System::LibraryLoader::GetModuleHandleW,
    UI::HiDpi::*, UI::Input::KeyboardAndMouse::*, UI::WindowsAndMessaging::*};

static FONT: &[u8] = include_bytes!("../assets/Silkscreen.ttf");
static MPV: OnceLock<Mpv> = OnceLock::new();
static TITLE: OnceLock<Vec<u16>> = OnceLock::new();
const TOP: i32 = 48;
const BOTTOM: i32 = 110;
const STYLE: u32 = WS_POPUP | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_CLIPCHILDREN;

#[derive(Clone, Copy)]
struct State {
    video: HWND, dpi: i32, pos: i64, len: i64, volume: f64, paused: bool, eof: bool,
    vw: i64, vh: i64, sized: bool, full: bool, hidden: bool, drag: u8, mouse: POINT, speed: f64, hover: i32,
    before: WINDOWPLACEMENT,
}
thread_local!(static STATE: Cell<State> = Cell::new(unsafe { zeroed() }));
fn st() -> State { STATE.get() }
fn up(f: impl FnOnce(&mut State)) { let mut s = st(); f(&mut s); STATE.set(s) }
fn px(v: i32) -> i32 { v * st().dpi / 96 }
fn mpv() -> &'static Mpv { MPV.get().unwrap() }
fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }
fn rect(left: i32, top: i32, w: i32, h: i32) -> RECT { RECT { left, top, right: left + w, bottom: top + h } }
fn inside(r: RECT, x: i32, y: i32) -> bool { x >= r.left && x < r.right && y >= r.top && y < r.bottom }

unsafe fn client(w: HWND) -> (i32, i32) { let mut r = zeroed(); GetClientRect(w, &mut r); (r.right, r.bottom) }
unsafe fn monitor(w: HWND) -> MONITORINFO {
    let mut m: MONITORINFO = zeroed();
    m.cbSize = size_of::<MONITORINFO>() as u32;
    GetMonitorInfoW(MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST), &mut m);
    m
}

// Hit areas, shared by painting and clicking.
fn key(w: i32, i: i32) -> RECT { rect(w - px(52) - i * px(60), px(8), px(44), px(32)) } // 0 close, 1 max, 2 min
fn seek_bar(w: i32, h: i32) -> RECT { rect(px(24), h - px(90), w - px(48), px(10)) }
fn play_key(h: i32) -> RECT { rect(px(24), h - px(64), px(64), px(44)) }
fn vol_bar(w: i32, h: i32) -> RECT { rect(w - px(224), h - px(49), px(140), px(14)) }
fn full_key(w: i32, h: i32) -> RECT { rect(w - px(68), h - px(58), px(44), px(32)) }
fn speed_key(w: i32, h: i32) -> RECT { rect(w - px(352), h - px(58), px(72), px(32)) }
fn grow(r: RECT) -> RECT { RECT { top: r.top - px(8), bottom: r.bottom + px(8), ..r } }
const SPEEDS: [f64; 6] = [0.5, 0.75, 1.0, 1.25, 1.5, 2.0];
fn set_speed(up: bool, wrap: bool) {
    let now = st().speed;
    let next = if up {
        SPEEDS.iter().copied().find(|&v| v > now + 0.01).unwrap_or(if wrap { SPEEDS[0] } else { SPEEDS[5] })
    } else {
        SPEEDS.iter().rev().copied().find(|&v| v < now - 0.01).unwrap_or(SPEEDS[0])
    };
    mpv().command(&["set", "speed", &next.to_string()]);
}

unsafe fn fill(dc: HDC, r: RECT, rgb: u32) {
    SetDCBrushColor(dc, (rgb >> 16) | (rgb & 0xff00) | ((rgb & 0xff) << 16));
    FillRect(dc, &r, GetStockObject(DC_BRUSH) as HBRUSH);
}
unsafe fn bevel(dc: HDC, r: RECT, face: u32, light: u32, dark: u32) {
    let (t, w, h) = (px(3), r.right - r.left, r.bottom - r.top);
    fill(dc, r, face);
    fill(dc, rect(r.left, r.top, w, t), light);
    fill(dc, rect(r.left, r.top, t, h), light);
    fill(dc, rect(r.left, r.bottom - t, w, t), dark);
    fill(dc, rect(r.right - t, r.top, t, h), dark);
}
unsafe fn icon(dc: HDC, r: RECT, rows: [u8; 5], rgb: u32) {
    let c = px(3);
    let (x, y) = ((r.left + r.right - 5 * c) / 2, (r.top + r.bottom - 5 * c) / 2);
    for (j, row) in rows.iter().enumerate() {
        for i in 0..5 {
            if row & (16 >> i) != 0 { fill(dc, rect(x + i * c, y + j as i32 * c, c, c), rgb); }
        }
    }
}
/// Draws Silkscreen text and returns its width.
unsafe fn text(dc: HDC, x: i32, y: i32, size: i32, bgr: u32, s: &[u16]) -> i32 {
    let face = wide("Silkscreen");
    let font = CreateFontW(-px(size), 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 3, 0, face.as_ptr());
    let old = SelectObject(dc, font);
    SetBkMode(dc, TRANSPARENT as _);
    SetTextColor(dc, bgr);
    let n = s.len() as i32 - 1;
    TextOutW(dc, x, y, s.as_ptr(), n);
    let mut extent: SIZE = zeroed();
    GetTextExtentPoint32W(dc, s.as_ptr(), n, &mut extent);
    SelectObject(dc, old);
    DeleteObject(font);
    extent.cx
}
fn clock(t: i64) -> Vec<u16> {
    let (h, m, s) = (t / 3600, t / 60 % 60, t % 60);
    wide(&if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m:02}:{s:02}") })
}

/// Paints one bar through its own small buffer, to avoid flicker and a full-window bitmap.
unsafe fn bar(target: HDC, area: RECT, draw: impl FnOnce(HDC)) {
    let (w, h) = (area.right - area.left, area.bottom - area.top);
    let dc = CreateCompatibleDC(target);
    let bmp = CreateCompatibleBitmap(target, w, h);
    let old = SelectObject(dc, bmp);
    SetViewportOrgEx(dc, -area.left, -area.top, null_mut());
    fill(dc, area, 0x121a2e);
    draw(dc);
    BitBlt(target, area.left, area.top, w, h, dc, area.left, area.top, SRCCOPY);
    SelectObject(dc, old);
    DeleteObject(bmp);
    DeleteDC(dc);
}

unsafe fn paint(win: HWND) {
    let mut ps: PAINTSTRUCT = zeroed();
    let target = BeginPaint(win, &mut ps);
    let (s, (w, h)) = (st(), client(win));
    if !s.hidden && w > 0 {
        bar(target, rect(0, 0, w, px(TOP)), |dc| {
            text(dc, px(20), px(14), 16, 0xfff2ee, TITLE.get().unwrap());
            fill(dc, rect(key(w, 2).left - px(12), 0, w, px(TOP)), 0x121a2e);
            for i in 1..3 { bevel(dc, key(w, i), 0x2b3658, 0x56648f, 0x0a0f1f); }
            bevel(dc, key(w, 0), 0xff7b8a, 0xffb3bc, 0xb84457);
            icon(dc, key(w, 0), [17, 10, 4, 10, 17], 0x121a2e);
            icon(dc, key(w, 1), [31, 17, 17, 17, 31], 0xeef2ff);
            icon(dc, key(w, 2), [0, 0, 0, 0, 31], 0xeef2ff);
        });
        bar(target, rect(0, h - px(BOTTOM), w, px(BOTTOM)), |dc| {
            let sb = seek_bar(w, h);
            let done = if s.len > 0 { sb.left + ((sb.right - sb.left) as i64 * s.pos / s.len) as i32 } else { sb.left };
            let mut x = sb.left;
            while x < sb.right {
                let end = (x + px(10)).min(sb.right);
                fill(dc, RECT { left: x, right: end, ..sb }, 0x2b3658);
                if done > x { fill(dc, RECT { left: x, right: done.min(end), ..sb }, 0x7cc0ff); }
                x += px(14);
            }
            let p = play_key(h);
            bevel(dc, p, 0xff7b8a, 0xffb3bc, 0xb84457);
            icon(dc, p, if s.paused { [16, 24, 28, 24, 16] } else { [27; 5] }, 0x121a2e);
            let tw = text(dc, px(108), h - px(57), 24, 0xfff2ee, &clock(s.pos));
            let mut of: Vec<u16> = "of ".encode_utf16().collect();
            of.extend(clock(s.len));
            text(dc, px(128) + tw, h - px(52), 16, 0xc09a8e, &of);
            let k = speed_key(w, h);
            bevel(dc, k, 0x2b3658, 0x56648f, 0x0a0f1f);
            text(dc, k.left + px(9), k.top + px(7), 14, 0xfff2ee, &wide(&format!("{}x", s.speed)));
            let f = full_key(w, h);
            bevel(dc, f, 0x2b3658, 0x56648f, 0x0a0f1f);
            icon(dc, f, [27, 17, 0, 17, 27], 0xeef2ff);
            if s.hover >= 0 && s.len > 0 {
                let at = (s.hover - sb.left).clamp(0, sb.right - sb.left);
                let label = clock(s.len * at as i64 / (sb.right - sb.left).max(1) as i64);
                let lw = px(10) * label.len() as i32;
                let lx = (s.hover - lw / 2).clamp(sb.left, sb.right - lw);
                fill(dc, rect(lx, h - px(109), lw, px(17)), 0x2b3658);
                text(dc, lx + px(6), h - px(108), 12, 0xfff2ee, &label);
            }
            let v = vol_bar(w, h);
            icon(dc, rect(v.left - px(40), v.top, px(15), v.bottom - v.top), [2, 6, 30, 6, 2], 0xeef2ff);
            let at = v.left + ((v.right - v.left - px(14)) as f64 * s.volume / 100.0) as i32;
            fill(dc, rect(v.left, v.top + px(5), v.right - v.left, px(4)), 0x3a4770);
            fill(dc, rect(v.left, v.top + px(5), at - v.left, px(4)), 0x7cc0ff);
            fill(dc, rect(at, v.top, px(14), px(14)), 0xeef2ff);
        });
    }
    EndPaint(win, &ps);
}

unsafe fn layout(win: HWND) {
    let (s, (w, h)) = (st(), client(win));
    let (top, bottom) = if s.hidden { (0, 0) } else { (px(TOP), px(BOTTOM)) };
    MoveWindow(s.video, 0, top, w, (h - top - bottom).max(0), 1);
    InvalidateRect(win, null(), 0);
}
/// Sizes the window to the video once, capped to 90% of the screen.
unsafe fn fit(win: HWND) {
    let s = st();
    if s.sized || s.full || s.vw <= 0 || s.vh <= 0 || IsZoomed(win) != 0 { return; }
    up(|s| s.sized = true);
    let work = monitor(win).rcWork;
    let (ww, wh, bars) = (work.right - work.left, work.bottom - work.top, px(TOP + BOTTOM));
    let k = (ww as f64 * 0.9 / s.vw as f64).min((wh as f64 * 0.9 - bars as f64) / s.vh as f64).min(1.0);
    let (w, h) = (((s.vw as f64 * k) as i32).max(px(820)), (s.vh as f64 * k) as i32 + bars);
    SetWindowPos(win, null_mut(), work.left + (ww - w) / 2, work.top + (wh - h) / 2, w, h, SWP_NOZORDER);
}
unsafe fn fullscreen(win: HWND) {
    if !st().full {
        let mut before: WINDOWPLACEMENT = zeroed();
        before.length = size_of::<WINDOWPLACEMENT>() as u32;
        GetWindowPlacement(win, &mut before);
        up(|s| { s.before = before; s.full = true });
        SetWindowLongPtrW(win, GWL_STYLE, ((STYLE & !WS_THICKFRAME) | WS_VISIBLE) as isize);
        let r = monitor(win).rcMonitor;
        SetWindowPos(win, HWND_TOP, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_FRAMECHANGED);
        // Hide at once; remember the pointer so the resize itself does not bring the bars back.
        let mut p: POINT = zeroed();
        GetCursorPos(&mut p);
        up(|s| { s.mouse = p; s.hidden = true; s.hover = -1 });
        KillTimer(win, 1);
        SetCursor(null_mut());
    } else {
        up(|s| { s.full = false; s.hidden = false });
        SetWindowLongPtrW(win, GWL_STYLE, (STYLE | WS_VISIBLE) as isize);
        SetWindowPlacement(win, &st().before);
        SetWindowPos(win, null_mut(), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED);
    }
    layout(win);
}
fn toggle_play() {
    if st().eof { mpv().command(&["seek", "0", "absolute"]); mpv().command(&["set", "pause", "no"]); }
    else { mpv().command(&["cycle", "pause"]); }
}
unsafe fn drag_to(win: HWND, x: i32) {
    let (w, h) = client(win);
    let kind = st().drag;
    let r = if kind == 1 { seek_bar(w, h) } else { vol_bar(w, h) };
    let pct = ((x - r.left) as f64 * 100.0 / (r.right - r.left) as f64).clamp(0.0, 100.0).to_string();
    if kind == 1 { mpv().command(&["seek", &pct, "absolute-percent+exact"]) } else { mpv().command(&["set", "volume", &pct]) }
}

/// Runs only when mpv has news, so the UI never polls.
unsafe fn events(win: HWND) {
    loop {
        let e = mpv().next_event();
        match e.id {
            0 => break,
            1 => { DestroyWindow(win); break; }
            7 if *(e.data as *const i32) == 4 => {
                MessageBoxW(win, wide("This file could not be played.").as_ptr(), wide("Retro Player").as_ptr(), MB_ICONERROR);
                DestroyWindow(win);
            }
            22 => {
                let p = &*(e.data as *const mpv::Property);
                if p.data.is_null() { continue; }
                let int = || *(p.data as *const i64);
                let flag = || *(p.data as *const i32) != 0;
                match e.user {
                    1 => up(|s| s.pos = int()),
                    2 => up(|s| s.len = int()),
                    3 => up(|s| s.paused = flag()),
                    4 => up(|s| s.volume = *(p.data as *const f64)),
                    5 => up(|s| s.vw = int()),
                    6 => up(|s| s.vh = int()),
                    8 => up(|s| s.speed = *(p.data as *const f64)),
                    _ => up(|s| s.eof = flag()),
                }
                if e.user == 5 || e.user == 6 { fit(win); }
                if !st().hidden { InvalidateRect(win, null(), 0); }
            }
            _ => {}
        }
    }
}
extern "C" fn wake(win: *mut c_void) { unsafe { PostMessageW(win, WM_APP, 0, 0); } }

unsafe extern "system" fn proc(win: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let (x, y) = (lp as i16 as i32, (lp >> 16) as i16 as i32);
    match msg {
        WM_APP => events(win),
        WM_PAINT => paint(win),
        WM_ERASEBKGND => return 1,
        WM_SIZE => layout(win),
        WM_NCCALCSIZE if wp != 0 => {
            if IsZoomed(win) != 0 && !st().full { (*(lp as *mut NCCALCSIZE_PARAMS)).rgrc[0] = monitor(win).rcWork; }
        }
        WM_NCHITTEST => {
            let mut p = POINT { x, y };
            ScreenToClient(win, &mut p);
            let (s, (w, h)) = (st(), client(win));
            if s.full { return HTCLIENT as LRESULT; }
            if IsZoomed(win) == 0 {
                let e = px(6);
                let (l, r, t, b) = (p.x < e, p.x >= w - e, p.y < e, p.y >= h - e);
                let hit = match (l, r, t, b) {
                    (true, _, true, _) => HTTOPLEFT, (_, true, true, _) => HTTOPRIGHT,
                    (true, _, _, true) => HTBOTTOMLEFT, (_, true, _, true) => HTBOTTOMRIGHT,
                    (true, ..) => HTLEFT, (_, true, ..) => HTRIGHT,
                    (_, _, true, _) => HTTOP, (.., true) => HTBOTTOM,
                    _ => 0,
                };
                if hit != 0 { return hit as LRESULT; }
            }
            return (if p.y < px(TOP) && p.x < key(w, 2).left { HTCAPTION } else { HTCLIENT }) as LRESULT;
        }
        WM_KEYDOWN => match wp as u16 {
            VK_SPACE => if lp & (1 << 30) == 0 { toggle_play() },
            VK_LEFT => mpv().command(&["seek", "-5", "relative"]),
            VK_RIGHT => mpv().command(&["seek", "5", "relative"]),
            VK_UP => mpv().command(&["add", "volume", "5"]),
            VK_DOWN => mpv().command(&["add", "volume", "-5"]),
            0x46 => fullscreen(win),
            VK_OEM_4 => set_speed(false, false),
            VK_OEM_6 => set_speed(true, false),
            VK_ESCAPE => if st().full { fullscreen(win) } else { DestroyWindow(win); },
            _ => {}
        },
        WM_LBUTTONDOWN => {
            let (s, (w, h)) = (st(), client(win));
            if s.hidden { return 0; }
            if inside(key(w, 0), x, y) { DestroyWindow(win); }
            else if inside(key(w, 1), x, y) {
                if s.full { fullscreen(win) } else { ShowWindow(win, if IsZoomed(win) != 0 { SW_RESTORE } else { SW_MAXIMIZE }); }
            }
            else if inside(key(w, 2), x, y) { ShowWindow(win, SW_MINIMIZE); }
            else if inside(play_key(h), x, y) { toggle_play() }
            else if inside(speed_key(w, h), x, y) { set_speed(true, true) }
            else if inside(full_key(w, h), x, y) { fullscreen(win) }
            else {
                let kind = if inside(grow(seek_bar(w, h)), x, y) { 1 } else if inside(grow(vol_bar(w, h)), x, y) { 2 } else { 0 };
                if kind != 0 { up(|s| s.drag = kind); SetCapture(win); drag_to(win, x); }
            }
        }
        WM_LBUTTONUP => { up(|s| s.drag = 0); ReleaseCapture(); }
        WM_LBUTTONDBLCLK => {
            let h = client(win).1;
            if st().hidden || (y >= px(TOP) && y < h - px(BOTTOM)) { fullscreen(win) }
            else { return proc(win, WM_LBUTTONDOWN, wp, lp); }
        }
        WM_MOUSEMOVE => {
            if st().drag != 0 { drag_to(win, x) }
            let mut p: POINT = zeroed();
            GetCursorPos(&mut p);
            let last = st().mouse;
            if st().hidden && (p.x - last.x).abs().max((p.y - last.y).abs()) < 100 { return 0; }
            if st().full && (p.x != last.x || p.y != last.y) {
                SetTimer(win, 1, 2500, None);
                if st().hidden { up(|s| s.hidden = false); layout(win); }
            }
            up(|s| s.mouse = p);
            let (w, h) = client(win);
            let hover = if !st().hidden && inside(grow(seek_bar(w, h)), x, y) { x } else { -1 };
            if hover != st().hover {
                up(|s| s.hover = hover);
                let mut track = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: win, dwHoverTime: 0 };
                TrackMouseEvent(&mut track);
                InvalidateRect(win, null(), 0);
            }
        }
        0x02A3 => { up(|s| s.hover = -1); InvalidateRect(win, null(), 0); } // WM_MOUSELEAVE
        WM_GETMINMAXINFO => (*(lp as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: px(820), y: px(420) },
        WM_TIMER => {
            let s = st();
            KillTimer(win, 1);
            if s.full && !s.paused && s.drag == 0 { up(|s| s.hidden = true); layout(win); SetCursor(null_mut()); }
        }
        WM_SETCURSOR if st().hidden => { SetCursor(null_mut()); return 1; }
        WM_DPICHANGED => {
            up(|s| s.dpi = (wp & 0xffff) as i32);
            let r = *(lp as *const RECT);
            SetWindowPos(win, null_mut(), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER);
        }
        WM_DESTROY => { ShowWindow(win, SW_HIDE); PostQuitMessage(0); }
        _ => return DefWindowProcW(win, msg, wp, lp),
    }
    0
}

pub unsafe fn run() {
    let title = wide("Retro Player");
    let fail = |m: &str| { MessageBoxW(null_mut(), wide(m).as_ptr(), title.as_ptr(), MB_ICONERROR); };
    let Some(file) = std::env::args_os().nth(1) else { return fail("Open a video with Retro Player from Explorer.") };
    crate::log("loading libmpv");
    let Some(m) = Mpv::load() else { return fail("libmpv-2.dll was not found. Put it in the same folder as this program.") };
    crate::log("libmpv loaded");
    let m = MPV.get_or_init(|| m);
    let name = std::path::Path::new(&file).file_name().unwrap_or(&file).to_string_lossy().into_owned();
    TITLE.set(wide(&name)).ok();

    SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    let mut count = 0u32;
    AddFontMemResourceEx(FONT.as_ptr() as _, FONT.len() as u32, null(), &mut count as *mut u32 as _);
    let instance = GetModuleHandleW(null());
    let class = wide("RetroPlayer");
    let mut wc: WNDCLASSW = zeroed();
    wc.style = CS_DBLCLKS;
    wc.lpfnWndProc = Some(proc);
    wc.hInstance = instance;
    wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
    wc.lpszClassName = class.as_ptr();
    RegisterClassW(&wc);
    up(|s| { s.dpi = GetDpiForSystem() as i32; s.volume = 100.0; s.speed = 1.0; s.hover = -1 });
    let win = CreateWindowExW(0, class.as_ptr(), wide(&name).as_ptr(), STYLE, CW_USEDEFAULT, CW_USEDEFAULT,
        px(1120), px(722), null_mut(), null_mut(), instance, null());
    // Disabled, so clicks over the video reach our window. Style 4 paints it black.
    let video = CreateWindowExW(0, wide("STATIC").as_ptr(), null(), WS_CHILD | WS_VISIBLE | WS_DISABLED | WS_CLIPCHILDREN | 4,
        0, 0, 0, 0, win, null_mut(), instance, null());
    up(|s| s.video = video);
    let corner = DWMWCP_ROUND;
    DwmSetWindowAttribute(win, DWMWA_WINDOW_CORNER_PREFERENCE as u32, &corner as *const _ as _, 4);

    let wid = (video as usize).to_string();
    for (k, v) in [
        ("wid", wid.as_str()), ("hwdec", "auto-safe"), ("profile", "fast"),
        ("demuxer-max-bytes", "32MiB"), ("demuxer-max-back-bytes", "8MiB"), ("keep-open", "yes"),
        ("load-scripts", "no"), ("ytdl", "no"), ("audio-display", "no"), ("volume-max", "100"),
        ("input-default-bindings", "no"), ("input-vo-keyboard", "no"),
    ] { m.option(k, v); }
    if !m.start(wake, win) { return fail("The video engine could not start."); }
    for (id, n, f) in [(1, "time-pos", mpv::INT64), (2, "duration", mpv::INT64), (3, "pause", mpv::FLAG),
        (4, "volume", mpv::DOUBLE), (5, "dwidth", mpv::INT64), (6, "dheight", mpv::INT64), (7, "eof-reached", mpv::FLAG), (8, "speed", mpv::DOUBLE)] {
        m.observe(id, n, f);
    }
    crate::log("window created");
    ShowWindow(win, SW_SHOW);
    layout(win);
    m.command(&["loadfile", &file.to_string_lossy()]);
    let mut msg: MSG = zeroed();
    while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    // Exiting frees mpv; tearing it down from this thread can deadlock an embedded window.
    std::process::exit(0);
}
