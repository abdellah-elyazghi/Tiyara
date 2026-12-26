use super::dialogs::Dialog;
use super::services::{mode_menu, service_switch, state_badge};
use super::{icons, theme, App, View};
use crate::catalog;
use crate::i18n::t;
use crate::metrics::format_bytes as f;
use crate::services::{Service, State};
use crate::worker::{Op, Plan, Target};
use eframe::egui::*;
use egui_extras::{Column, TableBuilder};

impl App {
    pub(super) fn apps(&mut self, ui: &mut Ui, v: &View) {
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = theme::GAP;
            self.quick_bar(ui, v);
            self.database_table(ui, v);
            self.app_table(ui, v);
        });
    }

    /// Runs a plan, or explains what it needs first.
    pub(super) fn run_plan(&mut self, v: &View, plan: Plan) {
        if !v.admin && plan.needs_admin(&v.snapshot) {
            self.dialog = Some(Dialog::NeedAdmin(plan));
        } else {
            self.worker.run(Op::Run(plan));
        }
    }

    fn quick_bar(&mut self, ui: &mut Ui, v: &View) {
        ui.horizontal_wrapped(|ui| {
            let idle = !v.busy.contains("plan");
            for (icon, text, tip, plan) in [
                (
                    icons::CODE,
                    t("Dev web : arrêter les bases", "Web Dev: stop databases"),
                    t("Arrête les bases et les passe en Manuel.", "Stops the databases and sets them to Manual."),
                    Plan::databases(false, true),
                ),
                (
                    icons::DATABASE,
                    t("Démarrer toutes les bases", "Start all databases"),
                    t("Démarre chaque base installée.", "Starts every installed database."),
                    Plan::databases(true, false),
                ),
                (
                    icons::X,
                    t("Fermer les applis inutiles", "Close idle bloat"),
                    t("Ferme Steam, Discord, WhatsApp, Gemini et uTorrent.", "Closes Steam, Discord, WhatsApp, Gemini and uTorrent."),
                    Plan::close_bloat(),
                ),
            ] {
                let b = theme::button(&format!("{icon}  {text}")).min_size(vec2(0.0, 34.0));
                if ui.add_enabled(idle, b).on_hover_text(tip).clicked() {
                    self.run_plan(v, plan);
                }
            }
            for p in &v.profiles {
                let b = theme::colored(&format!("{}  {}", icons::PLAY, p.name), theme::BLUE).min_size(vec2(0.0, 34.0));
                if ui.add_enabled(idle, b).on_hover_text(super::automation::describe(&Plan::from_profile(p))).clicked() {
                    self.run_plan(v, Plan::from_profile(p));
                }
            }
        });
    }

    fn database_table(&mut self, ui: &mut Ui, v: &View) {
        let mut rows: Vec<&Service> = v.snapshot.services.iter().filter(|s| s.group.is_some()).collect();
        // Fixed order: a row must never move under the mouse just before a click.
        rows.sort_by_key(|s| catalog::SERVICE_GROUPS.iter().position(|g| s.group.is_some_and(|x| x.key == g.key)));
        let on = rows.iter().filter(|s| s.state == State::Running);
        let (count, commit) = on.fold((0, 0), |t, s| (t.0 + 1, t.1 + s.commit));
        theme::card(ui, |ui| {
            theme::heading(
                ui,
                icons::DATABASE,
                t("Bases de données et services dev", "Database & dev services"),
                &tf!("{count} en marche, {} réservés", "{count} running, {} committed", f(commit)),
            );
            if rows.is_empty() {
                theme::empty(ui, icons::DATABASE, t("Aucun service connu n'est installé.", "No known service is installed."));
                return;
            }
            let max = rows.iter().map(|s| s.commit.max(s.ws)).max().unwrap_or(1);
            ui.push_id("db", |ui| {
                TableBuilder::new(ui)
                    .striped(true)
                    .vscroll(false)
                    .cell_layout(Layout::left_to_right(Align::Center))
                    .column(Column::exact(170.0).clip(true))
                    .column(Column::remainder().at_least(150.0).clip(true))
                    .column(Column::exact(96.0))
                    .column(Column::exact(110.0))
                    .column(Column::exact(110.0))
                    .column(Column::exact(122.0))
                    .column(Column::exact(48.0))
                    .header(24.0, |mut h| {
                        theme::header(
                            &mut h,
                            &[
                                (t("Produit", "Product"), false),
                                (t("Service", "Service"), false),
                                (t("État", "Status"), false),
                                ("RAM", true),
                                ("Commit", true),
                                (t("Démarrage", "Start mode"), false),
                                ("", false),
                            ],
                        )
                    })
                    .body(|body| {
                        body.rows(theme::ROW, rows.len(), |mut row| {
                            let s = rows[row.index()];
                            let on = s.state != State::Stopped;
                            row.col(|ui| drop(theme::clipped(ui, theme::bold(s.group.map_or("", |g| g.label)))));
                            row.col(|ui| drop(theme::clipped(ui, theme::muted(&s.name)).on_hover_text(&s.display)));
                            row.col(|ui| state_badge(ui, s.state));
                            row.col(|ui| theme::memory(ui, on.then_some(s.ws), max, theme::BLUE));
                            row.col(|ui| theme::memory(ui, on.then_some(s.commit), max, theme::VIOLET));
                            row.col(|ui| mode_menu(ui, v, &self.worker, s));
                            row.col(|ui| service_switch(ui, v, &self.worker, &mut self.dialog, s));
                        })
                    });
            });
        });
    }

    fn app_table(&mut self, ui: &mut Ui, v: &View) {
        let mut rows: Vec<_> = catalog::apps().into_iter().map(|a| (a, v.snapshot.app_usage(a))).collect();
        // Apps that are neither running nor known on this PC would only be noise.
        rows.retain(|(a, u)| {
            u.count > 0
                || v.saved_apps.contains_key(a.key)
                || catalog::is_custom(a.key)
                || (a.launchable && !a.paths.is_empty() && self.installed(a))
        });
        rows.sort_by_key(|(_, u)| u.count == 0);
        let on = rows.iter().filter(|r| r.1.count > 0).count();
        let commit = rows.iter().map(|r| r.1.commit).sum();
        theme::card(ui, |ui| {
            theme::heading(
                ui,
                icons::APP_WINDOW,
                t("Applis suivies", "Tracked desktop apps"),
                &tf!(
                    "{on} ouvertes, {} réservés. Ajoutes-en depuis l'onglet Processus.",
                    "{on} open, {} committed. Add more from the Processes tab.",
                    f(commit)
                ),
            );
            let max = rows.iter().map(|(_, u)| u.commit.max(u.ws)).max().unwrap_or(1);
            ui.push_id("apps", |ui| {
                TableBuilder::new(ui)
                    .striped(true)
                    .vscroll(false)
                    .cell_layout(Layout::left_to_right(Align::Center))
                    .column(Column::remainder().at_least(200.0).clip(true))
                    .column(Column::exact(96.0))
                    .column(Column::exact(110.0))
                    .column(Column::exact(110.0))
                    .column(Column::exact(70.0))
                    .column(Column::exact(114.0))
                    .column(Column::exact(48.0))
                    .header(24.0, |mut h| {
                        theme::header(
                            &mut h,
                            &[
                                (t("Application", "Application"), false),
                                (t("État", "Status"), false),
                                ("RAM", true),
                                ("Commit", true),
                                ("CPU", true),
                                ("", false),
                                ("", false),
                            ],
                        )
                    })
                    .body(|body| {
                        body.rows(theme::ROW, rows.len(), |mut row| {
                            let (app, u) = &rows[row.index()];
                            let on = u.count > 0;
                            row.col(|ui| {
                                self.app_icon(
                                    ui,
                                    app.names.iter().find(|n| self.icons.contains_key(**n)).unwrap_or(&app.names[0]),
                                    app.label,
                                    theme::PINK,
                                );
                                let r = theme::clipped(ui, app.label);
                                if let Some(s) = v.saved_apps.get(app.key) {
                                    r.on_hover_text(&s.path);
                                }
                            });
                            row.col(|ui| {
                                if on {
                                    theme::badge(ui, &format!("{} · {}", t("OUVERT", "ON"), u.count), theme::GREEN);
                                } else {
                                    theme::badge(ui, t("FERMÉ", "OFF"), theme::MUTED);
                                }
                            });
                            row.col(|ui| theme::memory(ui, on.then_some(u.ws), max, theme::BLUE));
                            row.col(|ui| theme::memory(ui, on.then_some(u.commit), max, theme::VIOLET));
                            row.col(|ui| theme::figure(ui, if on { theme::percent(u.cpu) } else { "\u{2014}".into() }, u.cpu < 0.1));
                            row.col(|ui| {
                                ui.spacing_mut().item_spacing.x = 2.0;
                                let free = !v.is_busy(&Op::KillApp(app));
                                if on {
                                    if theme::icon_button(ui, icons::BROOM, theme::MUTED, free, t("Alléger", "Trim")) {
                                        for n in app.names {
                                            self.worker.run(Op::Trim(Target::Group((*n).into()), app.label.into()));
                                        }
                                    }
                                    if theme::icon_button(ui, icons::MAGNIFYING_GLASS, theme::MUTED, true, t("Inspecter", "Inspect")) {
                                        let name = app
                                            .names
                                            .iter()
                                            .find(|n| v.snapshot.groups.iter().any(|g| g.key == **n))
                                            .unwrap_or(&app.names[0]);
                                        self.open_process(name);
                                    }
                                    if theme::icon_button(ui, icons::SKULL, theme::RED, free, t("Forcer l'arrêt", "Kill")) {
                                        let extra = if app.key == "webview2" {
                                            t(
                                                "\n\nWebView2 est partagé : Teams, WhatsApp et d'autres peuvent s'arrêter.",
                                                "\n\nWebView2 is shared: Teams, WhatsApp and others may stop working.",
                                            )
                                        } else {
                                            ""
                                        };
                                        self.dialog = Some(Dialog::kill(app.label, u.count, extra, Op::KillApp(app)));
                                    }
                                }
                                if catalog::is_custom(app.key)
                                    && theme::icon_button(ui, icons::TRASH, theme::MUTED, true, t("Ne plus suivre", "Stop tracking"))
                                {
                                    catalog::untrack(app.key);
                                    self.worker.change_settings(|s| s.custom_apps.retain(|a| a.key != app.key));
                                }
                            });
                            row.col(|ui| {
                                if v.is_busy(&Op::CloseApp(app)) {
                                    ui.spinner();
                                    return;
                                }
                                if !on && !app.launchable {
                                    ui.label(RichText::new(icons::INFO).color(theme::MUTED))
                                        .on_hover_text(t("Lancé par une autre application.", "Started by another app."));
                                    return;
                                }
                                let tip = if on {
                                    t("Fermer, comme avec la croix", "Close, like clicking the X")
                                } else {
                                    t("Ouvrir", "Turn ON")
                                };
                                if theme::switch(ui, on, true).on_hover_text(tip).clicked() {
                                    self.worker.run(if on { Op::CloseApp(app) } else { Op::LaunchApp(app) });
                                }
                            });
                        })
                    });
            });
        });
    }

    /// Looks for the usual install paths, once per app.
    fn installed(&mut self, app: &'static catalog::TrackedApp) -> bool {
        *self.found.entry(app.key).or_insert_with(|| app.paths.iter().any(|p| std::path::Path::new(&crate::win::expand_env(p)).is_file()))
    }
}
