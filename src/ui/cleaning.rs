use super::dialogs::Dialog;
use super::{icons, theme, App, View};
use crate::cleaner::{Item, Kind};
use crate::i18n::t;
use crate::metrics::format_bytes as f;
use crate::worker::Op;
use eframe::egui::*;
use egui_extras::{Column, TableBuilder};
use std::collections::HashSet;

#[derive(Default)]
pub struct State {
    chosen: HashSet<String>,
}

fn look(k: &Kind) -> (&'static str, &'static str, Color32) {
    match k {
        Kind::Temp => (icons::BROOM, t("Temporaire", "Temporary"), theme::AMBER),
        Kind::NodeModules => (icons::PACKAGE, "node_modules", theme::BLUE),
        Kind::DockerImages | Kind::DockerCache => (icons::CUBE, "Docker", theme::VIOLET),
    }
}

impl App {
    pub(super) fn cleaning(&mut self, ui: &mut Ui, v: &View) {
        let busy = v.busy.contains("clean");
        let drives = crate::pchealth::drives();
        if let Some(d) = drives.iter().find(|d| d.letter == 'C').or(drives.first()) {
            theme::card(ui, |ui| {
                ui.horizontal(|ui| {
                    theme::heading(ui, icons::HARD_DRIVE, &tf!("Disque {} :", "Drive {}:", d.letter), "");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(theme::bold(tf!("{} libres sur {}", "{} free of {}", f(d.free), f(d.total))));
                    });
                });
                let used = (d.total - d.free) as f32 / d.total as f32;
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 10.0), Sense::hover());
                theme::bar(ui.painter(), r, used, theme::pressure(used * 100.0));
            });
        }
        ui.add_space(4.0);
        let items = v.clean_items.clone();
        let list: &[Item] = items.as_deref().map_or(&[], |l| l);
        self.cleaning.chosen.retain(|id| list.iter().any(|i| i.id() == *id));
        let picked: Vec<Item> = list.iter().filter(|i| self.cleaning.chosen.contains(&i.id())).cloned().collect();
        let total: u64 = picked.iter().map(|i| i.bytes).sum();
        ui.horizontal(|ui| {
            let scan = theme::colored(&format!("{}  {}", icons::MAGNIFYING_GLASS, t("Chercher ce qui prend de la place", "Find what takes space")), theme::BLUE);
            if ui.add_enabled(!busy, scan.min_size(vec2(0.0, 34.0))).clicked() {
                self.worker.run(Op::CleanScan);
            }
            if busy {
                ui.spinner();
                ui.label(theme::muted(&v.clean_progress));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let b = theme::primary(&tf!("{}  Supprimer la sélection ({})", "{}  Delete selection ({})", icons::TRASH, f(total)), theme::PINK);
                if ui.add_enabled(!busy && !picked.is_empty(), b.min_size(vec2(0.0, 34.0))).clicked() {
                    let names: Vec<&str> = picked.iter().map(|i| i.name.as_str()).take(12).collect();
                    let more = picked.len().saturating_sub(12);
                    let rest = if more > 0 { tf!(" et {more} autres", " and {more} more") } else { String::new() };
                    self.dialog = Some(Dialog::confirm(
                        tf!("Supprimer {} ?", "Delete {}?", f(total)),
                        tf!("{}{rest}.\n\nC'est définitif : rien ne passe par la Corbeille. Tout ce qui est listé peut être recréé ou retéléchargé.", "{}{rest}.\n\nThis is permanent: nothing goes to the Recycle Bin. Everything listed can be rebuilt or downloaded again.", names.join(", ")),
                        t("Supprimer", "Delete"),
                        Op::Clean(picked.clone()),
                    ));
                }
                if !list.is_empty() {
                    let all = self.cleaning.chosen.len() == list.len();
                    if ui.button(if all { t("Tout décocher", "Select none") } else { t("Tout cocher", "Select all") }).clicked() {
                        self.cleaning.chosen = if all { HashSet::new() } else { list.iter().map(Item::id).collect() };
                    }
                }
            });
        });
        theme::card(ui, |ui| {
            if list.is_empty() {
                let text = if busy {
                    t("Recherche en cours, cela peut prendre une minute...", "Searching, this can take a minute...")
                } else if items.is_some() {
                    t("Rien à nettoyer.", "Nothing to clean.")
                } else {
                    t(
                        "Lance la recherche : tu verras la taille de chaque élément avant de supprimer quoi que ce soit.",
                        "Run the search: you will see the size of each item before deleting anything.",
                    )
                };
                theme::empty(ui, icons::BROOM, text);
                return;
            }
            let max = list.iter().map(|i| i.bytes).max().unwrap_or(1);
            TableBuilder::new(ui)
                .striped(true)
                .auto_shrink(false)
                .min_scrolled_height(0.0)
                .cell_layout(Layout::left_to_right(Align::Center))
                .column(Column::exact(30.0))
                .column(Column::exact(130.0))
                .column(Column::remainder().at_least(220.0).clip(true))
                .column(Column::exact(130.0))
                .header(24.0, |mut h| {
                    theme::header(
                        &mut h,
                        &[("", false), (t("Type", "Type"), false), (t("Élément", "Item"), false), (t("Taille", "Size"), true)],
                    )
                })
                .body(|body| {
                    body.rows(44.0, list.len(), |mut row| {
                        let i = &list[row.index()];
                        let id = i.id();
                        row.col(|ui| {
                            let mut on = self.cleaning.chosen.contains(&id);
                            ui.add_enabled_ui(!busy, |ui| {
                                if theme::check(ui, &mut on, "").changed() {
                                    if on {
                                        self.cleaning.chosen.insert(id.clone())
                                    } else {
                                        self.cleaning.chosen.remove(&id)
                                    };
                                }
                            });
                        });
                        row.col(|ui| {
                            let (icon, text, color) = look(&i.kind);
                            ui.label(RichText::new(icon).size(17.0).color(color));
                            theme::badge(ui, text, color);
                        });
                        row.col(|ui| {
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 0.0;
                                ui.add_space(3.0);
                                let r = theme::clipped(ui, theme::bold(&i.name));
                                if i.path.is_absolute() {
                                    r.on_hover_text(i.path.display().to_string());
                                }
                                theme::clipped(ui, theme::muted(&i.note).small());
                            });
                        });
                        row.col(|ui| theme::memory(ui, Some(i.bytes), max, theme::PINK));
                    })
                });
        });
    }
}
