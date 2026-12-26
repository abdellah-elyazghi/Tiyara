//! Diagnostics: turns the figures into short advice with a button.

use crate::catalog::{self, Category, Kind};
use crate::crashes::Crash;
use crate::i18n::t;
use crate::leak;
use crate::metrics::{format_bytes, Group, Process, SystemStats};
use crate::security::{Risk, Scan};
use crate::services::{Service, State};
use crate::tf;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

const MB: u64 = 1 << 20;
const GB: u64 = 1 << 30;
const WINDOW: Duration = Duration::from_secs(600);
const STEP: Duration = Duration::from_secs(30);
/// Growth is only judged against a reading at least this old.
const MIN_AGE: Duration = Duration::from_secs(120);
pub const GIT_LIMIT: u64 = 150 * MB;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Critical,
    Warning,
    Info,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Fix {
    Inspect(String),
    Trim(String),
    StopDatabase(String),
    CloseApp(String),
    OpenSecurity,
    OpenCrashes,
    OpenLeaks,
    OpenWsl,
}

#[derive(Clone, Debug)]
pub struct Insight {
    pub severity: Severity,
    pub title: String,
    pub detail: String,
    pub fixes: Vec<Fix>,
}

pub struct Inputs<'a> {
    pub stats: &'a SystemStats,
    pub processes: &'a [Process],
    pub groups: &'a [Group],
    pub services: &'a [Service],
    pub leaks: &'a [leak::Row],
    pub crashes: &'a [Crash],
    pub scan: Option<&'a Scan>,
    pub home_git: bool,
}

/// Remembers the kernel pools, to notice a sudden growth.
#[derive(Default)]
pub struct Tracker {
    pools: VecDeque<(Instant, u64, u64)>,
}

impl Tracker {
    pub fn update(&mut self, now: Instant, x: &Inputs) -> Vec<Insight> {
        let s = x.stats;
        while self.pools.front().is_some_and(|r| now.duration_since(r.0) > WINDOW) {
            self.pools.pop_front();
        }
        let mut out = Vec::new();
        let mut add = |severity, title: String, detail: String, fixes: Vec<Fix>| {
            out.push(Insight { severity, title, detail, fixes });
        };

        let commit = percent(s.commit, s.commit_limit);
        if commit >= 90.0 {
            add(
                Severity::Critical,
                tf!("Commit à {commit:.0} % de sa limite", "Commit at {commit:.0}% of its limit"),
                t("À 100 %, Windows refuse la mémoire et des programmes plantent.", "At 100% Windows refuses memory and programs crash.")
                    .into(),
                vec![],
            );
        }
        if let Some((_, nonpaged, paged)) = self.pools.front().filter(|r| now.duration_since(r.0) >= MIN_AGE) {
            for (name, before, after, limit) in
                [("Nonpaged Pool", *nonpaged, s.nonpaged, 200 * MB), ("Paged Pool", *paged, s.paged, 300 * MB)]
            {
                if after.saturating_sub(before) > limit {
                    let grown = format_bytes(after - before);
                    add(
                        Severity::Critical,
                        tf!("{name} : +{grown} en moins de 10 min", "{name}: +{grown} in under 10 min"),
                        t("Fuite probable d'un pilote (réseau, VPN, antivirus).", "Probable driver leak (network, VPN, antivirus).").into(),
                        vec![],
                    );
                }
            }
        }
        if s.nonpaged > GB || s.paged > 2 * GB {
            let (a, b) = (format_bytes(s.nonpaged), format_bytes(s.paged));
            add(
                Severity::Warning,
                tf!("Mémoire noyau élevée : {a} + {b}", "High kernel memory: {a} + {b}"),
                t(
                    "Souvent un pilote. Si elle monte jusqu'au redémarrage, c'est une fuite.",
                    "Usually a driver. If it climbs until reboot, it is a leak.",
                )
                .into(),
                vec![],
            );
        }
        if let Some(scan) = x.scan {
            let high = scan.findings.iter().filter(|f| f.risk() == Risk::High).count();
            if high > 0 {
                add(
                    Severity::Critical,
                    tf!("{high} élément(s) à risque élevé", "{high} high-risk item(s)"),
                    t("Trouvés par l'inspecteur de sécurité.", "Found by the Security Inspector.").into(),
                    vec![Fix::OpenSecurity],
                );
            }
        }
        for c in x.crashes.iter().filter(|c| c.looping()).take(3) {
            let (name, n) = (&c.name, c.count);
            add(
                Severity::Critical,
                tf!("{name} plante en boucle ({n} fois)", "{name} keeps crashing ({n} times)"),
                c.detail.clone(),
                vec![Fix::OpenCrashes],
            );
        }
        for l in x.leaks.iter().filter(|l| l.verdict == leak::Verdict::Leaking).take(3) {
            let (name, slope) = (&l.name, l.slope);
            add(
                Severity::Critical,
                tf!("{name} : fuite probable, +{slope:.0} Mo/min", "{name}: probable leak, +{slope:.0} MB/min"),
                tf!(
                    "{} gagnés en {:.0} min, de façon régulière.",
                    "{} gained in {:.0} min, steadily.",
                    format_bytes((l.delta.max(0.0) * MB as f64) as u64),
                    l.minutes
                ),
                vec![Fix::OpenLeaks, Fix::Inspect(l.key.clone())],
            );
        }
        for p in x.processes.iter().filter(|p| p.key == "git" && p.commit.max(p.ws) > GIT_LIMIT).take(2) {
            add(
                Severity::Warning,
                format!("git.exe (PID {}) : {}", p.pid, format_bytes(p.commit.max(p.ws))),
                t(
                    "Analyse d'un dossier avec trop de fichiers non suivis. Complète le .gitignore.",
                    "Scan of a folder with too many untracked files. Complete its .gitignore.",
                )
                .into(),
                vec![Fix::Inspect(p.key.clone())],
            );
        }
        for g in catalog::SERVICE_GROUPS.iter().filter(|g| g.kind == Kind::Database) {
            let bytes: u64 =
                x.services.iter().filter(|s| s.state == State::Running && s.group.is_some_and(|q| q.key == g.key)).map(|s| s.commit).sum();
            if bytes > 500 * MB {
                let (name, size) = (g.label, format_bytes(bytes));
                add(
                    Severity::Warning,
                    tf!("{name} réserve {size}", "{name} holds {size}"),
                    t("Arrête la base si tu ne t'en sers pas maintenant.", "Stop the database if you do not need it now.").into(),
                    vec![Fix::StopDatabase(g.key.into())],
                );
            }
        }
        if let Some(g) = x.groups.iter().find(|g| g.key.starts_with("vmmem") && g.ws.max(g.commit) > GB) {
            let size = format_bytes(g.ws.max(g.commit));
            add(
                Severity::Warning,
                tf!("WSL2 / Docker occupe {size}", "WSL2 / Docker uses {size}"),
                t(
                    "Cette mémoire n'est rendue qu'à l'arrêt de WSL, ou avec une limite.",
                    "It only comes back when WSL shuts down, or with a cap.",
                )
                .into(),
                vec![Fix::OpenWsl],
            );
        }
        for (category, limit) in [(Category::Browser, 5 * GB / 2), (Category::Dev, 3 * GB)] {
            let members = || x.groups.iter().filter(|g| g.category == category && !g.key.starts_with("vmmem"));
            let total: u64 = members().map(|g| g.commit).sum();
            if let (true, Some(top)) = (total > limit, members().max_by_key(|g| g.commit)) {
                let (label, size, name) = (category.label(), format_bytes(total), &top.name);
                let mut fixes = vec![Fix::Inspect(top.key.clone())];
                if let Some(a) = catalog::apps().iter().find(|a| a.names.contains(&top.key.as_str())) {
                    fixes.push(Fix::CloseApp(a.key.into()));
                }
                fixes.push(Fix::Trim(top.key.clone()));
                add(
                    Severity::Warning,
                    format!("{label} : {size}"),
                    tf!("Le plus lourd est {name}, avec {} processus.", "The heaviest is {name}, with {} processes.", top.count),
                    fixes,
                );
            }
        }
        for g in x.groups.iter().filter(|g| g.handles > 80_000 && g.key != "system" && g.key != "svchost") {
            let (name, n) = (&g.name, g.handles);
            add(
                Severity::Warning,
                tf!("{name} garde {n} handles ouverts", "{name} holds {n} open handles"),
                t("Fuite de ressources probable : redémarre ce programme.", "Probable resource leak: restart this program.").into(),
                vec![Fix::Inspect(g.key.clone())],
            );
        }
        let engines: Vec<&str> = x.groups.iter().filter_map(|g| catalog::antivirus(&g.key)).collect();
        if engines.len() > 1 {
            add(
                Severity::Info,
                tf!("{} antivirus actifs", "{} antivirus engines running", engines.len()),
                tf!("{} : un seul en temps réel suffit.", "{}: one real-time engine is enough.", engines.join(" + ")),
                vec![],
            );
        }
        if x.home_git {
            add(
                Severity::Info,
                t("Un dépôt Git couvre tout ton dossier personnel", "A Git repository covers your whole user folder").into(),
                t(
                    "VS Code y analyse des milliers de fichiers. Supprime %USERPROFILE%\\.git si tu ne l'as pas voulu.",
                    "VS Code scans thousands of files there. Delete %USERPROFILE%\\.git if it is a mistake.",
                )
                .into(),
                vec![],
            );
        }

        if self.pools.back().is_none_or(|r| now.duration_since(r.0) >= STEP) {
            self.pools.push_back((now, s.nonpaged, s.paged));
        }
        out.sort_by_key(|a| a.severity);
        out
    }
}

pub fn percent(part: u64, whole: u64) -> f32 {
    if whole == 0 {
        0.0
    } else {
        (part as f64 * 100.0 / whole as f64) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stats(nonpaged: u64) -> SystemStats {
        SystemStats { total: 16 * GB, available: 8 * GB, commit: 8 * GB, commit_limit: 32 * GB, nonpaged, ..Default::default() }
    }

    fn inputs<'a>(s: &'a SystemStats, p: &'a [Process], g: &'a [Group]) -> Inputs<'a> {
        Inputs { stats: s, processes: p, groups: g, services: &[], leaks: &[], crashes: &[], scan: None, home_git: false }
    }

    #[test]
    fn pool_growth() {
        let (mut t, start) = (Tracker::default(), Instant::now());
        assert!(t.update(start, &inputs(&stats(300 * MB), &[], &[])).is_empty());
        assert!(t.update(start + Duration::from_secs(60), &inputs(&stats(600 * MB), &[], &[])).is_empty(), "too early");
        let a = t.update(start + Duration::from_secs(180), &inputs(&stats(600 * MB), &[], &[]));
        assert_eq!(a.len(), 1);
        assert!(a[0].title.contains("+300"));
    }

    #[test]
    fn advice_is_sorted_and_actionable() {
        let mut s = stats(0);
        s.commit = 30 * GB;
        let git = Process { pid: 7, key: "git".into(), commit: 151 * MB, ..Default::default() };
        let g = |key: &str, category, commit| Group { key: key.into(), name: key.into(), count: 9, commit, category, ..Default::default() };
        let groups = [g("firefox", Category::Browser, 3 * GB), g("msmpeng", Category::System, MB), g("mbamservice", Category::System, MB)];
        let a = Tracker::default().update(Instant::now(), &inputs(&s, &[git], &groups));
        assert_eq!(
            a.iter().map(|x| x.severity).collect::<Vec<_>>(),
            [Severity::Critical, Severity::Warning, Severity::Warning, Severity::Info]
        );
        assert!(a[2].fixes.contains(&Fix::CloseApp("firefox".into())));
    }
}
