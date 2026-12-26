//! Icon, description and dates of a program file.

use crate::win::wide;
use std::time::SystemTime;
use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::Time::FileTimeToSystemTime;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub const ICON: usize = 32;

/// `FileDescription` from the version resource, such as "Visual Studio Code".
pub fn description(path: &str) -> Option<String> {
    let path = wide(path);
    unsafe {
        let size = GetFileVersionInfoSizeW(path.as_ptr(), std::ptr::null_mut());
        if size == 0 {
            return None;
        }
        let mut data = vec![0u32; size.div_ceil(4) as usize];
        if GetFileVersionInfoW(path.as_ptr(), 0, size, data.as_mut_ptr().cast()) == 0 {
            return None;
        }
        let query = |name: &str| {
            let (mut p, mut len) = (std::ptr::null_mut(), 0);
            let ok = VerQueryValueW(data.as_ptr().cast(), wide(name).as_ptr(), &mut p, &mut len);
            (ok != 0 && len > 0 && !p.is_null()).then_some((p, len as usize))
        };
        let (language, _) = query(r"\VarFileInfo\Translation")?;
        let pair = language.cast::<[u16; 2]>().read_unaligned();
        let (text, len) = query(&format!(r"\StringFileInfo\{:04x}{:04x}\FileDescription", pair[0], pair[1]))?;
        let text = String::from_utf16_lossy(std::slice::from_raw_parts(text.cast::<u16>(), len));
        let text = text.trim_end_matches('\0').trim();
        (!text.is_empty()).then(|| text.to_owned())
    }
}

/// 32 x 32 RGBA pixels of the program icon.
pub fn icon(path: &str) -> Option<Vec<u8>> {
    let mut name = [0u16; 260];
    let path = wide(path);
    if path.len() > name.len() {
        return None;
    }
    name[..path.len()].copy_from_slice(&path);
    unsafe {
        let mut icon: HICON = std::ptr::null_mut();
        let n = PrivateExtractIconsW(name.as_ptr(), 0, ICON as i32, ICON as i32, &mut icon, std::ptr::null_mut(), 1, 0);
        if n == 0 || n == u32::MAX || icon.is_null() {
            return None;
        }
        let pixels = pixels(icon);
        DestroyIcon(icon);
        pixels
    }
}

unsafe fn pixels(icon: HICON) -> Option<Vec<u8>> {
    unsafe {
        let mut info: ICONINFO = std::mem::zeroed();
        if GetIconInfo(icon, &mut info) == 0 {
            return None;
        }
        let dc = CreateCompatibleDC(std::ptr::null_mut());
        let read = |bitmap: HBITMAP| {
            let mut header: BITMAPINFO = std::mem::zeroed();
            header.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            header.bmiHeader.biWidth = ICON as i32;
            header.bmiHeader.biHeight = -(ICON as i32);
            header.bmiHeader.biPlanes = 1;
            header.bmiHeader.biBitCount = 32;
            let mut data = vec![0u8; ICON * ICON * 4];
            let lines = GetDIBits(dc, bitmap, 0, ICON as u32, data.as_mut_ptr().cast(), &mut header, DIB_RGB_COLORS);
            (lines == ICON as i32).then_some(data)
        };
        let color = if info.hbmColor.is_null() { None } else { read(info.hbmColor) };
        let mask = read(info.hbmMask);
        DeleteDC(dc);
        DeleteObject(info.hbmColor);
        DeleteObject(info.hbmMask);
        let mut data = color?;
        // Old icons have no alpha channel: their mask tells what is transparent.
        if data.chunks_exact(4).all(|p| p[3] == 0) {
            let mask = mask?;
            for (p, m) in data.chunks_exact_mut(4).zip(mask.chunks_exact(4)) {
                p[3] = if m[0] == 0 { 255 } else { 0 };
            }
        }
        data.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
        Some(data)
    }
}

/// Local date and time.
pub fn date(t: SystemTime) -> String {
    let since = t.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default();
    let ticks = (since.as_nanos() / 100) as u64 + 116_444_736_000_000_000;
    let utc = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    unsafe {
        let mut local: FILETIME = std::mem::zeroed();
        let mut s: SYSTEMTIME = std::mem::zeroed();
        FileTimeToLocalFileTime(&utc, &mut local);
        FileTimeToSystemTime(&local, &mut s);
        format!("{:04}-{:02}-{:02} {:02}:{:02}", s.wYear, s.wMonth, s.wDay, s.wHour, s.wMinute)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_own_resources() {
        let exe = std::env::current_exe().unwrap();
        // The version resource is linked in by build.rs.
        assert_eq!(description(&exe.to_string_lossy()).as_deref(), Some("Tiyara"));
        let icon = icon(&exe.to_string_lossy()).expect("embedded icon");
        assert_eq!(icon.len(), ICON * ICON * 4);
        assert!(icon.chunks_exact(4).any(|p| p[3] > 200));
        assert!(date(SystemTime::UNIX_EPOCH).starts_with("19"));
    }
}
