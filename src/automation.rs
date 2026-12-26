//! Auto-trim watchdog and memory notifications.

use crate::health::percent;
use crate::metrics::SystemStats;
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub enabled: bool,
    pub ram: u32,
    pub commit: u32,
    pub cooldown_minutes: u32,
    pub purge: bool,
    /// Comma-separated program names that are never trimmed.
    pub exclude: String,
    pub leak_window: u32,
    pub leak_threshold: u32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: false,
            ram: 88,
            commit: 85,
            cooldown_minutes: 5,
            purge: false,
            exclude: "code, idea64".into(),
            leak_window: 15,
            leak_threshold: 15,
        }
    }
}

/// `"Code.exe, idea64 "` -> `["code", "idea64"]`
pub fn names(list: &str) -> Vec<String> {
    list.split([',', ';']).map(|n| crate::metrics::process_key(n.trim())).filter(|n| !n.is_empty()).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Status {
    #[default]
    Off,
    Armed,
    Cooldown(u64),
}

#[derive(Default)]
pub struct Watchdog {
    over: u32,
    last: Option<Instant>,
}

impl Watchdog {
    /// True when a trim must run now: twice in a row over a limit, outside cooldown.
    pub fn tick(&mut self, c: &Config, s: &SystemStats, now: Instant) -> bool {
        let over = percent(s.used(), s.total) >= c.ram as f32 || percent(s.commit, s.commit_limit) >= c.commit as f32;
        self.over = if over && c.enabled { self.over + 1 } else { 0 };
        if self.over < 2 || !matches!(self.status(c, now), Status::Armed) {
            return false;
        }
        self.over = 0;
        self.last = Some(now);
        true
    }

    pub fn status(&self, c: &Config, now: Instant) -> Status {
        if !c.enabled {
            return Status::Off;
        }
        let pause = Duration::from_secs(u64::from(c.cooldown_minutes) * 60);
        match self.last.map(|l| pause.saturating_sub(now.duration_since(l))) {
            Some(left) if !left.is_zero() => Status::Cooldown(left.as_secs()),
            _ => Status::Armed,
        }
    }
}

/// Fires once when a level is reached, then again only after it went back down
/// by 5 points, or after 15 minutes.
#[derive(Default)]
pub struct Notifier {
    raised: Option<Instant>,
}

impl Notifier {
    pub fn tick(&mut self, value: f32, limit: u32, now: Instant) -> bool {
        let limit = limit as f32;
        if value < limit - 5.0 {
            self.raised = None;
        }
        let quiet = self.raised.is_some_and(|t| now.duration_since(t) < Duration::from_secs(900));
        if value < limit || quiet {
            return false;
        }
        self.raised = Some(now);
        true
    }
}

/// PID of the window the user is working in.
pub fn foreground_pid() -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &mut pid) };
    pid
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watchdog_waits_then_cools_down() {
        let c = Config { enabled: true, ram: 80, commit: 90, cooldown_minutes: 1, ..Default::default() };
        let s = |used: u64| SystemStats { total: 100, available: 100 - used, commit: 10, commit_limit: 100, ..Default::default() };
        let (mut w, t0) = (Watchdog::default(), Instant::now());
        let at = |x: u64| t0 + Duration::from_secs(x);
        assert!(!w.tick(&c, &s(85), at(0)), "one spike is not enough");
        assert!(!w.tick(&c, &s(50), at(2)));
        assert!(!w.tick(&c, &s(85), at(4)));
        assert!(w.tick(&c, &s(85), at(6)));
        assert!(!w.tick(&c, &s(95), at(8)) && !w.tick(&c, &s(95), at(10)));
        assert_eq!(w.status(&c, at(16)), Status::Cooldown(50));
        assert!(w.tick(&c, &s(95), at(70)));
        assert_eq!(w.status(&Config::default(), at(70)), Status::Off);
    }

    #[test]
    fn notifier_does_not_repeat() {
        let (mut n, t) = (Notifier::default(), Instant::now());
        assert!(n.tick(91.0, 90, t) && !n.tick(95.0, 90, t) && !n.tick(88.0, 90, t) && !n.tick(91.0, 90, t));
        assert!(!n.tick(80.0, 90, t) && n.tick(91.0, 90, t));
        assert_eq!(names("Code.exe, idea64 ,,"), ["code", "idea64"]);
    }
}
