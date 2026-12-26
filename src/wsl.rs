//! `%USERPROFILE%\.wslconfig`: memory cap for WSL2 and Docker.

use crate::win;
use std::path::PathBuf;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Limits {
    pub memory: String,
    pub swap: String,
    pub processors: String,
    /// `gradual`, `dropCache`, `disabled`, or empty.
    pub reclaim: String,
}

pub fn path() -> PathBuf {
    PathBuf::from(win::expand_env(r"%USERPROFILE%\.wslconfig"))
}

pub fn load() -> Limits {
    let text = std::fs::read_to_string(path()).unwrap_or_default();
    Limits {
        memory: get(&text, "wsl2", "memory"),
        swap: get(&text, "wsl2", "swap"),
        processors: get(&text, "wsl2", "processors"),
        reclaim: get(&text, "experimental", "autoMemoryReclaim"),
    }
}

impl Limits {
    pub fn valid(&self) -> bool {
        let size = |s: &str| {
            let s = s.trim();
            let digits = s.trim_end_matches(|c: char| c.is_ascii_alphabetic());
            let unit = &s[digits.len()..];
            s.is_empty() || (digits.parse::<u32>().is_ok_and(|n| n > 0 || unit.is_empty()) && (["GB", "MB"].contains(&unit) || s == "0"))
        };
        let cpu = self.processors.trim();
        size(&self.memory)
            && self.memory.trim() != "0"
            && size(&self.swap)
            && (cpu.is_empty() || cpu.parse::<u32>().is_ok_and(|n| (1..=256).contains(&n)))
    }

    pub fn save(&self) -> Result<(), String> {
        let mut text = std::fs::read_to_string(path()).unwrap_or_default();
        for (section, key, value) in [
            ("wsl2", "memory", &self.memory),
            ("wsl2", "swap", &self.swap),
            ("wsl2", "processors", &self.processors),
            ("experimental", "autoMemoryReclaim", &self.reclaim),
        ] {
            text = set(&text, section, key, value.trim());
        }
        std::fs::write(path(), text).map_err(|e| e.to_string())
    }
}

fn section_of(line: &str) -> Option<&str> {
    line.trim().strip_prefix('[')?.split(']').next().map(str::trim)
}

fn key_of(line: &str) -> Option<&str> {
    let l = line.trim();
    if l.starts_with('#') || l.starts_with(';') {
        return None;
    }
    l.split_once('=').map(|(k, _)| k.trim())
}

fn get(text: &str, section: &str, key: &str) -> String {
    let mut inside = false;
    for line in text.lines() {
        if let Some(s) = section_of(line) {
            inside = s.eq_ignore_ascii_case(section);
        } else if inside && key_of(line).is_some_and(|k| k.eq_ignore_ascii_case(key)) {
            let value = line.split_once('=').map_or("", |x| x.1);
            return value.split('#').next().unwrap_or("").trim().to_owned();
        }
    }
    String::new()
}

/// Changes one key and leaves every other line, comment included, untouched.
/// An empty value removes the key.
fn set(text: &str, section: &str, key: &str, value: &str) -> String {
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let mut inside = false;
    let mut insert_at = None;
    let mut found = None;
    for (i, line) in lines.iter().enumerate() {
        if let Some(s) = section_of(line) {
            inside = s.eq_ignore_ascii_case(section);
            if inside {
                insert_at = Some(i + 1);
            }
        } else if inside {
            if key_of(line).is_some_and(|k| k.eq_ignore_ascii_case(key)) {
                found = Some(i);
                break;
            }
            if !line.trim().is_empty() {
                insert_at = Some(i + 1);
            }
        }
    }
    let entry = format!("{key}={value}");
    match (found, value.is_empty()) {
        (Some(i), true) => drop(lines.remove(i)),
        (Some(i), false) => {
            // Rewriting an unchanged value would lose a trailing comment.
            if get(&format!("[x]\n{}", lines[i]), "x", key) != value {
                lines[i] = entry;
            }
        }
        (None, true) => {}
        (None, false) => match insert_at {
            Some(i) => lines.insert(i, entry),
            None => {
                if lines.last().is_some_and(|l| !l.trim().is_empty()) {
                    lines.push(String::new());
                }
                lines.push(format!("[{section}]"));
                lines.push(entry);
            }
        },
    }
    if lines.is_empty() {
        String::new()
    } else {
        lines.join("\r\n") + "\r\n"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_everything_else() {
        let text = "# mine\n[wsl2]\nmemory=8GB # cap\nkernel=C:\\\\k\n\n[experimental]\nsparseVhd=true\n";
        let out = set(&set(&set(text, "wsl2", "memory", "4GB"), "wsl2", "swap", "2GB"), "experimental", "autoMemoryReclaim", "gradual");
        assert_eq!(out, "# mine\r\n[wsl2]\r\nmemory=4GB\r\nkernel=C:\\\\k\r\nswap=2GB\r\n\r\n[experimental]\r\nsparseVhd=true\r\nautoMemoryReclaim=gradual\r\n");
        assert_eq!(get(&out, "WSL2", "Memory"), "4GB");
        assert!(set(text, "wsl2", "memory", "8GB").contains("# cap"));
        assert!(!set(&out, "wsl2", "swap", "").contains("swap"));
        assert_eq!(set("", "wsl2", "memory", "6GB"), "[wsl2]\r\nmemory=6GB\r\n");
    }

    #[test]
    fn validation() {
        let l = |m: &str, s: &str, p: &str| Limits { memory: m.into(), swap: s.into(), processors: p.into(), reclaim: String::new() };
        assert!(l("6GB", "0", "4").valid() && l("", "", "").valid() && l("512MB", "2GB", "").valid());
        assert!(!l("6", "", "").valid() && !l("lots", "", "").valid() && !l("6GB", "", "0").valid() && !l("0GB", "", "").valid());
    }
}
