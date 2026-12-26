//! Plain-text report written to the Desktop.

use crate::catalog;
use crate::health::percent;
use crate::metrics::{self, format_bytes as f};
use crate::services::State;
use crate::startup::Entry;
use crate::win;
use crate::worker::{LogLine, Snapshot};
use std::fmt::Write;
use sysinfo::System;

pub fn write(s: &Snapshot, startup: &[Entry]) -> Result<String, String> {
    let path = win::desktop_dir().join("tiyara_rapport.txt");
    let text = text(s, startup).replace('\n', "\r\n");
    // The BOM lets every version of Notepad recognise UTF-8.
    std::fs::write(&path, format!("\u{feff}{text}")).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(crate::tf!("Enregistré : {}", "Saved to {}", path.display()))
}

/// Session log as CSV, opened directly by Excel.
pub fn write_log(lines: &[LogLine]) -> Result<String, String> {
    let path = win::desktop_dir().join("tiyara_journal.csv");
    let cell = |s: &str| {
        // A leading = + - @ would be run as a formula.
        let guard = if s.starts_with(['=', '+', '-', '@']) { "'" } else { "" };
        format!("\"{guard}{}\"", s.replace('"', "\"\""))
    };
    let mut o = String::from("\u{feff}Time;Topic;Target;Result;Message;ReclaimedBytes\r\n");
    for l in lines {
        let result = if l.ok { "OK" } else { "ERROR" };
        let _ = write!(o, "{};{};{};{result};{};{}\r\n", l.time, cell(l.topic.label()), cell(&l.target), cell(&l.text), l.reclaimed);
    }
    std::fs::write(&path, o).map_err(|e| e.to_string())?;
    Ok(crate::tf!("Enregistré : {}", "Saved to {}", path.display()))
}

pub fn uptime(secs: u64) -> String {
    crate::tf!("{} j {:02} h {:02} min", "{}d {:02}h {:02}m", secs / 86400, secs / 3600 % 24, secs / 60 % 60)
}

fn section(o: &mut String, title: &str) {
    let _ = write!(o, "\n{title}\n{}\n", "-".repeat(title.len()));
}

fn text(s: &Snapshot, startup: &[Entry]) -> String {
    let mut o = String::new();
    let (t, m) = (metrics::local_time(), &s.stats);
    let _ = writeln!(o, "TIYARA REPORT  {:04}-{:02}-{:02} {}", t.wYear, t.wMonth, t.wDay, metrics::clock());
    let _ = writeln!(o, "{}", System::long_os_version().unwrap_or_else(|| "Windows".into()));

    section(&mut o, "MEMORY");
    let _ = writeln!(
        o,
        "Physical RAM   {} used of {} ({:.0}%), {} available",
        f(m.used()),
        f(m.total),
        percent(m.used(), m.total),
        f(m.available)
    );
    let _ = writeln!(
        o,
        "Commit Charge  {} of {} ({:.0}%), peak {}",
        f(m.commit),
        f(m.commit_limit),
        percent(m.commit, m.commit_limit),
        f(m.commit_peak)
    );
    let _ = writeln!(o, "Pagefile       {} used of {}, peak {}", f(m.pagefile_used), f(m.pagefile_total), f(m.pagefile_peak));
    let _ = writeln!(o, "Kernel pools   nonpaged {}, paged {}, system cache {}", f(m.nonpaged), f(m.paged), f(m.cache));
    let _ = writeln!(
        o,
        "Activity       CPU {:.0}%, {} processes, {} threads, {} handles, up {}",
        m.cpu,
        m.processes,
        m.threads,
        m.handles,
        uptime(m.uptime.as_secs())
    );

    section(&mut o, "ALERTS");
    if s.insights.is_empty() {
        let _ = writeln!(o, "None.");
    }
    for a in &s.insights {
        let _ = writeln!(o, "[{:?}] {}\n    {}", a.severity, a.title, a.detail);
    }

    section(&mut o, "TOP 25 PROGRAMS BY PRIVATE COMMIT");
    let _ = writeln!(o, "{:<34}{:>6}{:>12}{:>12}{:>8}{:>10}", "Name", "Count", "RAM", "Commit", "CPU %", "Handles");
    let mut groups: Vec<_> = s.groups.iter().collect();
    groups.sort_by_key(|g| std::cmp::Reverse(g.commit));
    for g in groups.iter().take(25) {
        let _ = writeln!(o, "{:<34}{:>6}{:>12}{:>12}{:>8.1}{:>10}", g.name, g.count, f(g.ws), f(g.commit), g.cpu, g.handles);
    }

    section(&mut o, "DATABASE & DEV SERVICES");
    for x in s.services.iter().filter(|x| x.group.is_some()) {
        let memory = if x.state == State::Stopped { String::new() } else { format!("RAM {}, commit {}", f(x.ws), f(x.commit)) };
        let _ = writeln!(o, "{:<38}{:<13}{:<10}{memory}", x.name, x.state.label(), x.mode.label());
    }

    section(&mut o, "TRACKED APPS");
    for app in catalog::apps() {
        let g = s.app_usage(app);
        let status = if g.count == 0 { "OFF".into() } else { format!("ON ({})  RAM {}, commit {}", g.count, f(g.ws), f(g.commit)) };
        let _ = writeln!(o, "{:<26}{status}", app.label);
    }

    section(&mut o, "STARTUP ITEMS");
    for e in startup {
        let state = if e.missing {
            "BACKUP"
        } else if e.enabled {
            "ON"
        } else {
            "OFF"
        };
        let _ = writeln!(o, "{state:<8}{:<20}{}\n        {}", e.source.label(), e.title(), e.command);
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_has_every_section() {
        let t = text(&Snapshot::default(), &[]);
        for s in ["MEMORY", "ALERTS", "TOP 25", "DATABASE", "TRACKED APPS", "STARTUP ITEMS"] {
            assert!(t.contains(s));
        }
        assert_eq!(uptime(90_061), "1 j 01 h 01 min");
    }
}
