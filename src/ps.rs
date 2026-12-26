//! Hidden PowerShell, for the few things without a simple native API.

use crate::win;
use std::os::windows::process::CommandExt;
use std::process::Command;
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

const PRELUDE: &str = "$ErrorActionPreference='Stop';$ProgressPreference='SilentlyContinue';\
    [Console]::OutputEncoding=[Text.Encoding]::UTF8;";

/// Runs a script and returns its output. Values go through environment
/// variables, never into the script text, so they cannot be taken for code.
pub fn run(script: &str, vars: &[(&str, &str)]) -> Result<String, String> {
    let units: Vec<u8> = format!("{PRELUDE}{script}").encode_utf16().flat_map(u16::to_le_bytes).collect();
    let out = Command::new(win::system_exe(r"System32\WindowsPowerShell\v1.0\powershell.exe"))
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-EncodedCommand", &base64(&units)])
        .envs(vars.iter().copied())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim_start_matches('\u{feff}').trim().to_owned())
    } else {
        // Errors arrive as CLIXML when the script itself is encoded.
        let text = String::from_utf8_lossy(&out.stderr);
        let first = text.split("<S S=\"Error\">").nth(1).and_then(|s| s.split("</S>").next());
        Err(first.unwrap_or(text.trim()).replace("_x000D__x000A_", " ").trim().to_owned())
    }
}

fn base64(data: &[u8]) -> String {
    const SET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = u32::from(c[0]) << 16 | u32::from(*c.get(1).unwrap_or(&0)) << 8 | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            let symbol = SET[(n >> (18 - 6 * i) & 63) as usize];
            out.push(if i <= c.len() { symbol as char } else { '=' });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn base64_vectors() {
        for (raw, coded) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foobar", "Zm9vYmFy")] {
            assert_eq!(super::base64(raw.as_bytes()), coded);
        }
    }
}
