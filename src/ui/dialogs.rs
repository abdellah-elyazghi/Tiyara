use super::{icons, theme, App, View};
use crate::catalog::{self, Kind};
use crate::config::{self, Profile, Toggle, TrayMetric};
use crate::i18n::t;
use crate::metrics::format_bytes as f;
use crate::services::State;
use crate::worker::{Op, Plan, Topic};
use eframe::egui::*;
use std::collections::{BTreeMap, BTreeSet};

pub enum Dialog {
    Confirm {
        title: String,
        text: String,
        button: &'static str,
        op: Op,
    },
    FreeMax(Plan),
    /// A plan that touches services, started without admin rights.
    NeedAdmin(Plan),
    Profiles {
        list: Vec<Profile>,
        selected: usize,
    },
    Settings,
    /// First launch.
    Welcome,
}

impl Dialog {
    pub fn confirm(title: String, text: String, button: &'static str, op: Op) -> Self {
        Dialog::Confirm { title, text, button, op }
    }

    pub fn kill(name: &str, count: usize, extra: &str, op: Op) -> Self {
        Self::confirm(
            tf!("Forcer l'arrêt de {name} ?", "Kill {name}?"),
            tf!(
                "{count} processus vont s'arrêter net. Le travail non enregistré sera perdu.{extra}",
                "{count} process(es) will end at once. Unsaved work is lost.{extra}"
            ),
            t("Forcer l'arrêt", "Kill"),
            op,
        )
    }
}

enum Outcome {
    Open,
    Close,
    Run(Op),
    Relaunch,
    Save(Vec<Profile>),
}

impl App {
    pub(super) fn dialogs(&mut self, ctx: &Context, v: &View) {
        let Some(mut dialog) = self.dialog.take() else { return };
        let frame = Frame::popup(&ctx.style()).fill(theme::CARD).corner_radius(14).inner_margin(20);
        let modal = Modal::new(Id::new("dialog")).frame(frame).show(ctx, |ui| match &mut dialog {
            Dialog::Confirm { title, text, button, op } => {
                ui.set_width(430.0);
                ui.heading(title.as_str());
                ui.add(Label::new(theme::muted(text.as_str())).wrap());
                ui.add_space(10.0);
                buttons(ui, button, theme::RED, true, || Outcome::Run(op.clone()))
            }
            Dialog::FreeMax(plan) => free_max(ui, v, plan),
            Dialog::NeedAdmin(plan) => {
                ui.set_width(460.0);
                ui.heading(tf!("{} : mode administrateur nécessaire", "{}: administrator mode needed", plan.title));
                ui.add(Label::new(theme::muted(t(
                    "Windows réserve les services et le cache Standby aux administrateurs. Relance Tiyara en admin, puis recommence. Tu peux aussi appliquer seulement le reste.",
                    "Windows reserves services and the Standby cache to administrators. Relaunch Tiyara as admin, then try again. You can also apply only the rest.",
                ))).wrap());
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    let mut o = Outcome::Open;
                    if ui.add(theme::primary(t("Relancer en admin", "Relaunch as Admin"), theme::BLUE)).clicked() {
                        o = Outcome::Relaunch;
                    }
                    if ui.button(t("Appliquer le reste", "Apply the rest")).clicked() {
                        o = Outcome::Run(Op::Run(plan.clone().without_admin()));
                    }
                    if ui.button(t("Annuler", "Cancel")).clicked() {
                        o = Outcome::Close;
                    }
                    o
                }).inner
            }
            Dialog::Profiles { list, selected } => profiles(ui, list, selected),
            Dialog::Settings => self.settings(ui, v),
            Dialog::Welcome => self.welcome(ui, v),
        });
        let dismissed = modal.should_close();
        match modal.inner {
            Outcome::Open if !dismissed => self.dialog = Some(dialog),
            Outcome::Open | Outcome::Close => {
                if matches!(dialog, Dialog::Welcome) {
                    self.worker.change_settings(|s| s.welcomed = true);
                }
            }
            Outcome::Run(op) => self.worker.run(op),
            Outcome::Relaunch => self.relaunch(ctx),
            Outcome::Save(list) => {
                match config::save_profiles(&list) {
                    Ok(()) => self.worker.log(Topic::Automation, true, t("Profils", "Profiles"), t("Enregistrés.", "Saved.").into(), 0),
                    Err(e) => self.worker.log(Topic::Automation, false, t("Profils", "Profiles"), e, 0),
                }
                self.worker.lock().profiles = list;
            }
        }
    }

    fn welcome(&self, ui: &mut Ui, v: &View) -> Outcome {
        ui.set_width(470.0);
        ui.horizontal(|ui| {
            theme::logo(ui, 64.0);
            ui.vertical(|ui| {
                ui.add_space(8.0);
                ui.label(theme::bold(t("Bienvenue dans Tiyara", "Welcome to Tiyara")).size(22.0));
                ui.label(theme::muted(t("Pour que ton PC file comme un avion.", "To make your PC fly like a plane.")));
            });
        });
        ui.add_space(10.0);
        ui.add(
            Label::new(t(
                "Veux-tu que Tiyara démarre avec Windows, caché près de l'horloge ?",
                "Should Tiyara start with Windows, hidden near the clock?",
            ))
            .wrap(),
        );
        ui.add(Label::new(theme::muted(t(
            "Il s'installe dans Program Files et crée une tâche planifiée. Ensuite, Windows ne te demandera plus d'autorisation. Tu peux l'annuler dans les réglages.",
            "It installs itself in Program Files and creates a scheduled task. After that, Windows no longer asks for permission. You can undo this in the settings.",
        )).small()).wrap());
        ui.add_space(12.0);
        let mut o = Outcome::Open;
        ui.horizontal(|ui| {
            let yes = theme::primary(t("Oui, démarrer avec Windows", "Yes, start with Windows"), theme::PINK).min_size(vec2(0.0, 34.0));
            if ui
                .add_enabled(v.admin, yes)
                .on_disabled_hover_text(t("Nécessite le mode administrateur.", "Needs administrator mode."))
                .clicked()
            {
                self.worker.run(Op::Autostart(true));
                o = Outcome::Close;
            }
            if ui.add(theme::button(t("Plus tard", "Later")).min_size(vec2(0.0, 34.0))).clicked() {
                o = Outcome::Close;
            }
        });
        o
    }

    fn settings(&self, ui: &mut Ui, v: &View) -> Outcome {
        ui.set_width(500.0);
        ui.heading(t("Réglages", "Settings"));
        ui.add_space(4.0);
        let mut s = v.settings.clone();
        let line = |ui: &mut Ui, on: &mut bool, text: &str, note: &str| {
            ui.horizontal(|ui| {
                if theme::switch(ui, *on, ui.is_enabled()).clicked() {
                    *on = !*on;
                }
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.label(text);
                    ui.add(Label::new(theme::muted(note).small()).wrap());
                });
            });
            ui.add_space(4.0);
        };
        let mut auto = v.autostart.unwrap_or(false);
        ui.add_enabled_ui(v.admin && v.autostart.is_some() && !v.busy.contains("autostart"), |ui| {
            line(
                ui,
                &mut auto,
                t("Démarrer avec Windows", "Start with Windows"),
                t("Caché près de l'horloge, et sans demande d'autorisation.", "Hidden near the clock, and without any permission prompt."),
            );
        });
        if auto != v.autostart.unwrap_or(false) {
            self.worker.run(Op::Autostart(auto));
        }
        line(
            ui,
            &mut s.always_admin,
            t("Toujours ouvrir en administrateur", "Always open as administrator"),
            t(
                "Windows demande une confirmation, sauf si Tiyara démarre avec Windows.",
                "Windows asks for confirmation, unless Tiyara starts with Windows.",
            ),
        );
        line(
            ui,
            &mut s.close_to_tray,
            t("La croix réduit près de l'horloge", "Closing hides to the tray"),
            t(
                "Tiyara continue de surveiller. Clic droit sur l'icône pour quitter.",
                "Tiyara keeps watching. Right-click the icon to quit.",
            ),
        );
        line(
            ui,
            &mut s.hud,
            t("Mini-fenêtre toujours visible", "Always-on-top mini window"),
            t("RAM et commit dans un coin de l'écran.", "RAM and commit in a corner of the screen."),
        );
        line(
            ui,
            &mut s.hotkeys,
            t("Raccourcis clavier", "Keyboard shortcuts"),
            t(
                "Ctrl+Alt+R : alléger la RAM.  Ctrl+Alt+T : ouvrir Tiyara.  Ctrl+Alt+P : petit panneau.",
                "Ctrl+Alt+R: trim RAM.  Ctrl+Alt+T: open Tiyara.  Ctrl+Alt+P: small panel.",
            ),
        );
        ui.horizontal(|ui| {
            ui.label(t("Icône près de l'horloge", "Icon near the clock"));
            theme::chips(ui, &mut s.tray, &[(TrayMetric::Ram, "RAM"), (TrayMetric::Commit, "Commit"), (TrayMetric::Cpu, "CPU")]);
        });
        ui.add_space(6.0);
        line(
            ui,
            &mut s.notify,
            t("Notifications Windows", "Windows notifications"),
            t("Prévient quand la mémoire se remplit ou qu'un programme fuit.", "Warns when memory fills up or a program leaks."),
        );
        ui.add_enabled_ui(s.notify, |ui| {
            Grid::new("limits").num_columns(2).spacing([14.0, 6.0]).show(ui, |ui| {
                ui.label(t("Prévenir si la RAM atteint", "Warn when RAM reaches"));
                ui.add(Slider::new(&mut s.notify_ram, 70..=98).suffix(" %"));
                ui.end_row();
                ui.label(t("Prévenir si le commit atteint", "Warn when commit reaches"));
                ui.add(Slider::new(&mut s.notify_commit, 60..=98).suffix(" %"));
                ui.end_row();
            });
        });
        ui.add_space(10.0);
        if s != v.settings {
            // Written to disk on exit and by any other change of settings.
            let done = !ui.ctx().is_using_pointer();
            if done {
                self.worker.change_settings(|x| *x = s)
            } else {
                self.worker.lock().settings = s
            }
        }
        ui.horizontal(|ui| {
            let mut o = Outcome::Open;
            if ui.add(theme::primary(t("Terminé", "Done"), theme::BLUE)).clicked() {
                o = Outcome::Close;
            }
            if ui.button(format!("{}  {}", icons::PLUS, t("Raccourci sur le Bureau", "Desktop shortcut"))).clicked() {
                self.worker.run(Op::Shortcut);
            }
            o
        })
        .inner
    }
}

fn buttons(ui: &mut Ui, text: &str, color: Color32, enabled: bool, accept: impl Fn() -> Outcome) -> Outcome {
    ui.horizontal(|ui| {
        let mut o = Outcome::Open;
        if ui.add_enabled(enabled, theme::primary(text, color).min_size(vec2(0.0, 32.0))).clicked() {
            o = accept();
        }
        if ui.add(theme::button(t("Annuler", "Cancel")).min_size(vec2(0.0, 32.0))).clicked() {
            o = Outcome::Close;
        }
        o
    })
    .inner
}

/// Checkbox bound to the presence of `key` in a set, with a size on the right.
fn tick(ui: &mut Ui, set: &mut BTreeSet<String>, key: &str, label: &str, size: u64) {
    let mut on = set.contains(key);
    ui.horizontal(|ui| {
        if theme::check(ui, &mut on, label).changed() {
            if on {
                set.insert(key.to_owned())
            } else {
                set.remove(key)
            };
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(theme::mono(f(size)).color(theme::MUTED)));
    });
}

fn free_max(ui: &mut Ui, v: &View, plan: &mut Plan) -> Outcome {
    ui.set_width(640.0);
    ui.heading(t("Libérer un max de RAM", "Free Max RAM"));
    ui.add(
        Label::new(theme::muted(t(
            "Les bases sont arrêtées proprement, jamais tuées. Les applis reçoivent une demande de fermeture : tu peux encore enregistrer.",
            "Databases are stopped cleanly, never killed. Apps are asked to close, so you can still save.",
        )))
        .wrap(),
    );
    ui.add_space(8.0);
    let s = &v.snapshot;
    let mut outcome = Outcome::Open;
    let running: Vec<_> = catalog::SERVICE_GROUPS
        .iter()
        .filter(|g| g.kind == Kind::Database)
        .filter(|g| s.services.iter().any(|x| x.state != State::Stopped && x.group.is_some_and(|q| q.key == g.key)))
        .collect();
    let (mut idle, mut active) = (Vec::new(), Vec::new());
    for (key, light) in catalog::FREE_MAX_APPS {
        let Some(app) = catalog::app_by_key(key) else { continue };
        let u = s.app_usage(app);
        if u.count > 0 {
            if *light && app.background_ok {
                idle.push((app, u.commit))
            } else {
                active.push((app, u.commit))
            }
        }
    }
    theme::split(ui, &[1.0, 1.0], |ui, i| {
        ui.spacing_mut().item_spacing.y = 4.0;
        if i == 0 {
            ui.label(theme::bold(t("Bases de données", "Databases")));
            if running.is_empty() {
                ui.label(theme::muted(t("Aucune base en marche.", "No database is running.")));
            }
            ui.add_enabled_ui(v.admin, |ui| {
                for g in &running {
                    tick(ui, &mut plan.stop_groups, g.key, g.label, s.database_commit(g.key));
                }
                if !running.is_empty() {
                    theme::check(ui, &mut plan.stopped_to_manual, t("Les laisser éteintes au redémarrage", "Keep them off after a reboot"))
                        .on_hover_text(t("Passe leur démarrage en Manuel.", "Sets their start mode to Manual."));
                }
            });
            ui.add_space(8.0);
            ui.label(theme::bold(t("Mémoire", "Memory")));
            theme::check(ui, &mut plan.trim, t("Alléger les autres programmes", "Trim the other programs"));
            ui.add_enabled_ui(v.admin, |ui| theme::check(ui, &mut plan.purge, t("Vider le cache Standby", "Purge the Standby list")));
            if !v.admin
                && ui
                    .add(theme::colored(
                        t("Passer en admin pour les bases et le cache", "Relaunch as Admin for databases and cache"),
                        theme::AMBER,
                    ))
                    .clicked()
            {
                outcome = Outcome::Relaunch;
            }
        } else {
            for (title, list) in [(t("Applis en arrière-plan", "Background apps"), &idle), (t("Applis de travail", "Active apps"), &active)]
            {
                ui.label(theme::bold(title));
                if list.is_empty() {
                    ui.label(theme::muted(t("Aucune n'est ouverte.", "None is open.")));
                }
                for (app, commit) in list {
                    tick(ui, &mut plan.close_apps, app.key, app.label, *commit);
                }
                ui.add_space(8.0);
            }
        }
    });
    let effective = if v.admin { plan.clone() } else { plan.clone().without_admin() };
    let (ram, commit) = effective.estimate(s);
    ui.add_space(6.0);
    Frame::new().fill(theme::SURFACE).corner_radius(9).inner_margin(Margin::symmetric(14, 9)).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(theme::muted(t("Gain estimé", "Estimated gain")));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(theme::bold(format!("{} commit", f(commit))).size(16.0).color(theme::lighten(theme::VIOLET)));
                ui.add_space(12.0);
                ui.label(theme::bold(format!("{} RAM", f(ram))).size(16.0).color(theme::lighten(theme::BLUE)));
            });
        });
    });
    ui.add_space(8.0);
    let useful = commit > 0 || effective.trim || effective.purge;
    match buttons(ui, t("Libérer maintenant", "Free it now"), theme::PINK, useful, || Outcome::Run(Op::Run(effective.clone()))) {
        Outcome::Open => outcome,
        o => o,
    }
}

fn profiles(ui: &mut Ui, list: &mut Vec<Profile>, selected: &mut usize) -> Outcome {
    ui.set_width(760.0);
    ui.heading(t("Profils de travail", "Workspace profiles"));
    ui.horizontal_wrapped(|ui| {
        for (i, p) in list.iter().enumerate() {
            let name = if p.name.trim().is_empty() { "?" } else { p.name.as_str() };
            if theme::chip(ui, *selected == i, name) {
                *selected = i;
            }
        }
        if ui.button(format!("{}  {}", icons::PLUS, t("Nouveau", "New"))).clicked() {
            list.push(Profile { name: t("Nouveau profil", "New profile").into(), ..Default::default() });
            *selected = list.len() - 1;
        }
    });
    ui.separator();
    if let Some(p) = list.get_mut(*selected) {
        let mut delete = false;
        let height = (ui.ctx().content_rect().height() - 250.0).clamp(200.0, 560.0);
        ScrollArea::vertical().max_height(height).auto_shrink(false).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(t("Nom", "Name"));
                ui.add(TextEdit::singleline(&mut p.name).desired_width(230.0).margin(Margin::symmetric(9, 5)));
                delete = ui.add(theme::colored(&format!("{}  {}", icons::TRASH, t("Supprimer", "Delete")), theme::RED)).clicked();
            });
            ui.horizontal_wrapped(|ui| {
                theme::check(ui, &mut p.trim, t("Alléger la RAM", "Trim RAM"));
                theme::check(ui, &mut p.purge, t("Vider le cache", "Purge Standby"));
                theme::check(ui, &mut p.stopped_to_manual, t("Passer en Manuel les services arrêtés", "Set stopped services to Manual"));
            });
            let mut columns = [
                [
                    (t("Mode éco", "Eco mode"), &mut p.eco),
                    (t("Fermer aussi", "Also close"), &mut p.close),
                    (t("Services à arrêter", "Services to stop"), &mut p.stop_keywords),
                ],
                [
                    (t("Priorité normale", "Normal priority"), &mut p.normal),
                    (t("Forcer l'arrêt", "Kill"), &mut p.kill),
                    (t("Services à démarrer", "Services to start"), &mut p.start_keywords),
                ],
            ];
            theme::split(ui, &[1.0, 1.0], |ui, i| {
                for (row, (label, value)) in columns[i].iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        theme::clipped_to(ui, label, 142.0);
                        let hint = if row < 2 { "chrome, node" } else { "tailscale" };
                        ui.add(TextEdit::singleline(*value).hint_text(hint).desired_width(f32::INFINITY).margin(Margin::symmetric(8, 4)));
                    });
                }
            });
            ui.add_space(6.0);
            let services: Vec<_> = catalog::SERVICE_GROUPS.iter().map(|g| (g.key, g.label)).collect();
            let apps: Vec<_> = catalog::apps().iter().map(|a| (a.key, a.label)).collect();
            theme::split(ui, &[1.0, 1.0], |ui, i| {
                if i == 0 {
                    toggles(ui, t("Services", "Services"), &services, &mut p.services);
                } else {
                    toggles(ui, t("Applis", "Apps"), &apps, &mut p.apps);
                }
            });
        });
        if delete {
            list.remove(*selected);
            *selected = selected.saturating_sub(1);
        }
    } else {
        ui.label(theme::muted(t("Aucun profil.", "No profile yet.")));
    }
    ui.separator();
    let valid = list.iter().all(|p| !p.name.trim().is_empty());
    ui.horizontal(|ui| {
        let mut o = Outcome::Open;
        if ui.add_enabled(valid, theme::primary(t("Enregistrer", "Save"), theme::BLUE)).clicked() {
            o = Outcome::Save(list.clone());
        }
        if ui.button(t("Annuler", "Cancel")).clicked() {
            o = Outcome::Close;
        }
        if ui.button(theme::muted(t("Revenir aux profils d'origine", "Reset to defaults"))).clicked() {
            *list = config::default_profiles();
            *selected = 0;
        }
        o
    })
    .inner
}

fn toggles(ui: &mut Ui, title: &str, items: &[(&str, &str)], map: &mut BTreeMap<String, Toggle>) {
    ui.label(theme::bold(title));
    for (key, label) in items {
        let mut state = map.get(*key).copied();
        ui.horizontal(|ui| {
            theme::clipped_to(ui, label, 160.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                ui.selectable_value(&mut state, Some(Toggle::Off), "OFF");
                ui.selectable_value(&mut state, Some(Toggle::On), "ON");
                ui.selectable_value(&mut state, None, theme::muted("\u{2014}")).on_hover_text(t("Ne pas toucher", "Leave as is"));
            });
        });
        match state {
            Some(x) => map.insert((*key).to_owned(), x),
            None => map.remove(*key),
        };
    }
}
