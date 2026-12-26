use super::dialogs::Dialog;
use super::{icons, theme, App, View};
use crate::catalog;
use crate::i18n::t;
use crate::services::{Service, StartMode, State as Status};
use crate::worker::{Op, Worker};
use eframe::egui::*;
use egui_extras::{Column, TableBuilder};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Filter {
    #[default]
    Dev,
    Running,
    Auto,
    All,
}

#[derive(Default)]
pub struct State {
    filter: Filter,
    by_name: bool,
    search: String,
}

pub fn state_badge(ui: &mut Ui, s: Status) {
    theme::badge(
        ui,
        s.label(),
        match s {
            Status::Running => theme::GREEN,
            Status::Stopped => theme::MUTED,
            Status::Paused | Status::Pending => theme::AMBER,
        },
    );
}

/// Start mode, changed from a drop-down menu.
pub fn mode_menu(ui: &mut Ui, v: &View, worker: &Worker, s: &Service) {
    let free = v.admin && !v.is_busy(&Op::SetMode(s.name.clone(), s.mode)) && !catalog::is_protected_service(&s.name);
    ui.add_enabled_ui(free, |ui| {
        let mut wanted = s.mode;
        ComboBox::from_id_salt(&s.name).width(98.0).selected_text(s.mode.label()).show_ui(ui, |ui| {
            for m in [StartMode::Auto, StartMode::Manual, StartMode::Disabled] {
                ui.selectable_value(&mut wanted, m, m.label());
            }
        });
        if wanted != s.mode {
            worker.run(Op::SetMode(s.name.clone(), wanted));
        }
    });
}

/// Switch that starts or stops. Unknown Windows services ask for confirmation.
pub fn service_switch(ui: &mut Ui, v: &View, worker: &Worker, dialog: &mut Option<Dialog>, s: &Service) {
    if catalog::is_protected_service(&s.name) {
        ui.label(RichText::new(icons::LOCK_SIMPLE).size(16.0).color(theme::MUTED))
            .on_hover_text(t("Vital pour Windows : protégé.", "Essential to Windows: protected."));
        return;
    }
    let stopped = s.state == Status::Stopped;
    let op = if stopped { Op::StartService(s.name.clone()) } else { Op::StopService(s.name.clone()) };
    if v.is_busy(&op) || s.state == Status::Pending {
        ui.spinner();
        return;
    }
    let r = theme::switch(ui, !stopped, v.admin);
    if !v.admin {
        r.on_hover_text(t("Nécessite le mode administrateur.", "Needs administrator mode."));
        return;
    }
    if !r.on_hover_text(if stopped { t("Démarrer", "Start") } else { t("Arrêter proprement", "Stop cleanly") }).clicked() {
        return;
    }
    if stopped || s.group.is_some() {
        worker.run(op);
    } else {
        *dialog = Some(Dialog::confirm(
            tf!("Arrêter {} ?", "Stop {}?", s.display),
            t("Ce n'est pas l'un de tes services de base de données ou de développement. Windows ou un autre programme peut en dépendre. Tu pourras le redémarrer ici.", "This is not one of your database or dev services. Windows or another program may rely on it. You can start it again from here.").into(),
            t("Arrêter", "Stop"),
            op,
        ));
    }
}

impl App {
    pub(super) fn services(&mut self, ui: &mut Ui, v: &View) {
        let st = &mut self.services;
        ui.horizontal(|ui| {
            theme::chips(
                ui,
                &mut st.filter,
                &[
                    (Filter::Dev, t("Bases et dev", "DB & Dev")),
                    (Filter::Running, t("En marche", "Running")),
                    (Filter::Auto, t("Démarrage auto", "Auto start")),
                    (Filter::All, t("Tous", "All")),
                ],
            );
            ui.add_space(8.0);
            theme::search(ui, &mut st.search, t("Rechercher un service", "Search services"), 230.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                theme::chips(ui, &mut st.by_name, &[(true, t("Nom", "Name")), (false, "Commit")]);
                ui.label(theme::muted(t("Trier par", "Sort by")));
            });
        });
        let search = st.search.trim().to_lowercase();
        let mut rows: Vec<&Service> = v
            .snapshot
            .services
            .iter()
            .filter(|s| match st.filter {
                Filter::Dev => s.group.is_some(),
                Filter::Running => s.state != Status::Stopped,
                Filter::Auto => s.mode == StartMode::Auto,
                Filter::All => true,
            })
            .filter(|s| s.name.to_lowercase().contains(&search) || s.display.to_lowercase().contains(&search))
            .collect();
        if !st.by_name {
            rows.sort_by_key(|s| std::cmp::Reverse(s.commit));
        }
        let max = rows.iter().map(|s| s.commit.max(s.ws)).max().unwrap_or(1);
        ui.add_space(4.0);
        theme::card(ui, |ui| {
            if rows.is_empty() {
                theme::empty(ui, icons::GEAR_SIX, t("Aucun service ne correspond.", "No matching service."));
                return;
            }
            TableBuilder::new(ui)
                .striped(true)
                .auto_shrink(false)
                .min_scrolled_height(0.0)
                .cell_layout(Layout::left_to_right(Align::Center))
                .column(Column::remainder().at_least(220.0).clip(true))
                .column(Column::exact(96.0))
                .column(Column::exact(64.0))
                .column(Column::exact(104.0))
                .column(Column::exact(104.0))
                .column(Column::exact(122.0))
                .column(Column::exact(48.0))
                .header(26.0, |mut h| {
                    theme::header(
                        &mut h,
                        &[
                            (t("Service", "Service"), false),
                            (t("État", "Status"), false),
                            ("PID", true),
                            ("RAM", true),
                            ("Commit", true),
                            (t("Démarrage", "Start mode"), false),
                            ("", false),
                        ],
                    )
                })
                .body(|body| {
                    body.rows(42.0, rows.len(), |mut row| {
                        let s = rows[row.index()];
                        let on = s.pid != 0;
                        row.col(|ui| {
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 0.0;
                                ui.add_space(3.0);
                                theme::clipped(ui, &s.display);
                                theme::clipped(ui, theme::muted(&s.name).small());
                            });
                        });
                        row.col(|ui| state_badge(ui, s.state));
                        row.col(|ui| theme::figure(ui, if on { s.pid.to_string() } else { "\u{2014}".into() }, true));
                        let shared = if s.shared { theme::BORDER_STRONG } else { theme::VIOLET };
                        row.col(|ui| theme::memory(ui, on.then_some(s.ws), max, if s.shared { theme::BORDER_STRONG } else { theme::BLUE }));
                        let r = row.col(|ui| theme::memory(ui, on.then_some(s.commit), max, shared)).1;
                        if s.shared {
                            r.on_hover_text(t(
                                "Mémoire partagée avec d'autres services du même processus.",
                                "Memory shared with other services of the same process.",
                            ));
                        }
                        row.col(|ui| mode_menu(ui, v, &self.worker, s));
                        row.col(|ui| service_switch(ui, v, &self.worker, &mut self.dialog, s));
                    })
                });
        });
    }
}
