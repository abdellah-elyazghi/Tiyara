//! Memory leak watcher: a straight line fitted through the last minutes of each
//! program. A steady upward slope is a leak; a jump or a wave is not.

use crate::metrics::Group;
use std::collections::{HashMap, VecDeque};

/// Seconds between two readings.
pub const STEP: u64 = 10;
const MIN_POINTS: usize = 12;
const MB: f64 = 1024.0 * 1024.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Verdict {
    Leaking,
    Watch,
    Ok,
    Warming,
}

#[derive(Clone, Debug)]
pub struct Row {
    pub key: String,
    pub name: String,
    pub verdict: Verdict,
    /// MB per minute.
    pub slope: f64,
    /// MB gained over the window.
    pub delta: f64,
    /// 1 = perfectly steady.
    pub r2: f64,
    pub on_commit: bool,
    pub ram: u64,
    pub commit: u64,
    pub minutes: f64,
}

#[derive(Clone, Copy)]
struct Point {
    minute: f64,
    ram: f32,
    commit: f32,
}

#[derive(Default)]
pub struct Watcher {
    history: HashMap<String, VecDeque<Point>>,
}

impl Watcher {
    pub fn reset(&mut self) {
        self.history.clear();
    }

    pub fn update(&mut self, minute: f64, groups: &[Group], window: u32, threshold: f64) -> Vec<Row> {
        self.history.retain(|k, _| groups.iter().any(|g| g.key == *k));
        let mut rows: Vec<Row> = groups
            .iter()
            .map(|g| {
                let h = self.history.entry(g.key.clone()).or_default();
                h.push_back(Point { minute, ram: (g.ws as f64 / MB) as f32, commit: (g.commit as f64 / MB) as f32 });
                while h.front().is_some_and(|p| minute - p.minute > f64::from(window)) {
                    h.pop_front();
                }
                judge(g, h, threshold)
            })
            .collect();
        rows.sort_by(|a, b| a.verdict.cmp(&b.verdict).then(b.slope.total_cmp(&a.slope)));
        rows
    }
}

fn judge(g: &Group, h: &VecDeque<Point>, threshold: f64) -> Row {
    let commit = fit(h.iter().map(|p| (p.minute, f64::from(p.commit))));
    let ram = fit(h.iter().map(|p| (p.minute, f64::from(p.ram))));
    // Commit is the honest signal: RAM also moves when Windows trims a program.
    let on_commit = commit.0 >= ram.0 || (commit.0 > 0.0 && commit.1 >= 0.5);
    let (slope, r2) = if on_commit { commit } else { ram };
    let value = |p: &Point| f64::from(if on_commit { p.commit } else { p.ram });
    let (first, last) = (h.front().map_or(0.0, value), h.back().map_or(0.0, value));
    let delta = last - first;
    let verdict = if h.len() < MIN_POINTS {
        Verdict::Warming
    } else if slope >= threshold && r2 >= 0.75 && delta >= threshold {
        Verdict::Leaking
    } else if slope >= threshold / 3.0 && r2 >= 0.5 && delta > 0.0 {
        Verdict::Watch
    } else {
        Verdict::Ok
    };
    Row {
        key: g.key.clone(),
        name: g.name.clone(),
        verdict,
        slope,
        delta,
        r2,
        on_commit,
        ram: g.ws,
        commit: g.commit,
        minutes: h.back().map_or(0.0, |p| p.minute) - h.front().map_or(0.0, |p| p.minute),
    }
}

/// Least squares on centred values, which stays accurate for large numbers.
/// Returns (slope, R²).
fn fit(points: impl Iterator<Item = (f64, f64)> + Clone) -> (f64, f64) {
    let n = points.clone().count() as f64;
    if n < 2.0 {
        return (0.0, 0.0);
    }
    let (sx, sy) = points.clone().fold((0.0, 0.0), |s, p| (s.0 + p.0, s.1 + p.1));
    let (mx, my) = (sx / n, sy / n);
    let (mut xx, mut xy, mut yy) = (0.0, 0.0, 0.0);
    for (x, y) in points {
        let (dx, dy) = (x - mx, y - my);
        xx += dx * dx;
        xy += dx * dy;
        yy += dy * dy;
    }
    if xx <= f64::EPSILON || yy <= f64::EPSILON {
        return (0.0, 0.0);
    }
    (xy / xx, xy * xy / (xx * yy))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(size: impl Fn(usize) -> f64, points: usize) -> Row {
        let mut w = Watcher::default();
        let mut last = Vec::new();
        for i in 0..points {
            let bytes = (size(i) * MB) as u64;
            let g = Group { key: "x".into(), name: "x".into(), ws: 50 << 20, commit: bytes, ..Default::default() };
            last = w.update(1000.0 + i as f64 / 6.0, &[g], 10, 10.0);
        }
        last.remove(0)
    }

    #[test]
    fn verdicts() {
        let leak = run(|i| 3000.0 + 5.0 * i as f64, 60); // 30 MB/min
        assert_eq!(leak.verdict, Verdict::Leaking);
        assert!((leak.slope - 30.0).abs() < 0.1 && leak.r2 > 0.99);
        assert_eq!(run(|i| 500.0 + i as f64, 60).verdict, Verdict::Watch); // 6 MB/min
        assert_eq!(run(|i| 500.0 + 80.0 * (i % 2) as f64, 60).verdict, Verdict::Ok);
        assert_eq!(run(|_| 500.0, 60).verdict, Verdict::Ok);
        assert_eq!(run(|i| 9.0 * i as f64, 5).verdict, Verdict::Warming);
    }

    #[test]
    fn window_slides() {
        assert!(run(|_| 1.0, 200).minutes <= 10.0);
    }
}
