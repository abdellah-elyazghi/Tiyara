//! Background work. One thread samples the system; every action runs on its own
//! thread. The interface only ever reads the latest results.

use crate::apps::{self, Outcome};
use crate::automation::{self, Notifier, Watchdog};
use crate::catalog::{self, Category, Kind, TrackedApp};
use crate::cleaner;
use crate::config::{self, Profile, SavedApps, Settings, Toggle, TrayMetric};
use crate::crashes::{self, Crash};
use crate::health::{self, Inputs, Insight, Tracker};
use crate::history::{self, History, Summary};
use crate::i18n::t;
use crate::install;
use crate::metrics::{self, format_bytes, Group, Process, Sampler, SystemStats};
use crate::pchealth;
use crate::ports::{self, Socket};
use crate::security::{self, Scan};
use crate::services::{self, Service, StartMode, State};
use crate::startup::{self, Entry};
use crate::{fileinfo, leak, memory, report, tray, win};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const PERIOD: Duration = Duration::from_secs(2);
/// Start modes rarely change: re-read them every N samples, or after an action.
const MODES_EVERY: u32 = 15;
/// Two minutes of history.
pub const HISTORY: usize = 60;
const LOG_SIZE: usize = 1000;

pub type Id = (u32, i64);

#[derive(Default)]
pub struct Snapshot {
    pub ready: bool,
    pub stats: SystemStats,
    pub processes: Vec<Process>,
    pub groups: Vec<Group>,
    pub services: Vec<Service>,
    pub insights: Vec<Insight>,
}

impl Snapshot {
    pub fn app_usage(&self, app: &TrackedApp) -> Group {
        let mut total = Group { key: app.key.into(), name: app.label.into(), ..Default::default() };
        for g in self.groups.iter().filter(|g| app.names.contains(&g.key.as_str())) {
            total.count += g.count;
            total.ws += g.ws;
            total.private_ws += g.private_ws;
            total.commit += g.commit;
            total.handles += g.handles;
            total.cpu += g.cpu;
        }
        total
    }

    pub fn database_commit(&self, group: &str) -> u64 {
        self.services.iter().filter(|s| s.group.is_some_and(|g| g.key == group)).map(|s| s.commit).sum()
    }

    /// Used RAM per category. The kernel, drivers and shared pages are what is
    /// left once every program has been counted.
    pub fn breakdown(&self) -> [(Category, u64); 6] {
        let mut sums: BTreeMap<Category, u64> = Category::ALL.iter().map(|c| (*c, 0)).collect();
        for g in &self.groups {
            // The WSL2 virtual machine reports its memory as shared.
            let bytes = if g.key.starts_with("vmmem") { g.ws } else { g.private_ws };
            *sums.entry(g.category).or_default() += bytes;
        }
        let counted: u64 = sums.values().sum();
        *sums.entry(Category::System).or_default() += self.stats.used().saturating_sub(counted);
        Category::ALL.map(|c| (c, sums[&c]))
    }
}

/// Percentages over the last two minutes.
#[derive(Clone, Copy, Default)]
pub struct Point {
    pub ram: f32,
    pub commit: f32,
    pub cpu: f32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Topic {
    Memory,
    Service,
    App,
    Process,
    Startup,
    Automation,
    Security,
    System,
}

impl Topic {
    pub const ALL: [Topic; 8] =
        [Topic::Memory, Topic::Service, Topic::App, Topic::Process, Topic::Startup, Topic::Automation, Topic::Security, Topic::System];

    pub fn label(self) -> &'static str {
        match self {
            Topic::Memory => t("Mémoire", "Memory"),
            Topic::Service => t("Services", "Services"),
            Topic::App => t("Applis", "Apps"),
            Topic::Process => t("Processus", "Processes"),
            Topic::Startup => t("Démarrage", "Startup"),
            Topic::Automation => t("Automatisation", "Automation"),
            Topic::Security => t("Sécurité", "Security"),
            Topic::System => t("Système", "System"),
        }
    }
}

#[derive(Clone)]
pub struct LogLine {
    pub time: String,
    pub ok: bool,
    pub topic: Topic,
    pub target: String,
    pub text: String,
    pub reclaimed: u64,
}

/// A bundle of changes: "Free Max RAM" and profiles are both plans.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Plan {
    pub title: String,
    pub stop_groups: BTreeSet<String>,
    pub start_groups: BTreeSet<String>,
    pub stop_keywords: Vec<String>,
    pub start_keywords: Vec<String>,
    pub stopped_to_manual: bool,
    pub close_apps: BTreeSet<String>,
    pub start_apps: BTreeSet<String>,
    pub close: Vec<String>,
    pub kill: Vec<String>,
    pub eco: Vec<String>,
    pub normal: Vec<String>,
    pub trim: bool,
    pub purge: bool,
}

impl Plan {
    pub fn from_profile(p: &Profile) -> Self {
        let pick = |m: &BTreeMap<String, Toggle>, t| m.iter().filter(|(_, v)| **v == t).map(|(k, _)| k.clone()).collect();
        let words = |s: &str| s.split(',').map(|w| w.trim().to_lowercase()).filter(|w| w.len() > 2).collect();
        Self {
            title: p.name.clone(),
            stop_groups: pick(&p.services, Toggle::Off),
            start_groups: pick(&p.services, Toggle::On),
            stop_keywords: words(&p.stop_keywords),
            start_keywords: words(&p.start_keywords),
            stopped_to_manual: p.stopped_to_manual,
            close_apps: pick(&p.apps, Toggle::Off),
            start_apps: pick(&p.apps, Toggle::On),
            close: automation::names(&p.close),
            kill: automation::names(&p.kill),
            eco: automation::names(&p.eco),
            normal: automation::names(&p.normal),
            trim: p.trim,
            purge: p.purge,
        }
    }

    pub fn databases(start: bool, to_manual: bool) -> Self {
        let all = config::DATABASES.iter().map(|k| (*k).to_owned()).collect();
        let (start_groups, stop_groups) = if start { (all, BTreeSet::new()) } else { (BTreeSet::new(), all) };
        let title = if start { t("Démarrer les bases", "Start databases") } else { t("Arrêter les bases", "Stop databases") };
        Self { title: title.into(), start_groups, stop_groups, stopped_to_manual: to_manual, ..Default::default() }
    }

    pub fn close_bloat() -> Self {
        Self {
            title: t("Fermer les applis inutiles", "Close idle bloat").into(),
            close_apps: catalog::BLOAT.iter().map(|k| (*k).to_owned()).collect(),
            ..Default::default()
        }
    }

    fn stops(&self, s: &Service) -> bool {
        s.group.is_some_and(|g| self.stop_groups.contains(g.key)) || matches(s, &self.stop_keywords)
    }

    fn starts(&self, s: &Service) -> bool {
        s.group.is_some_and(|g| self.start_groups.contains(g.key) && catalog::is_core_service(g.key, &s.name))
            || matches(s, &self.start_keywords)
    }

    /// (physical RAM, commit) that ending everything in the plan gives back.
    pub fn estimate(&self, s: &Snapshot) -> (u64, u64) {
        let services = s.services.iter().filter(|x| x.state != State::Stopped && self.stops(x)).map(|x| (x.private_ws, x.commit));
        let apps = self.close_apps.iter().filter_map(|k| catalog::app_by_key(k)).map(|a| s.app_usage(a)).map(|g| (g.private_ws, g.commit));
        services.chain(apps).fold((0, 0), |t, x| (t.0 + x.0, t.1 + x.1))
    }

    /// Whether running it now needs administrator rights.
    pub fn needs_admin(&self, s: &Snapshot) -> bool {
        self.purge
            || s.services.iter().any(|x| {
                self.stops(x) && (x.state != State::Stopped || (self.stopped_to_manual && x.mode == StartMode::Auto))
                    || self.starts(x) && x.state == State::Stopped
            })
    }

    pub fn without_admin(mut self) -> Self {
        self.stop_groups.clear();
        self.start_groups.clear();
        self.stop_keywords.clear();
        self.start_keywords.clear();
        self.purge = false;
        self
    }
}

fn matches(s: &Service, words: &[String]) -> bool {
    let (name, display) = (s.name.to_lowercase(), s.display.to_lowercase());
    words.iter().any(|w| name.contains(w) || display.contains(w))
}

/// What a memory or priority action applies to.
#[derive(Clone, PartialEq, Debug)]
pub enum Target {
    Group(String),
    One(u32, i64),
}

impl Target {
    fn has(&self, p: &Process) -> bool {
        match self {
            Target::Group(k) => p.key == *k,
            Target::One(pid, created) => p.pid == *pid && p.created == *created,
        }
    }

    fn key(&self) -> String {
        match self {
            Target::Group(k) => format!("group:{k}"),
            Target::One(pid, _) => format!("pid:{pid}"),
        }
    }
}

#[derive(Clone)]
pub enum Op {
    StartService(String),
    StopService(String),
    SetMode(String, StartMode),
    LaunchApp(&'static TrackedApp),
    CloseApp(&'static TrackedApp),
    KillApp(&'static TrackedApp),
    Kill(Target, String),
    KillTree(u32, i64, String),
    Trim(Target, String),
    Eco(Target, String, bool),
    Pause(Target, String, bool),
    TrimAll,
    Purge,
    Run(Plan),
    TestWatchdog,
    SetStartup(Entry, bool),
    RestoreStartup(Entry),
    ForgetStartup(Entry),
    OpenTool { label: &'static str, file: String, args: String },
    Report,
    Shortcut,
    Scan { recent_files: bool },
    Hash(String),
    DefenderFile(String),
    DefenderQuick,
    Crashes(u32),
    WslShutdown,
    ExportLog,
    Autostart(bool),
    UpdateInstall,
    CleanScan,
    Clean(Vec<cleaner::Item>),
    PcHealth,
}

impl Op {
    /// Identifies what is being changed, so its buttons can be disabled meanwhile.
    pub fn busy_key(&self) -> String {
        match self {
            Op::StartService(n) | Op::StopService(n) | Op::SetMode(n, _) => format!("svc:{n}"),
            Op::LaunchApp(a) | Op::CloseApp(a) | Op::KillApp(a) => format!("app:{}", a.key),
            Op::Kill(x, _) | Op::Trim(x, _) | Op::Eco(x, _, _) | Op::Pause(x, _, _) => x.key(),
            Op::KillTree(pid, ..) => format!("pid:{pid}"),
            Op::TrimAll | Op::Purge | Op::TestWatchdog => "memory".into(),
            Op::Run(_) => "plan".into(),
            Op::SetStartup(e, _) | Op::RestoreStartup(e) | Op::ForgetStartup(e) => format!("startup:{}", e.id()),
            Op::OpenTool { label, .. } => format!("tool:{label}"),
            Op::Report => "report".into(),
            Op::Shortcut => "shortcut".into(),
            Op::Scan { .. } => "scan".into(),
            Op::Hash(p) => format!("hash:{p}"),
            Op::DefenderFile(_) | Op::DefenderQuick => "defender".into(),
            Op::Crashes(_) => "crashes".into(),
            Op::WslShutdown => "wsl".into(),
            Op::ExportLog => "log".into(),
            Op::Autostart(_) | Op::UpdateInstall => "autostart".into(),
            Op::CleanScan | Op::Clean(_) => "clean".into(),
            Op::PcHealth => "pchealth".into(),
        }
    }
}

/// Path and description of a program, by process key.
#[derive(Clone, Default)]
pub struct Info {
    pub path: String,
    pub description: String,
}

#[derive(Default)]
pub struct Shared {
    pub snapshot: Arc<Snapshot>,
    pub history: VecDeque<Point>,
    pub startup: Arc<Vec<Entry>>,
    pub leaks: Arc<Vec<leak::Row>>,
    pub ports: Arc<Vec<Socket>>,
    pub want_ports: bool,
    pub crashes: Arc<Vec<Crash>>,
    pub scan: Option<Arc<Scan>>,
    pub scan_progress: String,
    pub hashes: HashMap<String, String>,
    pub busy: HashSet<String>,
    pub log: VecDeque<LogLine>,
    pub reclaimed: u64,
    pub saved_apps: SavedApps,
    pub settings: Settings,
    pub automation: automation::Config,
    pub profiles: Vec<Profile>,
    pub watchdog: automation::Status,
    pub foreground: String,
    /// Group open in the inspector: its command lines are read.
    pub inspected: Option<String>,
    pub command_lines: HashMap<Id, Arc<str>>,
    pub info: Arc<HashMap<String, Info>>,
    /// Program icons not yet turned into textures.
    pub new_icons: Vec<(String, Vec<u8>)>,
    pub eco: HashSet<Id>,
    pub paused: HashSet<Id>,
    /// The display is frozen; watching goes on.
    pub frozen: bool,
    pub updated: String,
    pub reset_leaks: bool,
    pub summary: Arc<Summary>,
    pub clean_items: Option<Arc<Vec<cleaner::Item>>>,
    pub clean_progress: String,
    pub pc: Option<Arc<pchealth::Slow>>,
    /// Starts with Windows; `None` until known.
    pub autostart: Option<bool>,
    tasks: Vec<Entry>,
    refresh: bool,
    reload_modes: bool,
    reload_startup: bool,
}

#[derive(Clone)]
pub struct Worker {
    shared: Arc<(Mutex<Shared>, Condvar)>,
    ctx: eframe::egui::Context,
    window: Arc<AtomicIsize>,
}

impl Worker {
    pub fn start(ctx: eframe::egui::Context, settings: Settings) -> Self {
        for a in &settings.custom_apps {
            catalog::track(&a.key, &a.label);
        }
        let shared = Shared {
            saved_apps: config::load_apps(),
            automation: config::load_automation(),
            profiles: config::load_profiles(),
            settings,
            reload_startup: true,
            ..Default::default()
        };
        let w = Self { shared: Arc::new((Mutex::new(shared), Condvar::new())), ctx, window: Arc::default() };
        let sampler = w.clone();
        std::thread::spawn(move || sampler.sample_loop());
        w.load_tasks();
        w.run(Op::Crashes(60));
        tray::start(w.clone());
        let check = w.clone();
        std::thread::spawn(move || {
            let on = install::enabled();
            check.lock().autostart = Some(on);
            if on && win::is_elevated() && install::outdated() {
                check.run(Op::UpdateInstall);
            }
        });
        w
    }

    pub fn lock(&self) -> MutexGuard<'_, Shared> {
        self.shared.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Redraws the main window and the mini window, which are independent.
    fn repaint(&self) {
        self.ctx.request_repaint();
        for id in ["hud", "panel"] {
            self.ctx.request_repaint_of(eframe::egui::ViewportId::from_hash_of(id));
        }
    }

    fn wake(&self) {
        self.lock().refresh = true;
        self.shared.1.notify_all();
    }

    pub fn refresh_all(&self) {
        {
            let mut s = self.lock();
            s.reload_modes = true;
            s.reload_startup = true;
        }
        self.load_tasks();
        self.wake();
    }

    /// Scheduled tasks take a second or two to list: they arrive on their own.
    fn load_tasks(&self) {
        let w = self.clone();
        std::thread::spawn(move || {
            if let Ok(tasks) = startup::scheduled_tasks() {
                let mut s = w.lock();
                s.tasks = tasks;
                s.reload_startup = true;
                drop(s);
                w.wake();
            }
        });
    }

    pub fn inspect(&self, key: Option<String>) {
        self.lock().inspected = key;
        self.wake();
    }

    pub fn watch_ports(&self, on: bool) {
        let changed = std::mem::replace(&mut self.lock().want_ports, on) != on;
        if changed && on {
            self.wake();
        }
    }

    // ----- Main window

    pub fn set_window(&self, handle: isize) {
        self.window.store(handle, Ordering::Release);
    }

    fn window(&self) -> HWND {
        self.window.load(Ordering::Acquire) as HWND
    }

    /// Hidden through Win32: the interface stops drawing and costs nothing.
    pub fn hide_window(&self) {
        unsafe { ShowWindow(self.window(), SW_HIDE) };
    }

    pub fn show_window(&self) {
        unsafe {
            let w = self.window();
            ShowWindow(w, if IsIconic(w) != 0 { SW_RESTORE } else { SW_SHOW });
            SetForegroundWindow(w);
        }
        self.repaint();
    }

    /// Small panel next to the icon near the clock.
    pub fn toggle_panel(&self) {
        crate::ui::panel::toggle();
        self.repaint();
    }

    pub fn toggle_hud(&self) {
        self.change_settings(|s| s.hud = !s.hud);
        // The mini window is created while the main one is drawn.
        if unsafe { IsWindowVisible(self.window()) } == 0 {
            self.show_window();
        }
        self.repaint();
    }

    /// Turned off from the mini window itself: the main one can stay hidden.
    pub fn toggle_hud_quiet(&self) {
        self.change_settings(|s| s.hud = false);
        win::hide_by_title("Tiyara HUD");
        self.repaint();
    }

    pub fn change_settings(&self, change: impl FnOnce(&mut Settings)) {
        let mut s = self.lock();
        change(&mut s.settings);
        let copy = s.settings.clone();
        drop(s);
        if let Err(e) = config::save_settings(&copy) {
            self.log(Topic::System, false, "", e, 0);
        }
    }

    /// A paused process must never stay frozen once nothing can resume it.
    pub fn shutdown(&self) {
        let paused = std::mem::take(&mut self.lock().paused);
        for p in metrics::list_processes().iter().filter(|p| paused.contains(&(p.pid, p.created))) {
            let _ = memory::set_paused(p.pid, false);
        }
        tray::remove();
    }

    // ----- Log

    pub fn log(&self, topic: Topic, ok: bool, target: &str, text: String, reclaimed: u64) {
        let mut s = self.lock();
        if s.log.len() == LOG_SIZE {
            s.log.pop_front();
        }
        s.reclaimed += reclaimed;
        s.log.push_back(LogLine {
            time: metrics::clock(),
            ok,
            topic,
            target: target.to_owned(),
            text: text.replace(['\r', '\n'], " "),
            reclaimed,
        });
        drop(s);
        self.repaint();
    }

    fn done(&self, topic: Topic, target: &str, r: Outcome) -> bool {
        let ok = r.is_ok();
        let (text, bytes) = r.unwrap_or_else(|e| (e, 0));
        self.log(topic, ok, target, text, bytes);
        ok
    }

    fn plain(&self, topic: Topic, target: &str, r: Result<String, String>) -> bool {
        self.done(topic, target, r.map(|s| (s, 0)))
    }

    // ----- Sampling

    fn sample_loop(&self) {
        let mut sampler = Sampler::new();
        let mut tracker = Tracker::default();
        let mut watchdog = Watchdog::default();
        let (mut ram_alert, mut commit_alert) = (Notifier::default(), Notifier::default());
        let mut watcher = leak::Watcher::default();
        let mut leaking: HashSet<String> = HashSet::new();
        let mut next_leak = Instant::now();
        let begin = Instant::now();
        let mut modes = HashMap::new();
        let mut located = HashSet::new();
        let mut known: HashMap<String, Info> = HashMap::new();
        let home_git = std::path::Path::new(&win::expand_env(r"%USERPROFILE%\.git")).exists();
        let mut tick = 0u32;
        let mut past = History::load();
        self.lock().summary = Arc::new(past.summary());
        loop {
            let (reload_modes, reload_startup, want_ports, config, settings) = {
                let mut s = self.lock();
                s.refresh = false;
                if std::mem::take(&mut s.reset_leaks) {
                    watcher.reset();
                    next_leak = Instant::now();
                }
                (
                    std::mem::take(&mut s.reload_modes),
                    std::mem::take(&mut s.reload_startup),
                    s.want_ports,
                    s.automation.clone(),
                    s.settings.clone(),
                )
            };
            if reload_startup {
                let mut list = startup::list();
                let mut s = self.lock();
                list.extend(s.tasks.iter().cloned());
                list.sort_by_cached_key(|e| (!e.enabled, !e.clutter, e.title().to_lowercase()));
                s.startup = Arc::new(list);
            }

            let processes = sampler.processes();
            let stats = sampler.system();
            let mut groups = metrics::group(&processes);
            self.learn(&processes, &groups, &mut known);
            for g in &mut groups {
                g.category = catalog::category(&g.key, known.get(&g.key).map(|i| i.path.as_str()).filter(|p| !p.is_empty()));
            }
            let mut services = services::list().unwrap_or_default();
            if tick.is_multiple_of(MODES_EVERY) || reload_modes {
                modes = services::start_modes(services.iter().map(|s| s.name.as_str()));
            }
            for s in &mut services {
                s.mode = modes.get(&s.name).copied().unwrap_or(StartMode::Unknown);
            }
            services::attach_memory(&mut services, &processes);
            self.locate_apps(&processes, &mut located);
            self.read_command_lines(&processes);

            let now = Instant::now();
            if now >= next_leak {
                next_leak = now + Duration::from_secs(leak::STEP);
                let minute = now.duration_since(begin).as_secs_f64() / 60.0;
                let rows = watcher.update(minute, &groups, config.leak_window, f64::from(config.leak_threshold));
                for r in rows.iter().filter(|r| r.verdict == leak::Verdict::Leaking) {
                    if leaking.insert(r.key.clone()) && settings.notify {
                        tray::notify(
                            &tf!("Fuite mémoire : {}", "Memory leak: {}", r.name),
                            &tf!("+{:.0} Mo par minute", "+{:.0} MB per minute", r.slope),
                        );
                    }
                }
                leaking.retain(|k| rows.iter().any(|r| r.key == *k && r.verdict != leak::Verdict::Ok));
                self.lock().leaks = Arc::new(rows);
            }
            if want_ports {
                let list = Arc::new(ports::list());
                self.lock().ports = list;
            }

            let (leaks, crashes, scan) = {
                let s = self.lock();
                (s.leaks.clone(), s.crashes.clone(), s.scan.clone())
            };
            let insights = tracker.update(
                now,
                &Inputs {
                    stats: &stats,
                    processes: &processes,
                    groups: &groups,
                    services: &services,
                    leaks: &leaks,
                    crashes: &crashes,
                    scan: scan.as_deref(),
                    home_git,
                },
            );

            let point = Point {
                ram: health::percent(stats.used(), stats.total),
                commit: health::percent(stats.commit, stats.commit_limit),
                cpu: stats.cpu,
            };
            if past.add(history::now(), [point.ram, point.commit, point.cpu], &groups) {
                let summary = Arc::new(past.summary());
                self.lock().summary = summary;
            }
            let tip = format!("RAM {} ({:.0}%) | Commit {}", format_bytes(stats.used()), point.ram, format_bytes(stats.commit));
            let shown = match settings.tray {
                TrayMetric::Ram => point.ram,
                TrayMetric::Commit => point.commit,
                TrayMetric::Cpu => point.cpu,
            };
            tray::update(shown, &tip);
            tray::set_hotkeys(settings.hotkeys);
            if settings.notify {
                let free = t("Clique pour libérer de la mémoire.", "Click to free some memory.");
                if ram_alert.tick(point.ram, settings.notify_ram, now) {
                    tray::notify(&tf!("RAM à {:.0} %", "RAM at {:.0}%", point.ram), free);
                } else if commit_alert.tick(point.commit, settings.notify_commit, now) {
                    tray::notify(&tf!("Commit à {:.0} %", "Commit at {:.0}%", point.commit), free);
                }
            }
            let pid = automation::foreground_pid();
            let foreground = processes.iter().find(|p| p.pid == pid).map_or("", |p| p.name.as_str()).to_owned();
            if watchdog.tick(&config, &stats, now) {
                self.watchdog_trim(&config, &metrics::process_key(&foreground));
            }

            let alive: HashSet<Id> = processes.iter().map(|p| (p.pid, p.created)).collect();
            let mut s = self.lock();
            s.eco.retain(|k| alive.contains(k));
            s.paused.retain(|k| alive.contains(k));
            s.watchdog = watchdog.status(&config, now);
            s.foreground = foreground;
            if !s.frozen || !s.snapshot.ready {
                if s.history.len() == HISTORY {
                    s.history.pop_front();
                }
                s.history.push_back(point);
                s.updated = metrics::clock();
                s.snapshot = Arc::new(Snapshot { ready: true, stats, processes, groups, services, insights });
            }
            self.repaint();
            tick = tick.wrapping_add(1);
            drop(self.shared.1.wait_timeout_while(s, PERIOD, |s| !s.refresh));
        }
    }

    /// Path, description and icon of programs seen for the first time.
    fn learn(&self, processes: &[Process], groups: &[Group], known: &mut HashMap<String, Info>) {
        let mut fresh = Vec::new();
        for g in groups {
            if known.contains_key(&g.key) {
                continue;
            }
            let path = processes.iter().filter(|p| p.key == g.key).find_map(|p| metrics::exe_path(p.pid)).unwrap_or_default();
            known.insert(g.key.clone(), Info { path: path.clone(), description: String::new() });
            if !path.is_empty() {
                fresh.push((g.key.clone(), path));
            }
        }
        if fresh.is_empty() {
            return;
        }
        let w = self.clone();
        std::thread::spawn(move || {
            for (key, path) in fresh {
                let description = fileinfo::description(&path).unwrap_or_default();
                let icon = fileinfo::icon(&path);
                let mut s = w.lock();
                Arc::make_mut(&mut s.info).insert(key.clone(), Info { path, description });
                s.new_icons.extend(icon.map(|i| (key, i)));
            }
            w.repaint();
        });
    }

    /// Remembers where each tracked app lives, once per app and per session.
    fn locate_apps(&self, processes: &[Process], located: &mut HashSet<&'static str>) {
        let mut found = Vec::new();
        for app in catalog::apps().into_iter().filter(|a| a.launchable) {
            if located.contains(app.key) {
                continue;
            }
            if let Some(saved) = apps::discover(app, processes) {
                located.insert(app.key);
                found.push((app.key.to_owned(), saved));
            }
        }
        if found.is_empty() {
            return;
        }
        let mut s = self.lock();
        let before = s.saved_apps.clone();
        s.saved_apps.extend(found);
        let now = s.saved_apps.clone();
        drop(s);
        if now != before {
            if let Err(e) = config::save_apps(&now) {
                self.log(Topic::App, false, "", e, 0);
            }
        }
    }

    fn read_command_lines(&self, processes: &[Process]) {
        let Some(key) = self.lock().inspected.clone() else { return };
        let mut wanted: HashSet<Id> = HashSet::new();
        for p in processes.iter().filter(|p| p.key == key) {
            if !wanted.contains(&(p.pid, p.created)) {
                wanted.extend(apps::tree(processes, p.pid, p.created));
            }
        }
        let missing: Vec<Id> = {
            let mut s = self.lock();
            s.command_lines.retain(|k, _| wanted.contains(k));
            wanted.into_iter().filter(|k| !s.command_lines.contains_key(k)).collect()
        };
        if !missing.is_empty() {
            let read: Vec<(Id, Arc<str>)> =
                missing.into_iter().map(|k| (k, metrics::command_line(k.0).unwrap_or_else(|e| format!("({e})")).into())).collect();
            self.lock().command_lines.extend(read);
        }
    }

    // ----- Actions

    /// Runs an action on its own thread. Ignored if the same target is busy.
    pub fn run(&self, op: Op) {
        let key = op.busy_key();
        if !self.lock().busy.insert(key.clone()) {
            return;
        }
        let w = self.clone();
        std::thread::spawn(move || {
            w.execute(op);
            {
                let mut s = w.lock();
                s.busy.remove(&key);
                s.reload_modes = true;
            }
            w.wake();
        });
    }

    fn execute(&self, op: Op) {
        match op {
            Op::StartService(n) => drop(self.start_service(&n)),
            Op::StopService(n) => {
                let before = self.lock().snapshot.services.iter().find(|s| s.name == n).map_or(0, |s| s.private_ws);
                self.stop_service(&n, before);
            }
            Op::SetMode(n, mode) => {
                let r = services::set_start_mode(&n, mode).map(|()| tf!("Démarrage : {}.", "Start mode: {}.", mode.label()));
                self.plain(Topic::Service, &n, r);
            }
            Op::LaunchApp(a) => self.launch(a),
            Op::CloseApp(a) => drop(self.done(Topic::App, a.label, apps::close(a, false))),
            Op::KillApp(a) => drop(self.done(Topic::App, a.label, apps::kill(|p| a.names.contains(&p.key.as_str())))),
            Op::Kill(x, name) => drop(self.done(Topic::Process, &name, apps::kill(|p| x.has(p)))),
            Op::KillTree(pid, created, name) => {
                let set = apps::tree(&metrics::list_processes(), pid, created);
                self.done(Topic::Process, &name, apps::kill(|p| set.contains(&(p.pid, p.created))));
            }
            Op::Trim(x, name) => {
                let (n, bytes) = memory::trim_many(|p| x.has(p) && p.pid != std::process::id());
                let r = if n == 0 {
                    Err(t("Accès refusé, ou déjà terminé.", "Access denied, or already ended.").into())
                } else {
                    Ok((tf!("Allégé : {} rendus.", "Trimmed: {} given back.", format_bytes(bytes)), bytes))
                };
                self.done(Topic::Memory, &name, r);
            }
            Op::Eco(x, name, on) => self.set_eco(&|p| x.has(p), &name, on),
            Op::Pause(x, name, on) => self.set_paused(&x, &name, on),
            Op::TrimAll => {
                let (n, bytes) = memory::trim_many(may_trim);
                self.log(
                    Topic::Memory,
                    true,
                    t("Alléger la RAM", "Trim RAM"),
                    tf!("{n} processus allégés, {} rendus.", "{n} processes trimmed, {} given back.", format_bytes(bytes)),
                    bytes,
                );
            }
            Op::Purge => drop(self.purge()),
            Op::Run(plan) => self.run_plan(&plan),
            Op::TestWatchdog => {
                let (config, front) = {
                    let s = self.lock();
                    (s.automation.clone(), metrics::process_key(&s.foreground))
                };
                self.watchdog_trim(&config, &front);
            }
            Op::SetStartup(e, on) => {
                let text = if on {
                    t("Activé au démarrage.", "Enabled at startup.")
                } else {
                    t("Désactivé au démarrage.", "Disabled at startup.")
                };
                self.startup_changed(&e, startup::set_enabled(&e, on), text);
            }
            Op::RestoreStartup(e) => self.startup_changed(&e, startup::restore(&e), t("Remis en place.", "Restored.")),
            Op::ForgetStartup(e) => self.startup_changed(&e, startup::forget(&e), t("Copie supprimée.", "Backup removed.")),
            Op::OpenTool { label, file, args } => {
                if let Err(e) = win::open(&file, &args) {
                    self.log(Topic::System, false, label, e, 0);
                }
            }
            Op::Report => {
                let (snapshot, startup) = {
                    let s = self.lock();
                    (s.snapshot.clone(), s.startup.clone())
                };
                self.plain(Topic::System, t("Rapport", "Report"), report::write(&snapshot, &startup));
            }
            Op::Shortcut => drop(self.plain(Topic::System, t("Bureau", "Desktop"), win::create_desktop_shortcut())),
            Op::Scan { recent_files } => self.scan(recent_files),
            Op::Hash(path) => {
                let hash = security::sha256(&path).unwrap_or_else(|e| format!("({e})"));
                self.lock().hashes.insert(path, hash);
            }
            Op::DefenderFile(path) => {
                self.log(Topic::Security, true, "Defender", tf!("Analyse de {path}...", "Scanning {path}..."), 0);
                self.plain(Topic::Security, &path, security::defender_scan(Some(&path)));
            }
            Op::DefenderQuick => {
                self.log(
                    Topic::Security,
                    true,
                    "Defender",
                    t("Analyse rapide en cours, cela prend quelques minutes...", "Quick scan running, this takes a few minutes...").into(),
                    0,
                );
                self.plain(Topic::Security, "Defender", security::defender_scan(None));
            }
            Op::Crashes(minutes) => match crashes::list(minutes) {
                Ok(list) => self.lock().crashes = Arc::new(list),
                Err(e) => self.log(Topic::System, false, t("Journal Windows", "Event log"), e, 0),
            },
            Op::WslShutdown => self.stop_wsl(),
            Op::Autostart(on) => {
                let r = if on { install::enable() } else { install::disable() };
                if r.is_ok() {
                    self.lock().autostart = Some(on);
                }
                self.plain(Topic::Startup, "Tiyara", r);
            }
            Op::UpdateInstall => {
                let r = install::copy().map(|()| t("La copie installée est à jour.", "The installed copy is up to date.").into());
                self.plain(Topic::System, "Tiyara", r);
            }
            Op::CleanScan => {
                let items = cleaner::scan(|text| {
                    self.lock().clean_progress = text;
                    self.repaint();
                });
                self.lock().clean_items = Some(Arc::new(items));
            }
            Op::Clean(items) => self.clean(items),
            Op::PcHealth => {
                let r = Arc::new(pchealth::slow());
                self.lock().pc = Some(r);
            }
            Op::ExportLog => {
                let lines: Vec<LogLine> = self.lock().log.iter().cloned().collect();
                self.plain(Topic::System, "CSV", report::write_log(&lines));
            }
        }
    }

    fn clean(&self, items: Vec<cleaner::Item>) {
        let mut total = 0;
        for i in &items {
            self.lock().clean_progress = i.name.clone();
            self.repaint();
            // Disk space, not RAM: said in the text, not added to the RAM counter.
            let r = cleaner::clean(i).map(|b| {
                total += b;
                tf!("{} libérés sur le disque.", "{} freed on the disk.", format_bytes(b))
            });
            let ok = self.plain(Topic::System, &i.name, r);
            if let (true, Some(list)) = (ok, self.lock().clean_items.as_mut()) {
                Arc::make_mut(list).retain(|x| x.id() != i.id());
            }
        }
        if items.len() > 1 {
            self.log(
                Topic::System,
                true,
                t("Nettoyage", "Cleaning"),
                tf!("Terminé : {} libérés.", "Done: {} freed.", format_bytes(total)),
                0,
            );
        }
    }

    fn startup_changed(&self, e: &Entry, r: Result<(), String>, text: &str) {
        let ok = r.is_ok();
        self.plain(Topic::Startup, e.title(), r.map(|()| text.to_owned()));
        let mut s = self.lock();
        if let Some(task) = s.tasks.iter_mut().find(|x| ok && x.id() == e.id()) {
            task.enabled = !e.enabled;
        }
        s.reload_startup = true;
    }

    fn set_eco(&self, select: &dyn Fn(&Process) -> bool, name: &str, on: bool) {
        let mut error = None;
        let mut n = 0;
        for p in metrics::list_processes().iter().filter(|p| select(p) && !catalog::is_protected(&p.key)) {
            match memory::set_eco(p.pid, on) {
                Ok(()) => {
                    n += 1;
                    let mut s = self.lock();
                    if on {
                        s.eco.insert((p.pid, p.created))
                    } else {
                        s.eco.remove(&(p.pid, p.created))
                    };
                }
                Err(e) => error = Some(e),
            }
        }
        if n == 0 && error.is_none() {
            return;
        }
        let text = if on {
            tf!("Mode éco sur {n} processus.", "Eco mode on {n} processes.")
        } else {
            tf!("Priorité normale sur {n} processus.", "Normal priority on {n} processes.")
        };
        self.plain(Topic::Process, name, if n > 0 { Ok(text) } else { Err(error.unwrap_or_default()) });
    }

    fn set_paused(&self, x: &Target, name: &str, on: bool) {
        let services = apps::service_pids();
        let mut error = None;
        let mut n = 0;
        for p in metrics::list_processes().iter().filter(|p| x.has(p)) {
            let id = (p.pid, p.created);
            // Windows counts pauses: pausing twice would need two resumes.
            if self.lock().paused.contains(&id) == on {
                continue;
            }
            let refusal = if on {
                apps::kill_refusal(p, &services).filter(|_| !(catalog::is_protected(&p.key) && security::may_end(p)))
            } else {
                None
            };
            match refusal.map_or_else(|| memory::set_paused(p.pid, on), |why| Err(why.to_owned())) {
                Ok(()) => {
                    n += 1;
                    let mut s = self.lock();
                    if on {
                        s.paused.insert(id)
                    } else {
                        s.paused.remove(&id)
                    };
                }
                Err(e) => error = Some(e),
            }
        }
        let text = if on {
            tf!("{n} processus en pause.", "{n} processes paused.")
        } else {
            tf!("{n} processus repris.", "{n} processes resumed.")
        };
        self.plain(Topic::Process, name, if n > 0 { Ok(text) } else { Err(error.unwrap_or_else(|| "-".into())) });
    }

    fn purge(&self) -> bool {
        // Standby pages already count as available, so this is not "reclaimed" RAM.
        let r = memory::purge_standby().map(|b| tf!("{} de cache Standby vidés.", "{} of Standby cache dropped.", format_bytes(b)));
        self.plain(Topic::Memory, "Standby", r)
    }

    fn watchdog_trim(&self, c: &automation::Config, front: &str) {
        let excluded = automation::names(&c.exclude);
        let (n, bytes) = memory::trim_many(|p| may_trim(p) && p.key != front && !excluded.contains(&p.key));
        self.log(
            Topic::Automation,
            true,
            t("Allègement automatique", "Auto-trim"),
            tf!("{n} processus allégés, {} rendus.", "{n} processes trimmed, {} given back.", format_bytes(bytes)),
            bytes,
        );
        if c.purge {
            self.purge();
        }
    }

    fn launch(&self, app: &TrackedApp) {
        let saved = self.lock().saved_apps.clone();
        self.plain(Topic::App, app.label, apps::launch(app, &saved));
    }

    fn start_service(&self, name: &str) -> bool {
        self.log(Topic::Service, true, name, t("Démarrage...", "Starting...").into(), 0);
        self.plain(Topic::Service, name, services::start(name).map(|()| t("Démarré.", "Started.").into()))
    }

    fn stop_service(&self, name: &str, memory: u64) -> bool {
        self.log(Topic::Service, true, name, t("Arrêt propre en cours...", "Stopping cleanly...").into(), 0);
        let r = services::stop(name).map(|deps| {
            let text = if deps.is_empty() {
                t("Arrêté.", "Stopped.").into()
            } else {
                tf!("Arrêté, avec {}.", "Stopped, with {}.", deps.join(", "))
            };
            (text, memory)
        });
        self.done(Topic::Service, name, r)
    }

    fn stop_wsl(&self) {
        let before = memory::available();
        let r = std::os::windows::process::CommandExt::creation_flags(
            std::process::Command::new(win::system_exe(r"System32\wsl.exe")).arg("--shutdown"),
            windows_sys::Win32::System::Threading::CREATE_NO_WINDOW,
        )
        .status();
        let r = match r {
            Ok(s) if s.success() => {
                std::thread::sleep(Duration::from_secs(2));
                let bytes = memory::available().saturating_sub(before);
                Ok((tf!("WSL2 arrêté, {} rendus.", "WSL2 shut down, {} given back.", format_bytes(bytes)), bytes))
            }
            Ok(s) => Err(format!("wsl.exe: {s}")),
            Err(e) => Err(e.to_string()),
        };
        self.done(Topic::System, "WSL2", r);
    }

    fn scan(&self, recent_files: bool) {
        let entries = self.lock().startup.clone();
        let scan = security::scan(&entries, recent_files, |text| {
            self.lock().scan_progress = text;
            self.repaint();
        });
        // The suspicious ones get their fingerprint right away.
        for f in scan.findings.iter().filter(|f| f.score >= 25 && f.size > 0 && f.size < security::AUTO_HASH_LIMIT) {
            if !self.lock().hashes.contains_key(&f.path) {
                if let Ok(h) = security::sha256(&f.path) {
                    self.lock().hashes.insert(f.path.clone(), h);
                }
            }
        }
        let high = scan.findings.iter().filter(|f| f.risk() == security::Risk::High).count();
        self.log(
            Topic::Security,
            true,
            t("Analyse", "Scan"),
            tf!("{} éléments vérifiés, {high} à risque élevé.", "{} items inspected, {high} at high risk.", scan.findings.len()),
            0,
        );
        self.lock().scan = Some(Arc::new(scan));
    }

    /// Stops first, then starts, so the memory is free before it is needed.
    fn run_plan(&self, plan: &Plan) {
        self.log(Topic::Automation, true, &plan.title, t("En cours...", "Running...").into(), 0);
        let before = Sampler::new().system();
        let snapshot = self.lock().snapshot.clone();
        for app in plan.close_apps.iter().filter_map(|k| catalog::app_by_key(k)) {
            if snapshot.app_usage(app).count > 0 {
                self.done(Topic::App, app.label, apps::close(app, true));
            }
        }
        for name in &plan.close {
            if let Some(g) = snapshot.groups.iter().find(|g| g.key == *name) {
                self.done(Topic::App, &g.name, apps::close_named(&[name.as_str()]));
            }
        }
        for name in &plan.kill {
            if snapshot.groups.iter().any(|g| g.key == *name) {
                self.done(Topic::Process, name, apps::kill(|p| p.key == *name));
            }
        }
        for s in snapshot.services.iter().filter(|s| plan.stops(s)) {
            let stopped = s.state == State::Stopped || self.stop_service(&s.name, s.private_ws);
            if stopped && plan.stopped_to_manual && s.mode == StartMode::Auto {
                let r =
                    services::set_start_mode(&s.name, StartMode::Manual).map(|()| t("Démarrage : Manuel.", "Start mode: Manual.").into());
                self.plain(Topic::Service, &s.name, r);
            }
        }
        for s in snapshot.services.iter().filter(|s| plan.starts(s) && s.state == State::Stopped) {
            if s.mode == StartMode::Disabled {
                self.log(
                    Topic::Service,
                    false,
                    &s.name,
                    t("Ignoré : il est désactivé. Passe-le d'abord en Manuel.", "Skipped: it is Disabled. Set it to Manual first.").into(),
                    0,
                );
            } else {
                self.start_service(&s.name);
            }
        }
        for app in plan.start_apps.iter().filter_map(|k| catalog::app_by_key(k)) {
            if snapshot.app_usage(app).count == 0 {
                self.launch(app);
            }
        }
        for (names, on) in [(&plan.eco, true), (&plan.normal, false)] {
            if !names.is_empty() {
                self.set_eco(&|p| names.contains(&p.key), &names.join(", "), on);
            }
        }
        if plan.trim {
            self.execute(Op::TrimAll);
        }
        if plan.purge {
            self.purge();
        }
        // Windows gives pages back with a short delay.
        std::thread::sleep(Duration::from_secs(1));
        let after = Sampler::new().system();
        let text = tf!(
            "Terminé. RAM {}, commit {}.",
            "Done. RAM {}, commit {}.",
            change(before.used(), after.used()),
            change(before.commit, after.commit)
        );
        self.log(Topic::Automation, true, &plan.title, text, 0);
    }
}

/// Trimming a database would only slow down its next queries.
fn may_trim(p: &Process) -> bool {
    p.pid > 4 && p.pid != std::process::id() && !catalog::is_protected(&p.key) && !catalog::is_db_engine(&p.key)
}

fn change(before: u64, after: u64) -> String {
    if after <= before {
        format!("-{}", format_bytes(before - after))
    } else {
        format!("+{}", format_bytes(after - before))
    }
}

/// "Free Max RAM" with its default ticks: running databases and heavy apps.
pub fn free_max_plan(s: &Snapshot) -> Plan {
    let databases = s.services.iter().filter(|x| x.state != State::Stopped).filter_map(|x| x.group);
    Plan {
        title: t("Libérer un max de RAM", "Free Max RAM").into(),
        stop_groups: databases.filter(|g| g.kind == Kind::Database).map(|g| g.key.to_owned()).collect(),
        stopped_to_manual: true,
        close_apps: catalog::FREE_MAX_APPS.iter().filter(|a| a.1).map(|a| a.0.to_owned()).collect(),
        trim: true,
        purge: true,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot() -> Snapshot {
        let service = |name: &str, state, commit| Service {
            name: name.into(),
            display: name.into(),
            state,
            mode: StartMode::Auto,
            pid: 0,
            shared: false,
            ws: 0,
            private_ws: commit / 2,
            commit,
            group: catalog::service_group(name),
        };
        let g = |key: &str, commit| Group {
            key: key.into(),
            count: 1,
            private_ws: commit,
            commit,
            category: catalog::category(key, None),
            ..Default::default()
        };
        Snapshot {
            services: vec![
                service("OracleServiceXE", State::Running, 3600),
                service("postgresql-x64-16", State::Stopped, 0),
                service("Tailscale", State::Running, 50),
            ],
            groups: vec![g("code", 1000), g("whatsapp.root", 10), g("whatsapp", 5), g("chrome", 9999)],
            stats: SystemStats { total: 100_000, available: 50_000, ..Default::default() },
            ..Default::default()
        }
    }

    #[test]
    fn free_max_estimate() {
        let s = snapshot();
        let mut plan = free_max_plan(&s);
        assert_eq!(plan.stop_groups.iter().collect::<Vec<_>>(), ["oracle"]);
        assert_eq!(plan.estimate(&s), (1800 + 1015, 3600 + 1015));
        assert!(plan.needs_admin(&s));
        plan = plan.without_admin();
        assert_eq!(plan.estimate(&s), (1015, 1015));
        assert!(!plan.needs_admin(&s));
    }

    #[test]
    fn profile_to_plan() {
        let p = &config::default_profiles()[1];
        let plan = Plan::from_profile(p);
        assert_eq!(plan.start_groups.len(), 3);
        assert!(plan.stop_groups.is_empty() && plan.close_apps.contains("steam"));
        assert!(plan.needs_admin(&snapshot()), "PostgreSQL is stopped and must be started");
        let k = Plan::from_profile(&Profile { stop_keywords: "TailScale, x".into(), ..Default::default() });
        assert_eq!(k.estimate(&snapshot()).1, 50, "too short a keyword is ignored");
    }

    #[test]
    fn breakdown_covers_all_used_ram() {
        let s = snapshot();
        assert_eq!(s.breakdown().iter().map(|x| x.1).sum::<u64>(), s.stats.used());
    }
}
