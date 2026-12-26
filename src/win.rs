//! Small safe helpers around Win32: strings, errors, elevation, launching.

use crate::i18n::t;
use std::ffi::c_void;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Security::*;
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// # Safety
/// `p` must be null or point to a NUL-terminated UTF-16 string.
pub unsafe fn from_wide_ptr(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut len = 0;
    while *p.add(len) != 0 {
        len += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(p, len))
}

pub fn error_text(code: u32) -> String {
    match code {
        ERROR_ACCESS_DENIED if is_elevated() => t(
            "Accès refusé, même en administrateur : ce programme se protège lui-même.",
            "Access denied, even as administrator: this program protects itself.",
        )
        .into(),
        ERROR_ACCESS_DENIED => {
            t("Accès refusé. Relance d'abord Tiyara en administrateur.", "Access denied. Relaunch Tiyara as administrator first.").into()
        }
        ERROR_SERVICE_DISABLED => {
            t("Le service est désactivé. Passe-le en Manuel, puis démarre-le.", "The service is Disabled. Set it to Manual, then start it.")
                .into()
        }
        ERROR_CANCELLED => t("Annulé dans la fenêtre de Windows.", "Cancelled at the Windows prompt.").into(),
        _ => std::io::Error::from_raw_os_error(code as i32).to_string(),
    }
}

pub fn last_error() -> String {
    error_text(unsafe { GetLastError() })
}

/// Kernel handle closed on drop.
pub struct Handle(pub HANDLE);

impl Handle {
    pub fn process(pid: u32, access: u32) -> Result<Self, String> {
        let h = unsafe { OpenProcess(access, 0, pid) };
        if h.is_null() {
            Err(last_error())
        } else {
            Ok(Self(h))
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

pub fn is_elevated() -> bool {
    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let token = Handle(token);
        let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut len = 0;
        GetTokenInformation(
            token.0,
            TokenElevation,
            (&mut elevation as *mut TOKEN_ELEVATION).cast(),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        ) != 0
            && elevation.TokenIsElevated != 0
    }
}

fn shell_execute(verb: &str, file: &str, args: &str) -> Result<(), String> {
    let (verb, file, args) = (wide(verb), wide(file), wide(args));
    let r = unsafe { ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), file.as_ptr(), args.as_ptr(), std::ptr::null(), SW_SHOWNORMAL) };
    if r as usize > 32 {
        Ok(())
    } else {
        Err(last_error())
    }
}

/// Tells the new copy to wait for this one to leave.
pub const REPLACE: &str = "--replace";

pub fn relaunch_as_admin() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    shell_execute("runas", &exe.to_string_lossy(), REPLACE)
}

/// Keeps Tiyara to one copy. False if another one is already running.
static INSTANCE: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

/// Lets another copy become the running one.
pub fn release_instance() {
    let m = INSTANCE.swap(0, std::sync::atomic::Ordering::AcqRel);
    if m != 0 {
        unsafe { CloseHandle(m as HANDLE) };
    }
}

pub fn single_instance(replace: bool) -> bool {
    use windows_sys::Win32::System::Threading::CreateMutexW;
    let begin = std::time::Instant::now();
    loop {
        // Held until the process ends. "Access denied" means an elevated copy has it.
        let m = unsafe { CreateMutexW(std::ptr::null(), 0, wide(r"Local\Tiyara").as_ptr()) };
        let error = unsafe { GetLastError() };
        if !m.is_null() && error != ERROR_ALREADY_EXISTS {
            INSTANCE.store(m as isize, std::sync::atomic::Ordering::Release);
            return true;
        }
        if !m.is_null() {
            unsafe { CloseHandle(m) };
        }
        if !replace || begin.elapsed().as_secs() >= 8 {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(150));
    }
}

/// Opens a program or document the way a double-click would.
pub fn open(file: &str, args: &str) -> Result<(), String> {
    shell_execute("open", file, args)
}

/// Finds our own window by its title and gives it a title bar that matches the
/// interface. Returns the window handle.
pub fn dark_title_bar(title: &str) -> Option<isize> {
    use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
    unsafe {
        let w = FindWindowW(std::ptr::null(), wide(title).as_ptr());
        let mut pid = 0;
        GetWindowThreadProcessId(w, &mut pid);
        if w.is_null() || pid != std::process::id() {
            return None;
        }
        // Dark mode is attribute 20 (19 before Windows 10 2004). 35 is the caption
        // colour, for Windows 11 only. An unknown attribute is ignored.
        const CAPTION: u32 = 0x002B_0B17;
        for (attribute, value) in [(19u32, 1u32), (20, 1), (35, CAPTION)] {
            DwmSetWindowAttribute(w, attribute, (&raw const value).cast(), 4);
        }
        Some(w as isize)
    }
}

/// Rounded, slightly transparent mini window.
pub fn round_window(title: &str, radius: i32) -> bool {
    use windows_sys::Win32::Graphics::Gdi::{CreateRoundRectRgn, SetWindowRgn};
    unsafe {
        let w = FindWindowW(std::ptr::null(), wide(title).as_ptr());
        if w.is_null() {
            return false;
        }
        let mut r: RECT = std::mem::zeroed();
        GetWindowRect(w, &mut r);
        SetWindowRgn(w, CreateRoundRectRgn(0, 0, r.right - r.left + 1, r.bottom - r.top + 1, radius, radius), 1);
        SetWindowLongPtrW(w, GWL_EXSTYLE, GetWindowLongPtrW(w, GWL_EXSTYLE) | WS_EX_LAYERED as isize);
        SetLayeredWindowAttributes(w, 0, 236, LWA_ALPHA);
        true
    }
}

/// Shows a window as a pop-up in the corner of the screen where the mouse is.
pub fn pop_up(title: &str) {
    use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST};
    unsafe {
        let w = FindWindowW(std::ptr::null(), wide(title).as_ptr());
        if w.is_null() {
            return;
        }
        let mut at = POINT { x: 0, y: 0 };
        GetCursorPos(&mut at);
        let mut m: MONITORINFO = std::mem::zeroed();
        m.cbSize = size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST), &mut m);
        let mut r: RECT = std::mem::zeroed();
        GetWindowRect(w, &mut r);
        let (width, height) = (r.right - r.left, r.bottom - r.top);
        let area = m.rcWork;
        let x = (at.x - width / 2).clamp(area.left + 8, (area.right - width - 8).max(area.left + 8));
        // Next to the taskbar, wherever it is.
        let low = at.y > (area.top + area.bottom) / 2;
        let y = if low { area.bottom - height - 8 } else { area.top + 8 };
        SetWindowPos(w, HWND_TOPMOST, x, y, 0, 0, SWP_NOSIZE | SWP_SHOWWINDOW);
        SetForegroundWindow(w);
    }
}

/// Whether a window is visible, and whether it is the active one.
pub fn window_state(title: &str) -> (bool, bool) {
    unsafe {
        let w = FindWindowW(std::ptr::null(), wide(title).as_ptr());
        (!w.is_null() && IsWindowVisible(w) != 0, !w.is_null() && GetForegroundWindow() == w)
    }
}

pub fn hide_by_title(title: &str) {
    unsafe {
        let w = FindWindowW(std::ptr::null(), wide(title).as_ptr());
        if !w.is_null() {
            ShowWindow(w, SW_HIDE);
        }
    }
}

/// Whether a window placed there (in points) would be on one of the monitors.
pub fn on_screen(x: f32, y: f32, width: f32, height: f32, scale: f32) -> bool {
    let metric = |i| unsafe { GetSystemMetrics(i) } as f32 / scale;
    let (left, top) = (metric(SM_XVIRTUALSCREEN), metric(SM_YVIRTUALSCREEN));
    x >= left && y >= top && x + width <= left + metric(SM_CXVIRTUALSCREEN) && y + height <= top + metric(SM_CYVIRTUALSCREEN)
}

/// Modal error box, for failures before the interface exists.
pub fn error_box(text: &str) {
    let (text, title) = (wide(text), wide("Tiyara"));
    unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), MB_OK | MB_ICONERROR) };
}

/// Starts a program with the *normal* user rights, even when Tiyara is
/// elevated: apps such as VS Code or Firefox must not inherit admin rights.
pub fn launch(file: &str, args: &str) -> Result<(), String> {
    if !is_elevated() {
        return shell_execute("open", file, args);
    }
    match launch_with_shell_token(file, args) {
        // The program itself asks for elevation: let Windows handle it.
        Err(code) if code == ERROR_ELEVATION_REQUIRED => shell_execute("open", file, args),
        // Explorer runs with normal rights and starts what it is asked to open.
        Err(_) if args.is_empty() => shell_execute("open", &system_exe("explorer.exe"), &format!("\"{file}\"")),
        Err(code) => Err(error_text(code)),
        Ok(()) => Ok(()),
    }
}

fn launch_with_shell_token(file: &str, args: &str) -> Result<(), u32> {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(GetShellWindow(), &mut pid);
        let shell = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if shell.is_null() {
            return Err(GetLastError());
        }
        let shell = Handle(shell);
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(shell.0, TOKEN_DUPLICATE, &mut token) == 0 {
            return Err(GetLastError());
        }
        let token = Handle(token);
        let mut primary: HANDLE = std::ptr::null_mut();
        let access = TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY | TOKEN_DUPLICATE | TOKEN_ADJUST_DEFAULT | TOKEN_ADJUST_SESSIONID;
        if DuplicateTokenEx(token.0, access, std::ptr::null(), SecurityImpersonation, TokenPrimary, &mut primary) == 0 {
            return Err(GetLastError());
        }
        let primary = Handle(primary);
        let mut command = wide(&format!("\"{file}\" {args}"));
        let dir = Path::new(file).parent().filter(|d| d.is_dir()).map(|d| wide(&d.to_string_lossy()));
        let mut si: STARTUPINFOW = std::mem::zeroed();
        si.cb = size_of::<STARTUPINFOW>() as u32;
        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
        if CreateProcessWithTokenW(
            primary.0,
            LOGON_WITH_PROFILE,
            std::ptr::null(),
            command.as_mut_ptr(),
            CREATE_NEW_CONSOLE,
            std::ptr::null(),
            dir.as_ref().map_or(std::ptr::null(), |d| d.as_ptr()),
            &si,
            &mut pi,
        ) == 0
        {
            return Err(GetLastError());
        }
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
        Ok(())
    }
}

pub fn system_exe(name: &str) -> String {
    expand_env(&format!(r"%SystemRoot%\{name}"))
}

/// Expands `%VAR%`; unknown variables are left untouched.
pub fn expand_env(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('%') else {
            out.push_str(&rest[start..]);
            return out;
        };
        match std::env::var(&after[..end]) {
            Ok(v) => out.push_str(&v),
            Err(_) => out.push_str(&rest[start..start + end + 2]),
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

/// Real folder location, correct even when OneDrive redirects the Desktop.
pub fn known_folder(id: &GUID) -> Option<PathBuf> {
    unsafe {
        let mut p: *mut u16 = std::ptr::null_mut();
        let hr = SHGetKnownFolderPath(id, 0, std::ptr::null_mut(), &mut p);
        let path = (hr >= 0 && !p.is_null()).then(|| PathBuf::from(from_wide_ptr(p)));
        CoTaskMemFree(p as *const c_void);
        path
    }
}

pub fn desktop_dir() -> PathBuf {
    known_folder(&FOLDERID_Desktop).unwrap_or_else(|| PathBuf::from(expand_env(r"%USERPROFILE%\Desktop")))
}

/// Creates `Tiyara.lnk` on the Desktop, pointing at this executable.
pub fn create_desktop_shortcut() -> Result<String, String> {
    // The installed copy, if there is one: it never moves.
    let installed = crate::install::path();
    let exe = if installed.is_file() { installed } else { std::env::current_exe().map_err(|e| e.to_string())? };
    let link = desktop_dir().join("Tiyara.lnk");
    // Paths travel through environment variables, so quotes in them are harmless.
    let script = "$ErrorActionPreference='Stop';\
        $s=(New-Object -ComObject WScript.Shell).CreateShortcut($env:RM_LINK);\
        $s.TargetPath=$env:RM_EXE;$s.IconLocation=$env:RM_EXE;$s.Save()";
    let status = Command::new(system_exe(r"System32\WindowsPowerShell\v1.0\powershell.exe"))
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .env("RM_LINK", &link)
        .env("RM_EXE", &exe)
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map_err(|e| e.to_string())?;
    if status.success() && link.exists() {
        Ok(crate::tf!("Raccourci créé : {}", "Shortcut created: {}", link.display()))
    } else {
        Err(t("PowerShell n'a pas pu créer le raccourci.", "PowerShell could not create the shortcut.").into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_expansion() {
        std::env::set_var("RM_T", "abc");
        assert_eq!(expand_env(r"%RM_T%\x"), r"abc\x");
        assert_eq!(expand_env("%NOPE_X%-%RM_T%"), "%NOPE_X%-abc");
        assert_eq!(expand_env("100% sure"), "100% sure");
    }
}
