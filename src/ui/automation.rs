use super::dialogs::Dialog;
use super::{icons, theme, App, View};
use crate::automation::{Config, Status};
use crate::catalog;
use crate::config;
use crate::i18n::t;
use crate::leak::Verdict;
use crate::metrics::format_bytes as f;
use crate::worker::{Op, Plan, Target, Topic};
use eframe::egui::*;
use egui_extras::{Column, TableBuilder};
use std::collections::BTreeSet;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Profiles,
    Watchdog,
    Leaks,
}

pub struct State {
    pub page: Page,
    /// Edited here, handed to the worker once the user lets go of the control.
    draft: Config,
    saved: Config,
    rising_only: bool,
}

impl State {
    pub fn new(config: Config) -> Self {
        Self { page: Page::Profiles, draft: config.clone(), saved: config, rising_only: false }
    }
}

/// Plain-language summary of a profile.
pub fn describe(p: &Plan) -> String {
    let services = |set: &BTreeSet<String>, words: &[String]| {
        catalog::SERVICE_GROUPS
            .iter()
            .filter(|g| set.contains(g.key))
            .map(|g| g.label.to_owned())
            .chain(words.iter().cloned())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let apps = |set: &BTreeSet<String>, names: &[String]| {
        catalog::apps()
            .iter()
            .filter(|a| set.contains(a.key))
            .map(|a| a.label.to_owned())
            .chain(names.iter().cloned())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let memory = [(p.trim, t("alléger la RAM", "trim RAM")), (p.purge, t("vider le cache", "purge Standby"))];
    let lines = [
        (t("Arrête", "Stops"), services(&p.stop_groups, &p.stop_keywords)),
        (t("Démarre", "Starts"), services(&p.start_groups, &p.start_keywords)),
        (t("Ferme", "Closes"), apps(&p.close_apps, &p.close)),
        (t("Ouvre", "Opens"), apps(&p.start_apps, &[])),
        (t("Force l'arrêt", "Kills"), p.kill.join(", ")),
        (t("Mode éco", "Eco"), p.eco.join(", ")),
        (t("Priorité normale", "Normal priority"), p.normal.join(", ")),
        (t("Mémoire", "Memory"), memory.iter().filter(|m| m.0).map(|m| m.1).collect::<Vec<_>>().join(", ")),
    ];
    let out: Vec<String> = lines.iter().filter(|l| !l.1.is_empty()).map(|l| format!("{}{} {}", l.0, t("\u{a0}:", ":"), l.1)).collect();
    if out.is_empty() {
        t("Ce profil ne change encore rien.", "This profile changes nothing yet.").into()
    } else {
        out.join("\n")
    }
}

fn profile_icon(name: &str) -> (&'static str, Color32) {
    let n = name.to_lowercase();
    let has = |l: &[&str]| l.iter().any(|x| n.contains(x));
    if has(&["game", "gaming", "jeu"]) {
        (icons::GAME_CONTROLLER, theme::PINK)
    } else if has(&["db", "base", "sql", "data"]) {
        (icons::DATABASE, theme::VIOLET)
    } else if has(&["meet", "réunion", "reunion", "visio"]) {
        (icons::VIDEO_CAMERA, theme::CYAN)
    } else if has(&["cod", "dev", "web"]) {
        (icons::CODE, theme::BLUE)
    } else {
        (icons::LIGHTNING, theme::AMBER)
    }
}

impl App {
    pub(super) fn automation(&mut self, ui: &mut Ui, v: &View) {
        ui.horizontal(|ui| {
            theme::chips(
                ui,
                &mut self.automation.page,
                &[
                    (Page::Profiles, t("Profils de travail", "Workspace profiles")),
                    (Page::Watchdog, t("Allègement automatique", "Auto-trim watchdog")),
                    (Page::Leaks, t("Détecteur de fuites", "Leak watcher")),
                ],
            )
        });
        ui.add_space(4.0);
        match self.automation.page {
            Page::Profiles => self.profile_cards(ui, v),
            Page::Watchdog => self.watchdog(ui, v),
            Page::Leaks => self.leaks(ui, v),
        }
        // Not on every pixel of a slider: once it is released.
        let editing = ui.ctx().is_using_pointer() || ui.ctx().wants_keyboard_input();
        let st = &mut self.automation;
        if !editing && st.draft != st.saved {
            st.saved = st.draft.clone();
            self.worker.lock().automation = st.draft.clone();
            if let Err(e) = config::save_automation(&st.draft) {
                self.worker.log(Topic::Automation, false, "", e, 0);
            }
        }
    }

    fn profile_cards(&mut self, ui: &mut Ui, v: &View) {
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = theme::GAP;
            let idle = !v.busy.contains("plan");
            for (row, pair) in v.profiles.chunks(2).enumerate() {
                theme::split(ui, &[1.0, 1.0], |ui, i| {
                    let Some(p) = pair.get(i) else { return };
                    let plan = Plan::from_profile(p);
                    let (icon, color) = profile_icon(&p.name);
                    theme::card(ui, |ui| {
                        ui.set_min_height(192.0);
                        ui.horizontal(|ui| {
                            let (rect, _) = ui.allocate_exact_size(Vec2::splat(38.0), Sense::hover());
                            ui.painter().rect_filled(rect, 10.0, theme::tint(color, 45));
                            ui.painter().text(
                                rect.center(),
                                Align2::CENTER_CENTER,
                                icon,
                                FontId::proportional(22.0),
                                theme::lighten(color),
                            );
                            ui.label(theme::bold(&p.name).size(16.0));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let run = theme::primary(&format!("{}  {}", icons::PLAY, t("Activer", "Run")), theme::BLUE);
                                if ui.add_enabled(idle, run).clicked() {
                                    self.run_plan(v, plan.clone());
                                }
                                if theme::icon_button(ui, icons::PENCIL_SIMPLE, theme::MUTED, true, t("Modifier", "Edit")) {
                                    self.dialog = Some(Dialog::Profiles { list: v.profiles.clone(), selected: row * 2 + i });
                                }
                            });
                        });
                        for l in describe(&plan).lines() {
                            ui.add(Label::new(theme::muted(l).size(13.0)).wrap());
                        }
                    });
                });
            }
            if ui.button(format!("{}  {}", icons::PLUS, t("Créer ou gérer les profils", "Create or manage profiles"))).clicked() {
                self.dialog = Some(Dialog::Profiles { list: v.profiles.clone(), selected: 0 });
            }
        });
    }

    fn watchdog(&mut self, ui: &mut Ui, v: &View) {
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let (text, color, note) = match v.watchdog {
                Status::Off => (t("ARRÊTÉ", "OFF"), theme::MUTED, t("L'allègement automatique est désactivé.", "Auto-trim is disabled.").to_owned()),
                Status::Armed => (t("EN VEILLE", "ARMED"), theme::GREEN, t("Prêt à agir si la mémoire dépasse tes seuils.", "Ready to act when memory goes over your limits.").to_owned()),
                Status::Cooldown(s) => (t("PAUSE", "COOLDOWN"), theme::AMBER, tf!("Vient d'agir. Prochaine vérification dans {s} s.", "Just acted. Next check in {s} s.")),
            };
            theme::split(ui, &[1.3, 1.0], |ui, i| {
                let c = &mut self.automation.draft;
                theme::card(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 10.0;
                    if i == 1 {
                        theme::heading(ui, icons::EYE, t("État", "Status"), "");
                        ui.horizontal(|ui| {
                            theme::badge(ui, text, color);
                            ui.label(theme::muted(note.as_str()));
                        });
                        let front = if v.foreground.is_empty() { "\u{2014}" } else { &v.foreground };
                        ui.label(tf!("Fenêtre active, jamais touchée : {front}", "Active window, never touched: {front}"));
                        ui.add(Label::new(theme::muted(t(
                            "L'allègement libère la RAM tout de suite, mais un programme reprend ce dont il a besoin. Pour un gain durable, ferme-le ou arrête la base.",
                            "Trimming frees RAM at once, but a program takes back what it needs. For a lasting gain, close it or stop the database.",
                        )).small()).wrap());
                        if ui.add_enabled(!v.busy.contains("memory"), theme::colored(t("Tester maintenant", "Test now"), theme::BLUE)).clicked() {
                            self.worker.run(Op::TestWatchdog);
                        }
                        return;
                    }
                    ui.horizontal(|ui| {
                        theme::heading(ui, icons::ROBOT, t("Allègement automatique", "Auto-trim"), "");
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if theme::switch(ui, c.enabled, true).clicked() {
                                c.enabled = !c.enabled;
                            }
                        });
                    });
                    let wide = |ui: &mut Ui, text: &str, value: &mut u32, range: std::ops::RangeInclusive<u32>, unit: &str| {
                        ui.horizontal(|ui| {
                            theme::clipped_to(ui, text, 240.0);
                            ui.spacing_mut().slider_width = (ui.available_width() - 90.0).max(80.0);
                            ui.add(Slider::new(value, range).suffix(unit));
                        });
                    };
                    wide(ui, t("Agir si la RAM dépasse", "Act when RAM goes over"), &mut c.ram, 70..=95, " %");
                    wide(ui, t("Agir si le commit dépasse", "Act when commit goes over"), &mut c.commit, 65..=90, " %");
                    wide(ui, t("Attendre entre deux passages", "Wait between two runs"), &mut c.cooldown_minutes, 1..=30, " min");
                    theme::check(ui, &mut c.purge, t("Vider aussi le cache Standby", "Also purge the Standby list"));
                    ui.label(t("Programmes à ne jamais alléger, séparés par des virgules :", "Programs never to trim, separated by commas:"));
                    ui.add(TextEdit::singleline(&mut c.exclude).desired_width(f32::INFINITY).margin(Margin::symmetric(9, 6)));
                    ui.label(theme::muted(t("La fenêtre active, les bases de données et Windows sont toujours exclus.", "The active window, databases and Windows itself are always excluded.")).small());
                });
            });
        });
    }

    fn leaks(&mut self, ui: &mut Ui, v: &View) {
        ui.horizontal(|ui| {
            let st = &mut self.automation;
            ui.label(t("Durée observée", "Window"));
            for m in [10, 15, 20, 30] {
                if theme::chip(ui, st.draft.leak_window == m, &format!("{m} min")) {
                    st.draft.leak_window = m;
                }
            }
            ui.add_space(10.0);
            ui.label(t("Alerte à partir de", "Alert from"));
            ui.add(DragValue::new(&mut st.draft.leak_threshold).range(5..=50).suffix(t(" Mo/min", " MB/min")));
            theme::check(ui, &mut st.rising_only, t("Seulement ce qui monte", "Rising only"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button(format!("{}  {}", icons::ARROW_COUNTER_CLOCKWISE, t("Recommencer", "Reset history"))).clicked() {
                    self.worker.lock().reset_leaks = true;
                    self.worker.refresh_all();
                }
            });
        });
        ui.label(
            theme::muted(t(
                "Une vraie fuite monte de façon régulière. La régularité (R²) vaut 1 pour une droite parfaite.",
                "A real leak climbs steadily. Steadiness (R²) is 1 for a perfect line.",
            ))
            .small(),
        );
        let rows: Vec<_> = v.leaks.iter().filter(|l| !self.automation.rising_only || (l.slope > 0.5 && l.delta > 0.0)).collect();
        theme::card(ui, |ui| {
            if rows.is_empty() {
                theme::empty(ui, icons::TREND_UP, t("Rien ne monte pour l'instant.", "Nothing is rising for now."));
                return;
            }
            TableBuilder::new(ui)
                .striped(true)
                .auto_shrink(false)
                .min_scrolled_height(0.0)
                .cell_layout(Layout::left_to_right(Align::Center))
                .column(Column::remainder().at_least(200.0).clip(true))
                .column(Column::exact(120.0))
                .column(Column::exact(110.0))
                .column(Column::exact(100.0))
                .column(Column::exact(80.0))
                .column(Column::exact(90.0))
                .column(Column::exact(90.0))
                .column(Column::exact(80.0))
                .column(Column::exact(92.0))
                .header(24.0, |mut h| {
                    theme::header(
                        &mut h,
                        &[
                            (t("Programme", "Program"), false),
                            (t("Verdict", "Verdict"), false),
                            (t("Pente", "Slope"), true),
                            (t("Évolution", "Net change"), true),
                            ("R²", true),
                            ("RAM", true),
                            ("Commit", true),
                            (t("Observé", "Observed"), true),
                            ("", false),
                        ],
                    )
                })
                .body(|body| {
                    body.rows(theme::ROW, rows.len(), |mut row| {
                        let l = rows[row.index()];
                        let (text, color) = match l.verdict {
                            Verdict::Leaking => (t("FUITE", "LEAKING"), theme::RED),
                            Verdict::Watch => (t("À SURVEILLER", "WATCH"), theme::AMBER),
                            Verdict::Ok => ("OK", theme::GREEN),
                            Verdict::Warming => (t("MESURE...", "WARMING"), theme::MUTED),
                        };
                        row.col(|ui| {
                            self.app_icon(ui, &l.key, &l.name, theme::BLUE);
                            theme::clipped(ui, &l.name);
                        });
                        row.col(|ui| drop(theme::badge(ui, text, color)));
                        let quiet = l.verdict == Verdict::Warming;
                        let unit = t("Mo", "MB");
                        row.col(|ui| {
                            theme::figure(ui, theme::decimal(format!("{:+.1} {unit}/min", l.slope)), quiet || l.slope.abs() < 1.0)
                        });
                        row.col(|ui| theme::figure(ui, format!("{:+.0} {unit}", l.delta), quiet || l.delta.abs() < 1.0));
                        row.col(|ui| theme::figure(ui, theme::decimal(format!("{:.2}", l.r2)), quiet));
                        row.col(|ui| theme::figure(ui, f(l.ram), l.on_commit));
                        row.col(|ui| theme::figure(ui, f(l.commit), !l.on_commit));
                        row.col(|ui| theme::figure(ui, format!("{:.0} min", l.minutes), true));
                        row.col(|ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            let target = Target::Group(l.key.clone());
                            if theme::icon_button(ui, icons::MAGNIFYING_GLASS, theme::MUTED, true, t("Inspecter", "Inspect")) {
                                self.open_process(&l.key);
                            }
                            if theme::icon_button(ui, icons::LEAF, theme::MUTED, true, t("Mode éco", "Eco mode")) {
                                self.worker.run(Op::Eco(target.clone(), l.name.clone(), true));
                            }
                            if theme::icon_button(ui, icons::BROOM, theme::MUTED, true, t("Alléger", "Trim")) {
                                self.worker.run(Op::Trim(target, l.name.clone()));
                            }
                        });
                    })
                });
        });
    }
}
