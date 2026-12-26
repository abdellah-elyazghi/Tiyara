//! Window: side menu, header, footer, and what the pages share.

mod apps;
mod automation;
mod cleaning;
mod dashboard;
mod devtools;
mod dialogs;
mod history;
mod hud;
mod icons;
mod journal;
pub mod panel;
mod pchealth;
mod processes;
mod security;
mod services;
mod startup;
mod theme;

use crate::automation::{Config, Status};
use crate::config::{self, Profile, SavedApps, Settings};
use crate::crashes::Crash;
use crate::fileinfo::ICON;
use crate::i18n::{self, t};
use crate::leak;
use crate::metrics::format_bytes as f;
use crate::ports::Socket;
use crate::security::Scan;
use crate::startup::Entry;
use crate::worker::{free_max_plan, Id, Info, LogLine, Op, Point, Snapshot, Worker};
use crate::{health, report, win};
use dialogs::Dialog;
use eframe::egui::{self, *};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

pub const TITLE: &str = "Tiyara";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    Dashboard,
    Apps,
    Processes,
    Services,
    Startup,
    Cleaning,
    Automation,
    History,
    DevTools,
    Security,
    PcHealth,
    Journal,
}

impl Tab {
    fn label(self) -> &'static str {
        match self {
            Tab::Dashboard => t("Tableau de bord", "Dashboard"),
            Tab::Apps => t("Applis et bases", "Apps & Databases"),
            Tab::Processes => t("Processus", "Processes"),
            Tab::Services => t("Services", "Services"),
            Tab::Startup => t("Démarrage", "Startup"),
            Tab::Cleaning => t("Nettoyage", "Cleaning"),
            Tab::History => t("Historique", "History"),
            Tab::PcHealth => t("Santé du PC", "PC Health"),
            Tab::Automation => t("Automatisation", "Automation"),
            Tab::DevTools => t("Outils dev et ports", "Dev Tools & Ports"),
            Tab::Security => t("Sécurité", "Security"),
            Tab::Journal => t("Journal", "Session Log"),
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Tab::Dashboard => icons::SQUARES_FOUR,
            Tab::Apps => icons::DATABASE,
            Tab::Processes => icons::CPU,
            Tab::Services => icons::GEAR_SIX,
            Tab::Startup => icons::ROCKET_LAUNCH,
            Tab::Cleaning => icons::HARD_DRIVE,
            Tab::History => icons::CALENDAR_BLANK,
            Tab::PcHealth => icons::HEARTBEAT,
            Tab::Automation => icons::ROBOT,
            Tab::DevTools => icons::PLUGS_CONNECTED,
            Tab::Security => icons::SHIELD_CHECK,
            Tab::Journal => icons::LIST_BULLETS,
        }
    }
}

/// What the interface needs from the worker for one frame.
pub struct View {
    pub snapshot: Arc<Snapshot>,
    pub startup: Arc<Vec<Entry>>,
    pub leaks: Arc<Vec<leak::Row>>,
    pub ports: Arc<Vec<Socket>>,
    pub crashes: Arc<Vec<Crash>>,
    pub scan: Option<Arc<Scan>>,
    pub scan_progress: String,
    pub hashes: HashMap<String, String>,
    pub history: Vec<Point>,
    pub busy: HashSet<String>,
    pub last_log: Option<LogLine>,
    pub reclaimed: u64,
    pub command_lines: HashMap<Id, Arc<str>>,
    pub info: Arc<HashMap<String, Info>>,
    pub saved_apps: SavedApps,
    pub settings: Settings,
    pub profiles: Vec<Profile>,
    pub watchdog: Status,
    pub foreground: String,
    pub inspected: Option<String>,
    pub eco: HashSet<Id>,
    pub paused: HashSet<Id>,
    pub frozen: bool,
    pub updated: String,
    pub summary: Arc<crate::history::Summary>,
    pub clean_items: Option<Arc<Vec<crate::cleaner::Item>>>,
    pub clean_progress: String,
    pub pc: Option<Arc<crate::pchealth::Slow>>,
    pub autostart: Option<bool>,
    pub admin: bool,
}

impl View {
    pub fn is_busy(&self, op: &Op) -> bool {
        self.busy.contains(&op.busy_key())
    }
}

pub struct App {
    worker: Worker,
    admin: bool,
    window_ready: bool,
    /// Started near the clock: the window stays hidden until then, because it
    /// shows itself once after its first frame.
    hide_until: Option<std::time::Instant>,
    cleaning: cleaning::State,
    history: history::State,
    hardware: String,
    tab: Tab,
    dialog: Option<Dialog>,
    icons: HashMap<String, TextureHandle>,
    /// Tracked apps found at their usual install path.
    found: HashMap<&'static str, bool>,
    processes: processes::State,
    services: services::State,
    startup: startup::State,
    automation: automation::State,
    dev: devtools::State,
    security: security::State,
    journal: journal::State,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, settings: Settings, hidden: bool) -> Self {
        theme::apply(&cc.egui_ctx);
        let welcome = !settings.welcomed && !hidden;
        let worker = Worker::start(cc.egui_ctx.clone(), settings);
        let automation: Config = worker.lock().automation.clone();
        Self {
            worker,
            admin: win::is_elevated(),
            window_ready: false,
            hide_until: hidden.then(|| std::time::Instant::now() + std::time::Duration::from_secs(3)),
            cleaning: Default::default(),
            history: Default::default(),
            hardware: sysinfo::System::long_os_version().unwrap_or_default(),
            tab: Tab::Dashboard,
            dialog: welcome.then_some(Dialog::Welcome),
            icons: HashMap::new(),
            found: HashMap::new(),
            processes: Default::default(),
            services: Default::default(),
            startup: Default::default(),
            automation: automation::State::new(automation),
            dev: Default::default(),
            security: Default::default(),
            journal: Default::default(),
        }
    }

    fn view(&mut self, ctx: &Context) -> View {
        let mut s = self.worker.lock();
        for (key, rgba) in s.new_icons.drain(..) {
            let image = ColorImage::from_rgba_unmultiplied([ICON, ICON], &rgba);
            self.icons.insert(key.clone(), ctx.load_texture(key, image, TextureOptions::LINEAR));
        }
        View {
            snapshot: s.snapshot.clone(),
            startup: s.startup.clone(),
            leaks: s.leaks.clone(),
            ports: s.ports.clone(),
            crashes: s.crashes.clone(),
            scan: s.scan.clone(),
            scan_progress: s.scan_progress.clone(),
            hashes: s.hashes.clone(),
            history: s.history.iter().copied().collect(),
            busy: s.busy.clone(),
            last_log: s.log.back().cloned(),
            reclaimed: s.reclaimed,
            command_lines: s.command_lines.clone(),
            info: s.info.clone(),
            saved_apps: s.saved_apps.clone(),
            settings: s.settings.clone(),
            profiles: s.profiles.clone(),
            watchdog: s.watchdog,
            foreground: s.foreground.clone(),
            inspected: s.inspected.clone(),
            eco: s.eco.clone(),
            paused: s.paused.clone(),
            frozen: s.frozen,
            updated: s.updated.clone(),
            summary: s.summary.clone(),
            clean_items: s.clean_items.clone(),
            clean_progress: s.clean_progress.clone(),
            pc: s.pc.clone(),
            autostart: s.autostart,
            admin: self.admin,
        }
    }

    fn relaunch(&self, ctx: &Context) {
        match win::relaunch_as_admin() {
            Ok(()) => ctx.send_viewport_cmd(ViewportCommand::Close),
            Err(e) => self.worker.log(crate::worker::Topic::System, false, "Admin", e, 0),
        }
    }

    /// Icon of a program, or its first letter on the colour of its category.
    fn app_icon(&self, ui: &mut Ui, key: &str, name: &str, color: Color32) {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::hover());
        if let Some(texture) = self.icons.get(key) {
            ui.painter().image(texture.id(), rect, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
        } else {
            ui.painter().rect_filled(rect, 6.0, theme::tint(color, 50));
            let letter: String = name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
            ui.painter().text(rect.center(), Align2::CENTER_CENTER, letter, FontId::new(12.5, theme::semibold()), theme::lighten(color));
        }
    }

    fn sidebar(&mut self, ui: &mut Ui, v: &View) {
        ui.horizontal(|ui| {
            theme::logo(ui, 42.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.add_space(3.0);
                ui.label(theme::bold("Tiyara").size(19.0));
                ui.label(theme::muted(concat!("version ", env!("CARGO_PKG_VERSION"))).small());
            });
        });
        ui.add_space(8.0);
        let groups: [(&str, &[Tab]); 3] = [
            ("", &[Tab::Dashboard]),
            (t("GÉRER", "MANAGE"), &[Tab::Apps, Tab::Processes, Tab::Services, Tab::Startup, Tab::Cleaning]),
            (t("ANALYSER", "ANALYSE"), &[Tab::History, Tab::PcHealth, Tab::Automation, Tab::DevTools, Tab::Security, Tab::Journal]),
        ];
        for (title, tabs) in groups {
            if !title.is_empty() {
                ui.add_space(6.0);
                ui.label(RichText::new(title).size(10.5).family(theme::semibold()).color(theme::MUTED));
            }
            for tab in tabs {
                self.nav(ui, v, *tab);
            }
        }
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            ui.horizontal(|ui| {
                for (english, label) in [(false, "FR"), (true, "EN")] {
                    if theme::chip(ui, i18n::english() == english, label) {
                        i18n::set_english(english);
                        self.worker.change_settings(|s| s.english = english);
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if theme::icon_button(ui, icons::SLIDERS, theme::MUTED, true, t("Réglages", "Settings")) {
                        self.dialog = Some(Dialog::Settings);
                    }
                });
            });
            ui.add_space(4.0);
            if v.admin {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(icons::SHIELD_CHECK).color(theme::GREEN).size(16.0));
                    ui.label(theme::muted(t("Mode administrateur", "Administrator mode")).small());
                });
            } else {
                let b = theme::colored(&format!("{}  {}", icons::SHIELD_WARNING, t("Passer en admin", "Relaunch as Admin")), theme::AMBER);
                if ui
                    .add_sized([ui.available_width(), 32.0], b)
                    .on_hover_text(t(
                        "Nécessaire pour les services, le cache Standby et les éléments communs à tous les utilisateurs.",
                        "Needed for services, the Standby cache and items shared by all users.",
                    ))
                    .clicked()
                {
                    self.relaunch(ui.ctx());
                }
            }
        });
    }

    fn nav(&mut self, ui: &mut Ui, v: &View, tab: Tab) {
        let (rect, r) = ui.allocate_exact_size(
            vec2(ui.available_width(), if ui.ctx().content_rect().height() < 760.0 { 31.0 } else { 36.0 }),
            Sense::click(),
        );
        let on = self.tab == tab;
        let p = ui.painter();
        if on || r.hovered() {
            p.rect_filled(rect, 8.0, if on { theme::tint(theme::BLUE, 40) } else { theme::SURFACE });
        }
        let color = if on { theme::TEXT } else { theme::MUTED.lerp_to_gamma(theme::TEXT, 0.35) };
        p.text(
            rect.left_center() + vec2(11.0, 0.0),
            Align2::LEFT_CENTER,
            tab.icon(),
            FontId::proportional(18.0),
            if on { theme::BLUE } else { theme::MUTED },
        );
        let family = if on { theme::semibold() } else { FontFamily::Proportional };
        p.text(rect.left_center() + vec2(38.0, -0.5), Align2::LEFT_CENTER, tab.label(), FontId::new(13.5, family), color);
        let (count, tone) = match tab {
            Tab::Dashboard => {
                let urgent = v.snapshot.insights.iter().filter(|i| i.severity == health::Severity::Critical).count();
                (urgent, theme::RED)
            }
            Tab::Security => {
                (v.scan.as_ref().map_or(0, |s| s.findings.iter().filter(|x| x.risk() == crate::security::Risk::High).count()), theme::RED)
            }
            Tab::DevTools => (v.crashes.iter().filter(|c| c.looping()).count(), theme::AMBER),
            Tab::Automation => (v.leaks.iter().filter(|l| l.verdict == leak::Verdict::Leaking).count(), theme::RED),
            _ => (0, theme::RED),
        };
        if count > 0 {
            let c = rect.right_center() - vec2(16.0, 0.0);
            p.circle_filled(c, 9.0, theme::tint(tone, 60));
            p.text(c, Align2::CENTER_CENTER, count.to_string(), FontId::new(11.0, theme::semibold()), theme::lighten(tone));
        }
        if r.on_hover_cursor(CursorIcon::PointingHand).clicked() {
            self.tab = tab;
        }
    }

    fn top_bar(&mut self, ui: &mut Ui, v: &View) {
        let s = &v.snapshot.stats;
        // Small screens: labels give way to icons before anything overlaps.
        let narrow = ui.available_width() < 1070.0;
        ui.horizontal(|ui| {
            ui.set_min_height(38.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.label(theme::bold(self.tab.label()).size(20.0));
                if narrow {
                    return;
                }
                let up = report::uptime(s.uptime.as_secs());
                let note = tf!("{} · {} de RAM · allumé depuis {up}", "{} · {} RAM · up {up}", self.hardware, f(s.installed));
                ui.label(theme::muted(note).small()).on_hover_text(tf!("{} utilisables par Windows", "{} usable by Windows", f(s.total)));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let ready = v.snapshot.ready && !v.busy.contains("plan");
                let main = theme::primary(&format!("{}  {}", icons::AIRPLANE_TILT, t("Libérer la RAM", "Free Max RAM")), theme::PINK);
                if ui.add_enabled(ready, main.min_size(vec2(0.0, 32.0))).clicked() {
                    self.dialog = Some(Dialog::FreeMax(free_max_plan(&v.snapshot)));
                }
                let idle = !v.busy.contains("memory");
                let trim = theme::button(&if narrow {
                    icons::BROOM.to_owned()
                } else {
                    format!("{}  {}", icons::BROOM, t("Alléger", "Trim RAM"))
                })
                .min_size(vec2(0.0, 32.0));
                if ui
                    .add_enabled(idle, trim)
                    .on_hover_text(t(
                        "Sort de la RAM les pages que les programmes n'utilisent pas. Elles reviennent en cas de besoin.",
                        "Moves pages that programs do not use out of RAM. They come back when needed.",
                    ))
                    .clicked()
                {
                    self.worker.run(Op::TrimAll);
                }
                let purge = theme::button(&if narrow {
                    icons::WIND.to_owned()
                } else {
                    format!("{}  {}", icons::WIND, t("Vider le cache", "Purge Standby"))
                })
                .min_size(vec2(0.0, 32.0));
                if ui
                    .add_enabled(idle && v.admin, purge)
                    .on_hover_text(t(
                        "Vide la liste Standby. Windows la compte déjà comme disponible : utile surtout avant un jeu.",
                        "Empties the Standby list. Windows already counts it as available: mostly useful before a game.",
                    ))
                    .on_disabled_hover_text(t("Nécessite le mode administrateur.", "Needs administrator mode."))
                    .clicked()
                {
                    self.worker.run(Op::Purge);
                }
                ui.add_space(4.0);
                ui.spacing_mut().item_spacing.x = 2.0;
                if theme::icon_button(ui, icons::TRAY, theme::MUTED, true, t("Réduire près de l'horloge", "Hide to the tray")) {
                    self.worker.hide_window();
                }
                if theme::icon_button(
                    ui,
                    icons::PICTURE_IN_PICTURE,
                    if v.settings.hud { theme::BLUE } else { theme::MUTED },
                    true,
                    t("Mini-fenêtre toujours visible", "Always-on-top mini window"),
                ) {
                    self.worker.change_settings(|s| s.hud = !s.hud);
                }
                if theme::icon_button(
                    ui,
                    icons::EXPORT,
                    theme::MUTED,
                    !v.is_busy(&Op::Report),
                    t("Enregistrer un rapport sur le Bureau", "Save a report to the Desktop"),
                ) {
                    self.worker.run(Op::Report);
                }
                if theme::icon_button(ui, icons::ARROWS_CLOCKWISE, theme::MUTED, true, t("Tout actualiser", "Refresh all")) {
                    self.worker.refresh_all();
                }
                let (icon, tip) = if v.frozen {
                    (icons::PLAY, t("Reprendre l'affichage en direct", "Resume live display"))
                } else {
                    (icons::PAUSE, t("Figer l'affichage", "Freeze the display"))
                };
                if theme::icon_button(ui, icon, if v.frozen { theme::AMBER } else { theme::MUTED }, true, tip) {
                    self.worker.lock().frozen = !v.frozen;
                }
                ui.add_space(14.0);
                ui.spacing_mut().item_spacing.x = 14.0;
                for (name, percent) in
                    [("CPU", s.cpu), ("COMMIT", health::percent(s.commit, s.commit_limit)), ("RAM", health::percent(s.used(), s.total))]
                {
                    let (rect, _) = ui.allocate_exact_size(vec2(50.0, 34.0), Sense::hover());
                    let p = ui.painter();
                    p.text(rect.left_top(), Align2::LEFT_TOP, name, FontId::new(10.5, theme::semibold()), theme::MUTED);
                    p.text(
                        rect.left_bottom(),
                        Align2::LEFT_BOTTOM,
                        format!("{percent:.0}%"),
                        FontId::monospace(17.0),
                        theme::pressure(percent),
                    );
                }
            });
        });
    }

    fn footer(&mut self, ui: &mut Ui, v: &View) {
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
            let ok = v.last_log.as_ref().is_none_or(|l| l.ok);
            ui.painter().circle_filled(
                rect.center(),
                4.0,
                if !ok {
                    theme::RED
                } else if v.busy.is_empty() {
                    theme::GREEN
                } else {
                    theme::BLUE
                },
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(theme::muted(tf!("Actualisé à {}", "Updated {}", v.updated)).small());
                ui.separator();
                ui.label(
                    RichText::new(tf!("{} rendus cette session", "{} given back this session", f(v.reclaimed)))
                        .small()
                        .color(theme::lighten(theme::GREEN)),
                );
                ui.separator();
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| match &v.last_log {
                    Some(l) => {
                        let color = if l.ok { theme::TEXT } else { theme::lighten(theme::RED) };
                        let text =
                            if l.target.is_empty() { l.text.clone() } else { format!("{}{} {}", l.target, t("\u{a0}:", ":"), l.text) };
                        if theme::clipped(ui, RichText::new(text).small().color(color)).interact(Sense::click()).clicked() {
                            self.tab = Tab::Journal;
                        }
                    }
                    None => drop(ui.label(theme::muted(t("Prêt.", "Ready.")).small())),
                });
            });
        });
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        if !self.window_ready {
            if let Some(handle) = win::dark_title_bar(TITLE) {
                self.worker.set_window(handle);
                self.window_ready = true;
            }
        }
        if self.window_ready && self.hide_until.is_some_and(|t| std::time::Instant::now() < t) {
            self.worker.hide_window();
            ctx.request_repaint();
        }
        if ctx.input(|i| i.viewport().close_requested()) && self.worker.lock().settings.close_to_tray && self.window_ready {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.worker.hide_window();
        }
        let v = self.view(ctx);
        self.worker.watch_ports(self.tab == Tab::DevTools);

        let side = Frame::new().fill(theme::SIDE).inner_margin(Margin { left: 12, right: 12, top: 14, bottom: 12 });
        SidePanel::left("nav").exact_width(218.0).resizable(false).frame(side).show(ctx, |ui| self.sidebar(ui, &v));
        TopBottomPanel::bottom("footer")
            .frame(Frame::new().fill(theme::SIDE).inner_margin(Margin::symmetric(16, 5)))
            .show(ctx, |ui| self.footer(ui, &v));
        TopBottomPanel::top("top")
            .show_separator_line(false)
            .frame(Frame::new().fill(theme::CANVAS).inner_margin(Margin { left: 18, right: 18, top: 13, bottom: 7 }))
            .show(ctx, |ui| self.top_bar(ui, &v));
        CentralPanel::default()
            .frame(Frame::new().fill(theme::CANVAS).inner_margin(Margin { left: 18, right: 18, top: 5, bottom: 12 }))
            .show(ctx, |ui| {
                if !v.snapshot.ready {
                    ui.centered_and_justified(|ui| ui.spinner());
                    return;
                }
                match self.tab {
                    Tab::Dashboard => self.dashboard(ui, &v),
                    Tab::Apps => self.apps(ui, &v),
                    Tab::Processes => self.processes(ui, &v),
                    Tab::Services => self.services(ui, &v),
                    Tab::Startup => self.startup(ui, &v),
                    Tab::Cleaning => self.cleaning(ui, &v),
                    Tab::History => self.history(ui, &v),
                    Tab::PcHealth => self.pc_health(ui, &v),
                    Tab::Automation => self.automation(ui, &v),
                    Tab::DevTools => self.devtools(ui, &v),
                    Tab::Security => self.security(ui, &v),
                    Tab::Journal => self.journal(ui, &v),
                }
            });
        self.dialogs(ctx, &v);
        panel::show(ctx, &self.worker);
        if v.settings.hud {
            hud::show(ctx, &self.worker, v.settings.hud_position);
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        let _ = config::save_settings(&self.worker.lock().settings);
        self.worker.shutdown();
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        theme::CANVAS.to_normalized_gamma_f32()
    }
}
