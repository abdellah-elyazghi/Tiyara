use super::{icons, theme, App, View};
use crate::i18n::t;
use crate::metrics::format_bytes as f;
use crate::worker::{LogLine, Op, Topic};
use eframe::egui::*;
use egui_extras::{Column, TableBuilder};

#[derive(Default)]
pub struct State {
    topic: Option<Topic>,
    errors: bool,
}

fn color(x: Topic) -> Color32 {
    match x {
        Topic::Memory => theme::GREEN,
        Topic::Service => theme::VIOLET,
        Topic::App => theme::PINK,
        Topic::Process => theme::BLUE,
        Topic::Startup => theme::ORANGE,
        Topic::Automation => theme::CYAN,
        Topic::Security => theme::RED,
        Topic::System => theme::MUTED,
    }
}

impl App {
    pub(super) fn journal(&mut self, ui: &mut Ui, v: &View) {
        let all: Vec<LogLine> = self.worker.lock().log.iter().rev().cloned().collect();
        let failed = all.iter().filter(|l| !l.ok).count();
        theme::split(ui, &[1.0; 3], |ui, i| match i {
            0 => theme::stat(ui, &f(v.reclaimed), t("RAM rendue pendant cette session", "RAM given back this session"), theme::GREEN),
            1 => theme::stat(ui, &all.len().to_string(), t("Actions enregistrées", "Logged actions"), theme::BLUE),
            _ => theme::stat(ui, &failed.to_string(), t("Échecs", "Failures"), theme::RED),
        });
        let st = &mut self.journal;
        ui.horizontal_wrapped(|ui| {
            if theme::chip(ui, st.topic.is_none(), t("Tout", "All")) {
                st.topic = None;
            }
            for x in Topic::ALL {
                if theme::chip(ui, st.topic == Some(x), x.label()) {
                    st.topic = Some(x);
                }
            }
            theme::check(ui, &mut st.errors, t("Échecs seulement", "Failures only"));
        });
        let rows: Vec<&LogLine> = all.iter().filter(|l| st.topic.is_none_or(|x| x == l.topic) && (!st.errors || !l.ok)).collect();
        ui.horizontal(|ui| {
            if ui.button(format!("{}  {}", icons::COPY, t("Copier", "Copy Log"))).clicked() {
                let text: Vec<String> =
                    rows.iter().rev().map(|l| format!("{} [{}] {} : {}", l.time, l.topic.label(), l.target, l.text)).collect();
                ui.ctx().copy_text(text.join("\r\n"));
            }
            if ui
                .button(format!("{}  {}", icons::DOWNLOAD_SIMPLE, t("Exporter en CSV", "Export CSV")))
                .on_hover_text(t("Sur le Bureau", "To the Desktop"))
                .clicked()
            {
                self.worker.run(Op::ExportLog);
            }
            if ui.button(format!("{}  {}", icons::TRASH, t("Effacer", "Clear Log"))).clicked() {
                self.worker.lock().log.clear();
            }
        });
        theme::card(ui, |ui| {
            if rows.is_empty() {
                theme::empty(ui, icons::LIST_BULLETS, t("Tes actions apparaîtront ici.", "Your actions will show up here."));
                return;
            }
            TableBuilder::new(ui)
                .striped(true)
                .auto_shrink(false)
                .min_scrolled_height(0.0)
                .cell_layout(Layout::left_to_right(Align::Center))
                .column(Column::exact(76.0))
                .column(Column::exact(126.0))
                .column(Column::exact(230.0).clip(true))
                .column(Column::remainder().clip(true))
                .column(Column::exact(100.0))
                .header(24.0, |mut h| {
                    theme::header(
                        &mut h,
                        &[
                            (t("Heure", "Time"), false),
                            (t("Type", "Topic"), false),
                            (t("Cible", "Target"), false),
                            (t("Résultat", "Result"), false),
                            (t("RAM rendue", "Reclaimed"), true),
                        ],
                    )
                })
                .body(|body| {
                    body.rows(30.0, rows.len(), |mut row| {
                        let l = rows[row.index()];
                        row.col(|ui| drop(ui.label(theme::mono(&l.time).size(12.5).color(theme::MUTED))));
                        row.col(|ui| drop(theme::badge(ui, l.topic.label(), color(l.topic))));
                        row.col(|ui| drop(theme::clipped(ui, &l.target)));
                        row.col(|ui| {
                            drop(theme::clipped(
                                ui,
                                RichText::new(&l.text).color(if l.ok { theme::TEXT } else { theme::lighten(theme::RED) }),
                            ))
                        });
                        row.col(|ui| theme::figure(ui, if l.reclaimed > 0 { f(l.reclaimed) } else { String::new() }, false));
                    })
                });
        });
    }
}
