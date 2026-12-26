use super::dialogs::Dialog;
use super::{icons, theme, App, View};
use crate::apps::kill_refusal;
use crate::catalog::{self, Category};
use crate::i18n::t;
use crate::metrics::{Group, Process};
use crate::worker::{Op, Target};
use eframe::egui::*;
use egui_extras::{Column, TableBuilder};
use std::cmp::Reverse;
use std::collections::HashSet;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Sort {
    #[default]
    Commit,
    Ram,
    Cpu,
    Count,
    Handles,
    Name,
}

impl Sort {
    const ALL: [Sort; 6] = [Sort::Commit, Sort::Ram, Sort::Cpu, Sort::Count, Sort::Handles, Sort::Name];

    fn label(self) -> &'static str {
        match self {
            Sort::Commit => "Commit",
            Sort::Ram => "RAM",
            Sort::Cpu => "CPU %",
            Sort::Count => t("Nombre", "Count"),
            Sort::Handles => "Handles",
            Sort::Name => t("Nom", "Name"),
        }
    }
}

#[derive(Default)]
pub struct State {
    pub search: String,
    pub category: Option<Category>,
    pub tree: bool,
    sort: Sort,
    hide_protected: bool,
}

/// CPU as an integer key, so that it can be sorted.
fn cpu_key(cpu: f32) -> Reverse<u32> {
    Reverse((cpu * 100.0) as u32)
}

impl App {
    pub(super) fn processes(&mut self, ui: &mut Ui, v: &View) {
        let services: HashSet<u32> = v.snapshot.services.iter().map(|s| s.pid).filter(|p| *p != 0).collect();
        if let Some(key) = v.inspected.clone().filter(|k| v.snapshot.groups.iter().any(|g| g.key == *k)) {
            TopBottomPanel::bottom("inspector")
                .resizable(true)
                .default_height(290.0)
                .height_range(170.0..=520.0)
                .frame(Frame::new().inner_margin(Margin { top: 10, ..Margin::ZERO }))
                .show_inside(ui, |ui| self.inspector(ui, v, &key, &services));
        }
        let st = &mut self.processes;
        let wide = ui.available_width() > 1000.0;
        ui.horizontal_wrapped(|ui| {
            theme::search(ui, &mut st.search, t("Rechercher", "Search"), 140.0);
            if theme::chip(ui, st.category.is_none(), t("Tous", "All")) {
                st.category = None;
            }
            for c in [Category::Database, Category::Dev, Category::Browser, Category::Apps, Category::System] {
                if theme::chip(ui, st.category == Some(c), c.short()) {
                    st.category = Some(c);
                }
            }
            theme::check(ui, &mut st.hide_protected, t("Masquer les protégés", "Hide protected"));
            if wide {
                ui.label(theme::muted(t("Trier\u{a0}par", "Sort\u{a0}by")));
            }
            ComboBox::from_id_salt("sort").width(88.0).selected_text(st.sort.label()).show_ui(ui, |ui| {
                for s in Sort::ALL {
                    ui.selectable_value(&mut st.sort, s, s.label());
                }
            });
        });
        let search = st.search.trim().to_lowercase();
        let about = |g: &Group| v.info.get(&g.key).map_or("", |i| i.description.as_str());
        let mut rows: Vec<&Group> = v
            .snapshot
            .groups
            .iter()
            .filter(|g| st.category.is_none_or(|c| c == g.category))
            .filter(|g| !st.hide_protected || !catalog::is_protected(&g.key))
            .filter(|g| g.name.to_lowercase().contains(&search) || about(g).to_lowercase().contains(&search))
            .collect();
        match st.sort {
            Sort::Ram => rows.sort_by_key(|g| Reverse(g.ws)),
            Sort::Commit => rows.sort_by_key(|g| Reverse(g.commit)),
            Sort::Cpu => rows.sort_by_key(|g| (cpu_key(g.cpu), Reverse(g.commit))),
            Sort::Count => rows.sort_by_key(|g| Reverse(g.count)),
            Sort::Handles => rows.sort_by_key(|g| Reverse(g.handles)),
            Sort::Name => rows.sort_by_key(|g| &g.key),
        }
        ui.add_space(4.0);
        let max = rows.iter().map(|g| g.commit.max(g.ws)).max().unwrap_or(1);
        let mut inspect = None;
        theme::card(ui, |ui| {
            TableBuilder::new(ui)
                .striped(true)
                .auto_shrink(false)
                .min_scrolled_height(0.0)
                .sense(Sense::click())
                .cell_layout(Layout::left_to_right(Align::Center))
                .column(Column::remainder().at_least(200.0).clip(true))
                .column(Column::exact(60.0))
                .column(Column::exact(104.0))
                .column(Column::exact(104.0))
                .column(Column::exact(68.0))
                .column(Column::exact(72.0))
                .column(Column::exact(150.0))
                .header(24.0, |mut h| {
                    theme::header(
                        &mut h,
                        &[
                            (t("Programme", "Program"), false),
                            (t("Nombre", "Count"), true),
                            ("RAM", true),
                            ("Commit", true),
                            ("CPU", true),
                            ("Handles", true),
                            ("", false),
                        ],
                    )
                })
                .body(|body| {
                    body.rows(42.0, rows.len(), |mut row| {
                        let g = rows[row.index()];
                        row.set_selected(v.inspected.as_deref() == Some(&g.key));
                        let members = || v.snapshot.processes.iter().filter(|p| p.key == g.key);
                        let eco = members().any(|p| v.eco.contains(&(p.pid, p.created)));
                        let paused = members().any(|p| v.paused.contains(&(p.pid, p.created)));
                        let refusal = members().map(|p| kill_refusal(p, &services)).reduce(Option::and).flatten();
                        let color = theme::category_color(g.category);
                        row.col(|ui| {
                            self.app_icon(ui, &g.key, &g.name, color);
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 0.0;
                                ui.add_space(2.0);
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().interact_size.y = 18.0;
                                    ui.label(theme::bold(&g.name));
                                    theme::badge(ui, g.category.short(), color);
                                    if eco {
                                        theme::badge(ui, "ECO", theme::GREEN);
                                    }
                                    if paused {
                                        theme::badge(ui, t("EN PAUSE", "PAUSED"), theme::AMBER);
                                    }
                                    if let Some(why) = refusal {
                                        ui.label(RichText::new(icons::LOCK_SIMPLE).color(theme::MUTED)).on_hover_text(why);
                                    }
                                });
                                theme::clipped(ui, theme::muted(about(g)).small());
                            });
                        });
                        row.col(|ui| theme::figure(ui, g.count.to_string(), g.count == 1));
                        row.col(|ui| theme::memory(ui, Some(g.ws), max, theme::BLUE));
                        row.col(|ui| theme::memory(ui, Some(g.commit), max, theme::VIOLET));
                        row.col(|ui| theme::figure(ui, theme::percent(g.cpu), g.cpu < 0.1));
                        row.col(|ui| theme::figure(ui, g.handles.to_string(), true));
                        row.col(|ui| {
                            let target = Target::Group(g.key.clone());
                            self.memory_buttons(ui, v, &target, &g.name, eco, paused, refusal);
                            let kill = Op::Kill(target, g.name.clone());
                            if theme::icon_button(
                                ui,
                                icons::SKULL,
                                theme::RED,
                                refusal.is_none() && !v.is_busy(&kill),
                                refusal.unwrap_or(t("Forcer l'arrêt", "Kill")),
                            ) {
                                self.dialog = Some(Dialog::kill(&g.name, g.count, "", kill));
                            }
                        });
                        if row.response().clicked() {
                            inspect = Some(if v.inspected.as_deref() == Some(&g.key) { None } else { Some(g.key.clone()) });
                        }
                    })
                });
        });
        if let Some(key) = inspect {
            self.worker.inspect(key);
        }
    }

    /// Trim, eco and pause, for a group or a single process.
    #[allow(clippy::too_many_arguments)]
    fn memory_buttons(&self, ui: &mut Ui, v: &View, x: &Target, name: &str, eco: bool, paused: bool, refusal: Option<&str>) {
        ui.spacing_mut().item_spacing.x = 2.0;
        let trim = Op::Trim(x.clone(), name.into());
        let free = !v.is_busy(&trim);
        if theme::icon_button(
            ui,
            icons::BROOM,
            theme::MUTED,
            free,
            t("Alléger : sortir ses pages inutilisées de la RAM", "Trim: move its unused pages out of RAM"),
        ) {
            self.worker.run(trim);
        }
        let tip = if eco {
            t("Revenir à la priorité normale", "Back to normal priority")
        } else {
            t("Mode éco : moins de CPU", "Eco mode: less CPU")
        };
        if theme::icon_button(ui, icons::LEAF, if eco { theme::GREEN } else { theme::MUTED }, free, tip) {
            self.worker.run(Op::Eco(x.clone(), name.into(), !eco));
        }
        let (icon, tip) = if paused { (icons::PLAY, t("Reprendre", "Resume")) } else { (icons::PAUSE, t("Mettre en pause", "Pause")) };
        if theme::icon_button(
            ui,
            icon,
            if paused { theme::AMBER } else { theme::MUTED },
            free && (paused || refusal.is_none()),
            refusal.filter(|_| !paused).unwrap_or(tip),
        ) {
            self.worker.run(Op::Pause(x.clone(), name.into(), !paused));
        }
    }

    fn inspector(&mut self, ui: &mut Ui, v: &View, key: &str, services: &HashSet<u32>) {
        let list = &v.snapshot.processes;
        let rows = lay_out(list, key, self.processes.tree);
        let name = list.iter().find(|p| p.key == key).map_or(key, |p| p.name.as_str()).to_owned();
        theme::card(ui, |ui| {
            ui.horizontal(|ui| {
                theme::heading(ui, icons::TREE_STRUCTURE, &name, &tf!("{} processus", "{} processes", rows.len()));
                theme::check(ui, &mut self.processes.tree, t("Avec leurs enfants", "Show process tree"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if theme::icon_button(ui, icons::X, theme::MUTED, true, t("Fermer", "Close")) {
                        self.worker.inspect(None);
                    }
                    let info = v.info.get(key).cloned().unwrap_or_default();
                    if !info.path.is_empty()
                        && ui.button(format!("{}  {}", icons::FOLDER_OPEN, t("Dossier", "Folder"))).on_hover_text(&info.path).clicked()
                    {
                        self.open_folder(&info.path);
                    }
                    let tracked = catalog::apps().iter().any(|a| a.names.contains(&key));
                    if !tracked
                        && !info.path.is_empty()
                        && !catalog::is_protected(key)
                        && !catalog::is_db_engine(key)
                        && ui
                            .button(format!("{}  {}", icons::PLUS, t("Suivre cette appli", "Track this app")))
                            .on_hover_text(t("L'ajoute à l'onglet Applis et bases.", "Adds it to the Apps & Databases tab."))
                            .clicked()
                    {
                        let label =
                            if info.description.is_empty() { name.trim_end_matches(".exe").to_owned() } else { info.description.clone() };
                        catalog::track(key, &label);
                        self.worker.change_settings(|s| s.custom_apps.push(crate::config::CustomApp { key: key.into(), label }));
                    }
                });
            });
            TableBuilder::new(ui)
                .id_salt("tree")
                .striped(true)
                .auto_shrink(false)
                .min_scrolled_height(0.0)
                .cell_layout(Layout::left_to_right(Align::Center))
                .column(Column::initial(250.0).at_least(180.0).clip(true).resizable(true))
                .column(Column::remainder().at_least(120.0).clip(true))
                .column(Column::exact(84.0))
                .column(Column::exact(84.0))
                .column(Column::exact(60.0))
                .column(Column::exact(178.0))
                .header(22.0, |mut h| {
                    theme::header(
                        &mut h,
                        &[
                            (t("Processus", "Process"), false),
                            (t("Ligne de commande", "Command line"), false),
                            ("RAM", true),
                            ("Commit", true),
                            ("CPU", true),
                            ("", false),
                        ],
                    )
                })
                .body(|body| {
                    body.rows(30.0, rows.len(), |mut row| {
                        let (branch, p) = &rows[row.index()];
                        let id = (p.pid, p.created);
                        let command = v.command_lines.get(&id).map_or("", |c| &**c);
                        let (eco, paused) = (v.eco.contains(&id), v.paused.contains(&id));
                        row.col(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;
                            if !branch.is_empty() {
                                ui.label(theme::mono(branch).color(theme::BORDER_STRONG));
                            }
                            ui.label(theme::mono(p.pid.to_string()).color(theme::lighten(theme::BLUE)));
                            ui.label(&p.name);
                            if let Some((role, color)) = role(&p.key, command) {
                                theme::badge(ui, role, color);
                            }
                            if paused {
                                theme::badge(ui, t("EN PAUSE", "PAUSED"), theme::AMBER);
                            }
                        });
                        row.col(|ui| drop(theme::clipped(ui, theme::mono(command).size(12.0).color(theme::MUTED))));
                        row.col(|ui| theme::figure(ui, crate::metrics::format_bytes(p.ws), false));
                        row.col(|ui| theme::figure(ui, crate::metrics::format_bytes(p.commit), false));
                        row.col(|ui| theme::figure(ui, theme::percent(p.cpu), p.cpu < 0.1));
                        row.col(|ui| {
                            let refusal = kill_refusal(p, services);
                            let label = format!("{} (PID {})", p.name, p.pid);
                            self.memory_buttons(ui, v, &Target::One(p.pid, p.created), &label, eco, paused, refusal);
                            if theme::icon_button(
                                ui,
                                icons::COPY,
                                theme::MUTED,
                                !command.is_empty(),
                                t("Copier la ligne de commande", "Copy the command line"),
                            ) {
                                ui.ctx().copy_text(command.to_owned());
                            }
                            let kill = Op::KillTree(p.pid, p.created, label.clone());
                            if theme::icon_button(
                                ui,
                                icons::SKULL,
                                theme::RED,
                                refusal.is_none() && !v.is_busy(&kill),
                                refusal.unwrap_or(t("Terminer avec ses enfants", "Kill with its children")),
                            ) {
                                let count = crate::apps::tree(list, p.pid, p.created).len();
                                self.dialog = Some(Dialog::kill(&label, count, "", kill));
                            }
                        });
                    })
                });
        });
    }

    pub(super) fn open_folder(&self, path: &str) {
        self.worker.run(Op::OpenTool {
            label: "explorer",
            file: crate::win::system_exe("explorer.exe"),
            args: format!("/select,\"{path}\""),
        });
    }
}

const MAX_DEPTH: usize = 8;

/// Processes of a group, with everything they started below them if asked.
fn lay_out<'a>(list: &'a [Process], key: &str, tree: bool) -> Vec<(String, &'a Process)> {
    let child = |parent: &Process, p: &Process| p.ppid == parent.pid && p.created >= parent.created && p.pid != parent.pid;
    let mut group: Vec<&Process> = list.iter().filter(|p| p.key == key).collect();
    group.sort_by_key(|p| Reverse(p.commit));
    if !tree {
        return group.into_iter().map(|p| (String::new(), p)).collect();
    }
    fn descend<'a>(
        list: &'a [Process],
        p: &'a Process,
        prefix: &str,
        depth: usize,
        child: &dyn Fn(&Process, &Process) -> bool,
        seen: &mut HashSet<u32>,
        out: &mut Vec<(String, &'a Process)>,
    ) {
        let mut kids: Vec<&Process> = list.iter().filter(|q| child(p, q) && !seen.contains(&q.pid)).collect();
        kids.sort_by_key(|q| Reverse(q.commit));
        let last = kids.len().saturating_sub(1);
        for (i, q) in kids.into_iter().enumerate() {
            if !seen.insert(q.pid) {
                continue;
            }
            out.push((format!("{prefix}{}", if i == last { "\u{2514}\u{2500}" } else { "\u{251C}\u{2500}" }), q));
            if depth < MAX_DEPTH {
                descend(list, q, &format!("{prefix}{}", if i == last { "  " } else { "\u{2502} " }), depth + 1, child, seen, out);
            }
        }
    }
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    // Start from members whose parent is not itself in the group.
    let roots = group.iter().filter(|p| !group.iter().any(|q| child(q, p)));
    for p in roots {
        if seen.insert(p.pid) {
            out.push((String::new(), *p));
            descend(list, p, "", 1, &child, &mut seen, &mut out);
        }
    }
    out
}

/// What a child process is for, guessed from its command line.
fn role(key: &str, command: &str) -> Option<(&'static str, Color32)> {
    let c = command.to_lowercase();
    let has = |x: &str| c.contains(x);
    if key == "git" && has("status") && (has("-uall") || has("--untracked-files=all")) {
        return Some((t("ANALYSE GIT COMPLÈTE", "GIT FULL SCAN"), theme::RED));
    }
    for (mark, label) in [
        ("pylance", "Pylance"),
        ("eslint", "ESLint"),
        ("copilot", "Copilot"),
        ("cspell", "Spell Checker"),
        ("code-spell-checker", "Spell Checker"),
        ("tsserver", "TypeScript"),
        ("jdtls", "Java LSP"),
        ("intelephense", "PHP LSP"),
        ("rust-analyzer", "Rust LSP"),
    ] {
        if has(mark) {
            return Some((label, theme::VIOLET));
        }
    }
    if key == "sourcery" {
        return Some(("Sourcery LSP", theme::VIOLET));
    }
    if has("--type=gpu-process") {
        return Some(("GPU", theme::CYAN));
    }
    if has("extensionhost") || has("extension-process") || has("node.mojom.nodeservice") {
        return Some((t("Extensions", "Extension Host"), theme::VIOLET));
    }
    if has("--type=renderer") || has("-contentproc") {
        return Some((t("Onglet / fenêtre", "Tab / Window"), theme::ORANGE));
    }
    if has("--type=utility") {
        return Some((t("Utilitaire", "Utility Worker"), theme::MUTED));
    }
    if has("--type=crashpad-handler") {
        return Some((t("Rapport d'erreurs", "Crash handler"), theme::MUTED));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tree_layout() {
        let p =
            |pid, ppid, key: &str, commit| Process { pid, ppid, created: i64::from(pid), key: key.into(), commit, ..Default::default() };
        let l = [p(1, 0, "code", 5), p(2, 1, "code", 9), p(3, 1, "git", 7), p(4, 2, "node", 1), p(8, 7, "x", 1)];
        let got: Vec<String> = lay_out(&l, "code", true).iter().map(|(b, p)| format!("{b}{}", p.pid)).collect();
        assert_eq!(got, ["1", "├─2", "│ └─4", "└─3"]);
        assert_eq!(lay_out(&l, "code", false).len(), 2);
    }

    #[test]
    fn roles() {
        assert_eq!(role("git", "git.exe status -z -uall").unwrap().1, theme::RED);
        assert!(role("code", r"Code.exe --type=gpu-process").is_some());
        assert!(role("node", "node server.js").is_none());
    }
}
