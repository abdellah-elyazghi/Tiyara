use super::{icons, theme, App, View};
use crate::catalog::{self, Impact};
use crate::i18n::t;
use crate::startup::{file_stem, Entry, Source};
use crate::win::system_exe;
use crate::worker::Op;
use eframe::egui::*;
use egui_extras::{Column, TableBuilder};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Filter {
    #[default]
    All,
    On,
    Clutter,
    Tasks,
}

#[derive(Default)]
pub struct State {
    filter: Filter,
    search: String,
}

impl App {
    pub(super) fn startup(&mut self, ui: &mut Ui, v: &View) {
        let st = &mut self.startup;
        ui.horizontal_wrapped(|ui| {
            theme::chips(
                ui,
                &mut st.filter,
                &[
                    (Filter::All, t("Tous", "All")),
                    (Filter::On, t("Activés", "Enabled")),
                    (Filter::Clutter, t("Superflus connus", "Known clutter")),
                    (Filter::Tasks, t("Tâches planifiées", "Scheduled tasks")),
                ],
            );
            theme::search(ui, &mut st.search, t("Rechercher", "Search"), 170.0);
        });
        ui.horizontal(|ui| {
            let explorer = || system_exe("explorer.exe");
            for (label, file, args) in [
                (t("Gestionnaire des tâches", "Task Manager"), system_exe(r"System32\taskmgr.exe"), "/0 /startup"),
                ("shell:startup", explorer(), "shell:startup"),
                ("shell:common startup", explorer(), "\"shell:common startup\""),
                ("services.msc", system_exe(r"System32\services.msc"), ""),
            ] {
                if ui.button(label).clicked() {
                    self.worker.run(Op::OpenTool { label, file, args: args.into() });
                }
            }
        });
        let search = st.search.trim().to_lowercase();
        let rows: Vec<&Entry> = v
            .startup
            .iter()
            .filter(|e| match st.filter {
                Filter::All => true,
                Filter::On => e.enabled,
                Filter::Clutter => e.clutter,
                Filter::Tasks => e.source == Source::ScheduledTask,
            })
            .filter(|e| e.title().to_lowercase().contains(&search) || e.command.to_lowercase().contains(&search))
            .collect();
        let on = v.startup.iter().filter(|e| e.enabled).count();
        ui.label(
            theme::muted(tf!(
                "{on} éléments sur {} démarrent avec Windows. Désactiver ne supprime rien : tu peux réactiver à tout moment.",
                "{on} of {} items start with Windows. Disabling deletes nothing: you can enable them again at any time.",
                v.startup.len()
            ))
            .small(),
        );
        theme::card(ui, |ui| {
            if rows.is_empty() {
                theme::empty(ui, icons::ROCKET_LAUNCH, t("Aucun élément ne correspond.", "No matching item."));
                return;
            }
            TableBuilder::new(ui)
                .striped(true)
                .auto_shrink(false)
                .min_scrolled_height(0.0)
                .cell_layout(Layout::left_to_right(Align::Center))
                .column(Column::exact(250.0).clip(true))
                .column(Column::exact(90.0))
                .column(Column::exact(150.0).clip(true))
                .column(Column::remainder().at_least(180.0).clip(true))
                .column(Column::exact(168.0))
                .header(24.0, |mut h| {
                    theme::header(
                        &mut h,
                        &[
                            (t("Élément", "Item"), false),
                            (t("Impact", "Impact"), false),
                            (t("Origine", "Source"), false),
                            (t("Commande", "Command"), false),
                            ("", false),
                        ],
                    )
                })
                .body(|body| {
                    body.rows(theme::ROW, rows.len(), |mut row| {
                        let e = rows[row.index()];
                        let key = file_stem(&e.command);
                        let commit = v.snapshot.groups.iter().find(|g| g.key == key).map_or(0, |g| g.commit);
                        row.col(|ui| {
                            self.app_icon(ui, &key, e.title(), theme::BLUE);
                            theme::clipped(ui, RichText::new(e.title()).color(if e.enabled { theme::TEXT } else { theme::MUTED }))
                                .on_hover_text(&e.name);
                        });
                        row.col(|ui| {
                            let (text, color, tip) = match catalog::impact(&e.name, &key, commit) {
                                Impact::High => (
                                    t("FORT", "HIGH"),
                                    theme::RED,
                                    t(
                                        "Lourd : à désactiver si tu ne l'utilises pas dès l'allumage.",
                                        "Heavy: disable it unless you need it right at sign-in.",
                                    ),
                                ),
                                Impact::Medium => (
                                    t("MOYEN", "MED"),
                                    theme::AMBER,
                                    t("Se désactive en général sans problème.", "Can usually be disabled safely."),
                                ),
                                Impact::Low => (t("FAIBLE", "LOW"), theme::MUTED, t("Léger.", "Light.")),
                                Impact::Keep => (
                                    t("À GARDER", "KEEP"),
                                    theme::GREEN,
                                    t("Protection ou pilote : mieux vaut le garder.", "Protection or driver: better to keep it."),
                                ),
                            };
                            theme::badge(ui, text, color).on_hover_text(tip);
                        });
                        row.col(|ui| {
                            let r = theme::clipped(ui, theme::muted(e.source.label()).small());
                            if !e.trigger.is_empty() {
                                r.on_hover_text(tf!("Déclencheur : {}", "Trigger: {}", e.trigger));
                            }
                        });
                        row.col(|ui| drop(theme::clipped(ui, theme::mono(&e.command).size(12.0).color(theme::MUTED))));
                        row.col(|ui| {
                            let allowed = v.admin || !e.source.needs_admin();
                            let op = Op::SetStartup(e.clone(), !e.enabled);
                            if v.is_busy(&op) {
                                ui.spinner();
                            } else if e.missing {
                                if ui
                                    .add_enabled(allowed, theme::button(t("Restaurer", "Restore")))
                                    .on_hover_text(t(
                                        "L'entrée d'origine a disparu : la remet depuis la copie.",
                                        "The original entry has disappeared: puts it back from the copy.",
                                    ))
                                    .clicked()
                                {
                                    self.worker.run(Op::RestoreStartup(e.clone()));
                                }
                                if ui.button(t("Oublier", "Forget")).clicked() {
                                    self.worker.run(Op::ForgetStartup(e.clone()));
                                }
                            } else {
                                let r = theme::switch(ui, e.enabled, allowed);
                                ui.label(theme::muted(if e.enabled { t("Activé", "Enabled") } else { t("Désactivé", "Disabled") }).small());
                                if !allowed {
                                    r.on_hover_text(t("Nécessite le mode administrateur.", "Needs administrator mode."));
                                } else if r.clicked() {
                                    self.worker.run(op);
                                }
                            }
                        });
                    })
                });
        });
    }
}
