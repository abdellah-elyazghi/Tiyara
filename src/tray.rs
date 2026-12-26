//! Icon near the clock: live RAM percentage, notifications and a menu.

use crate::i18n::t;
use crate::win::{self, wide};
use crate::worker::{Op, Plan, Topic, Worker};
use ab_glyph::{Font, FontRef, PxScale, ScaleFont};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Mutex, OnceLock};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const SIZE: usize = 32;
const CALLBACK: u32 = WM_APP + 1;
/// Sent by a second copy of the program: bring the window back.
const SHOW: u32 = WM_APP + 2;
/// Asks the tray thread to turn the shortcuts on (1) or off (0).
const HOTKEYS: u32 = WM_APP + 3;
/// Ctrl + Alt + this key.
pub const KEYS: [(i32, char); 3] = [(1, 'R'), (2, 'T'), (3, 'P')];
const CLASS: &str = "TiyaraTray";

static WORKER: OnceLock<Worker> = OnceLock::new();
static WINDOW: AtomicIsize = AtomicIsize::new(0);
static STATE: Mutex<State> = Mutex::new(State { drawn: None, icon: 0, tip: String::new() });

struct State {
    /// Percentage shown and its colour: redrawn only when one changes.
    drawn: Option<(u32, [u8; 3])>,
    icon: isize,
    tip: String,
}

pub fn start(worker: Worker) {
    if WORKER.set(worker).is_ok() {
        std::thread::spawn(run);
    }
}

/// Asks the copy already running to show its window.
pub fn wake_other() -> bool {
    unsafe {
        let w = FindWindowW(wide(CLASS).as_ptr(), std::ptr::null());
        if w.is_null() {
            return false;
        }
        AllowSetForegroundWindow(ASFW_ANY);
        PostMessageW(w, SHOW, 0, 0) != 0
    }
}

/// Waits for the copy started by the scheduled task, then shows its window.
pub fn wait_and_wake() -> bool {
    (0..60).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(200));
        wake_other()
    })
}

/// Turns the keyboard shortcuts on or off. Does nothing if already so.
pub fn set_hotkeys(on: bool) {
    static STATE: AtomicIsize = AtomicIsize::new(0);
    let w = WINDOW.load(Ordering::Acquire);
    if w != 0 && STATE.swap(on as isize, Ordering::AcqRel) != on as isize {
        unsafe { PostMessageW(w as HWND, HOTKEYS, on as usize, 0) };
    }
}

fn run() {
    unsafe {
        let class = wide(CLASS);
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(procedure);
        wc.hInstance = GetModuleHandleW(std::ptr::null());
        wc.lpszClassName = class.as_ptr();
        RegisterClassW(&wc);
        // A hidden top-level window, so that it hears about taskbar restarts.
        let w = CreateWindowExW(
            0,
            class.as_ptr(),
            class.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            wc.hInstance,
            std::ptr::null(),
        );
        if w.is_null() {
            return;
        }
        // A copy without admin rights may still ask this one to show up.
        ChangeWindowMessageFilterEx(w, SHOW, MSGFLT_ALLOW, std::ptr::null_mut());
        WINDOW.store(w as isize, Ordering::Release);
        let mut m: MSG = std::mem::zeroed();
        while GetMessageW(&mut m, std::ptr::null_mut(), 0, 0) > 0 {
            DispatchMessageW(&m);
        }
    }
}

unsafe extern "system" fn procedure(w: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    static RESTARTED: OnceLock<u32> = OnceLock::new();
    let restarted = *RESTARTED.get_or_init(|| unsafe { RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()) });
    let Some(worker) = WORKER.get() else {
        return unsafe { DefWindowProcW(w, message, wp, lp) };
    };
    match message {
        CALLBACK => {
            match lp as u32 {
                WM_LBUTTONUP => worker.toggle_panel(),
                WM_LBUTTONDBLCLK | NIN_BALLOONUSERCLICK => worker.show_window(),
                WM_RBUTTONUP => unsafe { menu(w, worker) },
                _ => {}
            }
            0
        }
        HOTKEYS => {
            for (id, key) in KEYS {
                unsafe {
                    UnregisterHotKey(w, id);
                    if wp == 1 && RegisterHotKey(w, id, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, key as u32) == 0 {
                        let text = crate::tf!(
                            "Ctrl+Alt+{key} est déjà pris par un autre programme.",
                            "Ctrl+Alt+{key} is already used by another program."
                        );
                        worker.log(Topic::System, false, t("Raccourci", "Shortcut"), text, 0);
                    }
                }
            }
            0
        }
        WM_HOTKEY => {
            match wp {
                1 => worker.run(Op::TrimAll),
                2 => worker.show_window(),
                _ => worker.toggle_panel(),
            }
            0
        }
        SHOW => {
            worker.show_window();
            0
        }
        m if m == restarted => {
            // Explorer restarted and forgot the icon: the next update adds it back.
            STATE.lock().unwrap_or_else(|e| e.into_inner()).drawn = None;
            0
        }
        _ => unsafe { DefWindowProcW(w, message, wp, lp) },
    }
}

unsafe fn menu(w: HWND, worker: &Worker) {
    unsafe {
        let m = CreatePopupMenu();
        let item = |id: usize, text: &str| AppendMenuW(m, MF_STRING, id, wide(text).as_ptr());
        let line = || AppendMenuW(m, MF_SEPARATOR, 0, std::ptr::null());
        item(1, t("Ouvrir Tiyara", "Open Tiyara"));
        item(2, t("Mini-fenêtre", "Mini window"));
        line();
        item(3, t("Alléger la RAM", "Trim RAM"));
        item(4, t("Vider le cache Standby", "Purge Standby"));
        line();
        let profiles = worker.lock().profiles.clone();
        for (i, p) in profiles.iter().enumerate().take(50) {
            item(100 + i, &format!("{} : {}", t("Profil", "Profile"), p.name.replace('&', "&&")));
        }
        line();
        item(9, t("Quitter", "Quit"));
        let mut p = POINT { x: 0, y: 0 };
        GetCursorPos(&mut p);
        // Without this the menu would stay open when clicking elsewhere.
        SetForegroundWindow(w);
        let choice = TrackPopupMenu(m, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON, p.x, p.y, 0, w, std::ptr::null());
        DestroyMenu(m);
        match choice as usize {
            1 => worker.show_window(),
            2 => worker.toggle_hud(),
            3 => worker.run(Op::TrimAll),
            4 => worker.run(Op::Purge),
            9 => {
                worker.shutdown();
                std::process::exit(0);
            }
            n if n >= 100 => {
                if let Some(p) = profiles.get(n - 100) {
                    worker.run(Op::Run(Plan::from_profile(p)));
                }
            }
            _ => {}
        }
    }
}

fn data() -> Option<NOTIFYICONDATAW> {
    let w = WINDOW.load(Ordering::Acquire);
    (w != 0).then(|| unsafe {
        let mut d: NOTIFYICONDATAW = std::mem::zeroed();
        d.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        d.hWnd = w as HWND;
        d.uID = 1;
        d
    })
}

fn put(target: &mut [u16], text: &str) {
    let text: Vec<u16> = text.encode_utf16().take(target.len() - 1).collect();
    target[..text.len()].copy_from_slice(&text);
    target[text.len()] = 0;
}

pub fn update(percent: f32, tip: &str) {
    let Some(mut d) = data() else { return };
    let percent = percent.round().clamp(0.0, 99.0) as u32;
    let color = match percent {
        85.. => [0xFF, 0x4F, 0xA3],
        70..=84 => [0xFF, 0xB3, 0x47],
        _ => [0x38, 0xD6, 0xF5],
    };
    let mut s = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let redraw = s.drawn != Some((percent, color));
    if !redraw && s.tip == tip {
        return;
    }
    put(&mut d.szTip[..64], tip);
    d.uFlags = NIF_TIP | NIF_ICON | NIF_MESSAGE;
    d.uCallbackMessage = CALLBACK;
    let old = s.icon;
    if redraw {
        s.icon = unsafe { make_icon(&draw(percent, color)) } as isize;
    }
    d.hIcon = s.icon as HICON;
    unsafe {
        if s.drawn.is_none() || Shell_NotifyIconW(NIM_MODIFY, &d) == 0 {
            Shell_NotifyIconW(NIM_DELETE, &d);
            if Shell_NotifyIconW(NIM_ADD, &d) == 0 {
                // The taskbar is not ready yet: try again at the next reading.
                if redraw {
                    DestroyIcon(s.icon as HICON);
                    s.icon = old;
                }
                s.drawn = None;
                return;
            }
        }
        if redraw && old != 0 {
            DestroyIcon(old as HICON);
        }
    }
    s.drawn = Some((percent, color));
    s.tip = tip.to_owned();
}

pub fn notify(title: &str, text: &str) {
    let Some(mut d) = data() else { return };
    d.uFlags = NIF_INFO;
    d.dwInfoFlags = NIIF_WARNING | NIIF_RESPECT_QUIET_TIME;
    put(&mut d.szInfoTitle, title);
    put(&mut d.szInfo, text);
    unsafe { Shell_NotifyIconW(NIM_MODIFY, &d) };
}

pub fn remove() {
    if let Some(d) = data() {
        unsafe { Shell_NotifyIconW(NIM_DELETE, &d) };
    }
}

fn font_data() -> &'static [u8] {
    static DATA: OnceLock<Vec<u8>> = OnceLock::new();
    DATA.get_or_init(|| {
        ["seguisb.ttf", "segoeuib.ttf", "segoeui.ttf", "arial.ttf"]
            .iter()
            .find_map(|f| std::fs::read(win::system_exe(&format!(r"Fonts\{f}"))).ok())
            .unwrap_or_default()
    })
}

/// Hexagonal badge with the number, as RGBA.
fn draw(percent: u32, color: [u8; 3]) -> Vec<u8> {
    let mut px = vec![0u8; SIZE * SIZE * 4];
    let half = SIZE as f32 / 2.0;
    for (i, p) in px.chunks_exact_mut(4).enumerate() {
        // Distance to a hexagon standing on a corner, slightly rounded.
        let (x, y) = (((i % SIZE) as f32 + 0.5 - half).abs(), ((i / SIZE) as f32 + 0.5 - half).abs());
        let d = (x - 15.4).max(x * 0.5 + y * 0.866 - 14.6);
        p[..3].copy_from_slice(&color);
        p[3] = ((0.5 - d).clamp(0.0, 1.0) * 255.0) as u8;
    }
    let Ok(font) = FontRef::try_from_slice(font_data()) else { return px };
    let text = percent.to_string();
    let scale = PxScale::from(25.0);
    let scaled = font.as_scaled(scale);
    let width: f32 = text.chars().map(|c| scaled.h_advance(font.glyph_id(c))).sum();
    let mut x = (SIZE as f32 - width) / 2.0;
    // Digits are as tall as a capital letter: centre on that, not on the line.
    let tall = font.outline_glyph(font.glyph_id('0').with_scale(scale)).map_or(20.0, |g| g.px_bounds().height());
    let baseline = (SIZE as f32 + tall) / 2.0;
    for c in text.chars() {
        let id = font.glyph_id(c);
        if let Some(g) = font.outline_glyph(id.with_scale_and_position(scale, ab_glyph::point(x, baseline))) {
            let b = g.px_bounds();
            g.draw(|gx, gy, cover| {
                let (px_x, px_y) = (gx as i32 + b.min.x as i32, gy as i32 + b.min.y as i32);
                if (0..SIZE as i32).contains(&px_x) && (0..SIZE as i32).contains(&px_y) {
                    let at = (px_y as usize * SIZE + px_x as usize) * 4;
                    for (k, dark) in [0x0Du8, 0x10, 0x17].into_iter().enumerate() {
                        px[at + k] = (f32::from(px[at + k]) * (1.0 - cover) + f32::from(dark) * cover) as u8;
                    }
                }
            });
        }
        x += scaled.h_advance(id);
    }
    px
}

unsafe fn make_icon(rgba: &[u8]) -> HICON {
    unsafe {
        let bgra: Vec<u8> = rgba.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0], p[3]]).collect();
        let color = CreateBitmap(SIZE as i32, SIZE as i32, 1, 32, bgra.as_ptr().cast());
        let mask = CreateBitmap(SIZE as i32, SIZE as i32, 1, 1, [0u8; SIZE * SIZE / 8].as_ptr().cast());
        let info = ICONINFO { fIcon: 1, xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color };
        let icon = CreateIconIndirect(&info);
        DeleteObject(color);
        DeleteObject(mask);
        icon
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn badge_is_drawn_and_becomes_an_icon() {
        let px = draw(68, [0x22, 0xC5, 0x5E]);
        assert_eq!(px[3], 0, "corners are transparent");
        assert_eq!(px[(16 * SIZE + 3) * 4 + 3], 255);
        let dark = px.chunks_exact(4).filter(|p| p[1] < 60).count();
        assert!((40..500).contains(&dark), "digits are visible: {dark}");
        let icon = unsafe { make_icon(&px) };
        assert!(!icon.is_null());
        unsafe { DestroyIcon(icon) };
    }
}
