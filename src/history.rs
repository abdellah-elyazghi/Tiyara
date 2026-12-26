//! One reading a minute, kept for 7 days in a small text file.

use crate::config;
use crate::metrics::Group;
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::SystemTime;
use windows_sys::Win32::System::SystemInformation::{GetLocalTime, GetSystemTime};

pub const DAYS: usize = 7;
const DAY: i64 = 1440;
/// From this RAM level on, a minute counts as saturated.
pub const SATURATED: u8 = 85;

#[derive(Clone, Debug, PartialEq)]
pub struct Sample {
    /// Minutes since 1970, UTC.
    pub minute: i64,
    pub ram: u8,
    pub commit: u8,
    pub cpu: u8,
    /// The three largest programs, in MB.
    pub top: Vec<(Arc<str>, u32)>,
}

/// A stretch of time with the RAM nearly full.
#[derive(Clone, Debug, PartialEq)]
pub struct Peak {
    pub start: i64,
    pub end: i64,
    pub max: u8,
    pub culprit: Arc<str>,
    pub mb: u32,
}

pub fn now() -> i64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64 / 60)
}

/// Minutes to add to UTC to get local time.
pub fn offset() -> i64 {
    let (l, u) = unsafe {
        let (mut l, mut u) = (std::mem::zeroed(), std::mem::zeroed());
        GetLocalTime(&mut l);
        GetSystemTime(&mut u);
        (l, u)
    };
    let days = (i64::from(l.wDayOfWeek) - i64::from(u.wDayOfWeek) + 10) % 7 - 3;
    let minutes = |t: &windows_sys::Win32::Foundation::SYSTEMTIME| i64::from(t.wHour) * 60 + i64::from(t.wMinute);
    // Rounded to a quarter: the two clocks may straddle a minute.
    ((days * DAY + minutes(&l) - minutes(&u)) as f64 / 15.0).round() as i64 * 15
}

#[derive(Default)]
pub struct History {
    samples: Vec<Sample>,
    names: HashMap<String, Arc<str>>,
    /// Readings of the current minute: count, then sums.
    pending: (i64, u32, [f32; 3]),
}

fn file() -> PathBuf {
    config::dir().join("history.csv")
}

impl History {
    pub fn load() -> Self {
        let mut h = Self::default();
        let limit = now() - DAYS as i64 * DAY;
        let text = std::fs::read_to_string(file()).unwrap_or_default();
        let total = text.lines().count();
        for line in text.lines() {
            if let Some(s) = h.parse(line).filter(|s| s.minute >= limit && s.minute <= now()) {
                h.samples.push(s);
            }
        }
        h.samples.sort_by_key(|s| s.minute);
        if total > h.samples.len() + DAY as usize {
            let text: String = h.samples.iter().map(line).collect();
            let _ = std::fs::write(file(), text);
        }
        h
    }

    fn name(&mut self, n: &str) -> Arc<str> {
        self.names.entry(n.to_owned()).or_insert_with(|| n.into()).clone()
    }

    fn parse(&mut self, line: &str) -> Option<Sample> {
        let mut p = line.split(';');
        let minute = p.next()?.parse().ok()?;
        let mut level = || p.next()?.parse::<u8>().ok().map(|v| v.min(100));
        let (ram, commit, cpu) = (level()?, level()?, level()?);
        let top = p
            .filter_map(|x| {
                let (n, mb) = x.rsplit_once(':')?;
                Some((self.name(n), mb.parse().ok()?))
            })
            .collect();
        Some(Sample { minute, ram, commit, cpu, top })
    }

    /// Adds a reading; writes one line when the minute changes. True if it did.
    pub fn add(&mut self, minute: i64, levels: [f32; 3], groups: &[Group]) -> bool {
        let (at, n, sums) = &mut self.pending;
        if *n == 0 {
            *at = minute;
        }
        *n += 1;
        for (s, l) in sums.iter_mut().zip(levels) {
            *s += l;
        }
        if minute == *at {
            return false;
        }
        let mean = sums.map(|s| (s / *n as f32).round().clamp(0.0, 100.0) as u8);
        let at = *at;
        self.pending = (minute, 0, [0.0; 3]);
        let mut top: Vec<&Group> = groups.iter().collect();
        top.sort_by_key(|g| std::cmp::Reverse(g.ws.max(g.commit)));
        let top = top
            .iter()
            .take(3)
            .map(|g| {
                let clean: String = g.name.chars().filter(|c| !";:\r\n".contains(*c)).collect();
                (self.name(&clean), (g.ws.max(g.commit) >> 20) as u32)
            })
            .collect();
        let s = Sample { minute: at, ram: mean[0], commit: mean[1], cpu: mean[2], top };
        let _ = std::fs::OpenOptions::new().create(true).append(true).open(file()).and_then(|mut f| f.write_all(line(&s).as_bytes()));
        self.push(s);
        true
    }

    fn push(&mut self, s: Sample) {
        let limit = s.minute - DAYS as i64 * DAY;
        let old = self.samples.partition_point(|x| x.minute < limit);
        self.samples.drain(..old);
        self.samples.push(s);
    }

    pub fn summary(&self) -> Summary {
        let (now, offset) = (now(), offset());
        Summary {
            day: buckets(&self.samples, now - DAY, now, 144),
            week: buckets(&self.samples, now - DAYS as i64 * DAY, now, 168),
            heat: heat(&self.samples, now, offset),
            peaks: peaks(&self.samples),
            culprits: culprits(&self.samples),
            minutes: self.samples.len(),
            saturated: self.samples.iter().filter(|s| s.ram >= SATURATED).count(),
            offset,
            now,
        }
    }
}

fn line(s: &Sample) -> String {
    let mut o = format!("{};{};{};{}", s.minute, s.ram, s.commit, s.cpu);
    for (n, mb) in &s.top {
        let _ = write!(o, ";{n}:{mb}");
    }
    o.push('\n');
    o
}

/// Everything the History page shows, prepared off the interface thread.
#[derive(Default)]
pub struct Summary {
    /// (RAM, commit) averages; `None` while the PC or Tiyara was off.
    pub day: Vec<Option<[f32; 2]>>,
    pub week: Vec<Option<[f32; 2]>>,
    /// Mean RAM by day (oldest first) and hour, local time.
    pub heat: Vec<[Option<f32>; 24]>,
    pub peaks: Vec<Peak>,
    /// Name, saturated minutes among the top 3, mean MB.
    pub culprits: Vec<(Arc<str>, usize, u32)>,
    pub minutes: usize,
    pub saturated: usize,
    pub offset: i64,
    pub now: i64,
}

fn buckets(samples: &[Sample], from: i64, to: i64, n: usize) -> Vec<Option<[f32; 2]>> {
    let mut sums = vec![(0u32, [0.0f32; 2]); n];
    for s in samples.iter().filter(|s| s.minute >= from && s.minute < to) {
        let b = &mut sums[((s.minute - from) * n as i64 / (to - from)) as usize];
        b.0 += 1;
        b.1[0] += f32::from(s.ram);
        b.1[1] += f32::from(s.commit);
    }
    sums.into_iter().map(|(c, v)| (c > 0).then(|| v.map(|x| x / c as f32))).collect()
}

fn heat(samples: &[Sample], now: i64, offset: i64) -> Vec<[Option<f32>; 24]> {
    let today = (now + offset).div_euclid(DAY);
    let mut sums = vec![[(0u32, 0.0f32); 24]; DAYS];
    for s in samples {
        let local = s.minute + offset;
        let day = DAYS as i64 - 1 - (today - local.div_euclid(DAY));
        if (0..DAYS as i64).contains(&day) {
            let cell = &mut sums[day as usize][(local.rem_euclid(DAY) / 60) as usize];
            cell.0 += 1;
            cell.1 += f32::from(s.ram);
        }
    }
    sums.into_iter().map(|d| d.map(|(n, v)| (n > 0).then(|| v / n as f32))).collect()
}

/// Saturated periods of at least 3 minutes, latest first. Short dips are ignored.
fn peaks(samples: &[Sample]) -> Vec<Peak> {
    let mut out = Vec::new();
    let mut run: Vec<&Sample> = Vec::new();
    let mut close = |run: &mut Vec<&Sample>| {
        if let (Some(a), Some(b), true) = (run.first(), run.last(), run.len() >= 3) {
            let mut sums: BTreeMap<&Arc<str>, (u32, u64)> = BTreeMap::new();
            for (n, mb) in run.iter().flat_map(|s| &s.top) {
                let e = sums.entry(n).or_default();
                e.0 += 1;
                e.1 += u64::from(*mb);
            }
            if let Some((name, (n, mb))) = sums.into_iter().max_by_key(|x| x.1 .1) {
                out.push(Peak {
                    start: a.minute,
                    end: b.minute,
                    max: run.iter().map(|s| s.ram).max().unwrap_or(0),
                    culprit: name.clone(),
                    mb: (mb / u64::from(n)) as u32,
                });
            }
        }
        run.clear();
    };
    for s in samples.iter().filter(|s| s.ram >= SATURATED) {
        if run.last().is_some_and(|l| s.minute - l.minute > 5) {
            close(&mut run);
        }
        run.push(s);
    }
    close(&mut run);
    out.reverse();
    out.truncate(30);
    out
}

fn culprits(samples: &[Sample]) -> Vec<(Arc<str>, usize, u32)> {
    let mut sums: BTreeMap<Arc<str>, (usize, u64)> = BTreeMap::new();
    for (n, mb) in samples.iter().filter(|s| s.ram >= SATURATED).flat_map(|s| &s.top) {
        let e = sums.entry(n.clone()).or_default();
        e.0 += 1;
        e.1 += u64::from(*mb);
    }
    let mut out: Vec<_> = sums.into_iter().map(|(n, (c, mb))| (n, c, (mb / c as u64) as u32)).collect();
    out.sort_by_key(|x| std::cmp::Reverse(x.1 as u64 * u64::from(x.2)));
    out.truncate(6);
    out
}

/// "Sat 26, 19:55" pieces: weekday (0 = Monday), day, month, hour, minute.
pub fn local(minute: i64, offset: i64) -> (usize, u32, u32, i64, i64) {
    let t = minute + offset;
    let days = t.div_euclid(DAY);
    // Civil date from a day count (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let _ = era;
    ((days + 3).rem_euclid(7) as usize, day, month, t.rem_euclid(DAY) / 60, t.rem_euclid(DAY) % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(minute: i64, ram: u8, name: &str, mb: u32) -> Sample {
        Sample { minute, ram, commit: 50, cpu: 5, top: vec![(name.into(), mb)] }
    }

    #[test]
    fn text_round_trip() {
        let mut h = History::default();
        let x = s(29_700_000, 91, "Code.exe", 2100);
        assert_eq!(h.parse(line(&x).trim_end()), Some(x));
        assert_eq!(h.parse("garbage"), None);
        assert_eq!(h.parse("5;300;1;1"), None);
    }

    #[test]
    fn dates() {
        // 2026-12-26 19:55 UTC is a Saturday.
        let m = 1_798_314_900 / 60;
        assert_eq!(local(m, 0), (5, 26, 12, 19, 55));
        assert_eq!(local(m, 300), (6, 27, 12, 0, 55));
        assert_eq!(local(0, 0), (3, 1, 1, 0, 0));
        assert!(offset().abs() <= 14 * 60);
    }

    #[test]
    fn finds_peaks_and_culprits() {
        let mut l: Vec<Sample> = (0..10).map(|i| s(1000 + i, 90, "oracle.exe", 3600)).collect();
        l.push(s(1010, 40, "Code.exe", 900));
        l.extend((0..3).map(|i| s(1012 + i, 95, "Code.exe", 900)));
        l.extend((0..2).map(|i| s(2000 + i, 99, "x", 1))); // too short
        let p = peaks(&l);
        assert_eq!(p.len(), 1);
        assert_eq!((p[0].start, p[0].end, p[0].max, &*p[0].culprit, p[0].mb), (1000, 1014, 95, "oracle.exe", 3600));
        assert_eq!(&*culprits(&l)[0].0, "oracle.exe");
        let b = buckets(&l, 1000, 1020, 2);
        assert_eq!(b[0].unwrap()[0], 90.0);
        let h = heat(&l, 1015, 0);
        assert!(h[DAYS - 1][16].is_some() && h[0][3].is_none());
    }

    #[test]
    fn one_line_a_minute() {
        let mut h = History::default();
        std::fs::create_dir_all(config::dir()).unwrap();
        assert!(!h.add(10, [80.0, 50.0, 1.0], &[]) && !h.add(10, [90.0, 50.0, 1.0], &[]));
        assert!(h.add(11, [91.0, 50.0, 1.0], &[]));
        assert_eq!((h.samples.len(), h.samples[0].minute, h.samples[0].ram), (1, 10, 87));
        let _ = std::fs::remove_file(file());
    }
}
