use super::{icons, theme, App, Tab, View};
use crate::catalog;
use crate::health::{percent, Fix, Insight, Severity};
use crate::i18n::t;
use crate::metrics::format_bytes as f;
use crate::worker::{Op, Plan, Point, Target, HISTORY};
use eframe::egui::*;

impl App {
    pub(super) fn dashboard(&mut self, ui: &mut Ui, v: &View) {
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = theme::GAP;
            kpis(ui, v);
            breakdown(ui, v);
            charts(ui, v);
            theme::split(ui, &[1.15, 1.0], |ui, i| {
                if i == 0 {
                    self.diagnostics(ui, v);
                } else {
                    self.hogs(ui, v);
                }
            });
        });
    }

    fn diagnostics(&mut self, ui: &mut Ui, v: &View) {
        theme::card(ui, |ui| {
            theme::heading(ui, icons::BELL, t("Diagnostic et solutions", "Diagnostics & quick fixes"), "");
            if v.snapshot.insights.is_empty() {
                theme::empty(ui, icons::CHECK_CIRCLE, t("Tout va bien, rien à signaler.", "All good, nothing to report."));
            }
            for (i, x) in v.snapshot.insights.iter().take(9).enumerate() {
                if i > 0 {
                    ui.separator();
                }
                self.insight(ui, v, x);
            }
        });
    }

    fn insight(&mut self, ui: &mut Ui, v: &View, x: &Insight) {
        let (icon, color) = match x.severity {
            Severity::Critical => (icons::WARNING_CIRCLE, theme::RED),
            Severity::Warning => (icons::WARNING, theme::AMBER),
            Severity::Info => (icons::INFO, theme::BLUE),
        };
        ui.horizontal_top(|ui| {
            ui.label(RichText::new(icon).size(19.0).color(color));
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                ui.label(theme::bold(&x.title));
                ui.add(Label::new(theme::muted(&x.detail).small()).wrap());
                if !x.fixes.is_empty() {
                    ui.horizontal(|ui| {
                        for fix in &x.fixes {
                            self.fix(ui, v, fix);
                        }
                    });
                }
            });
        });
    }

    fn fix(&mut self, ui: &mut Ui, v: &View, fix: &Fix) {
        let link = |ui: &mut Ui, text: &str| ui.add(theme::button(text).small()).clicked();
        match fix {
            Fix::Inspect(key) => {
                if link(ui, t("Inspecter", "Inspect")) {
                    self.open_process(key);
                }
            }
            Fix::Trim(key) => {
                if link(ui, t("Alléger", "Trim")) {
                    self.worker.run(Op::Trim(Target::Group(key.clone()), key.clone()));
                }
            }
            Fix::StopDatabase(key) => {
                let b = theme::colored(t("Arrêter la base", "Stop database"), theme::RED).small();
                let r = ui
                    .add_enabled(v.admin && !v.busy.contains("plan"), b)
                    .on_disabled_hover_text(t("Nécessite le mode administrateur.", "Needs administrator mode."));
                if r.clicked() {
                    let title = catalog::SERVICE_GROUPS.iter().find(|g| g.key == key).map_or("", |g| g.label);
                    self.worker.run(Op::Run(Plan { title: title.into(), stop_groups: [key.clone()].into(), ..Default::default() }));
                }
            }
            Fix::CloseApp(key) => {
                if let Some(app) = catalog::app_by_key(key) {
                    if ui.add_enabled(!v.is_busy(&Op::CloseApp(app)), theme::colored(t("Fermer", "Close"), theme::RED).small()).clicked() {
                        self.worker.run(Op::CloseApp(app));
                    }
                }
            }
            Fix::OpenSecurity => {
                if link(ui, t("Voir", "Review")) {
                    self.tab = Tab::Security;
                }
            }
            Fix::OpenCrashes => {
                if link(ui, t("Voir l'erreur", "See the error")) {
                    self.tab = Tab::DevTools;
                    self.dev.page = super::devtools::Page::Crashes;
                }
            }
            Fix::OpenWsl => {
                if link(ui, t("Limiter ou arrêter WSL2", "Cap or stop WSL2")) {
                    self.tab = Tab::DevTools;
                    self.dev.page = super::devtools::Page::Wsl;
                }
            }
            Fix::OpenLeaks => {
                if link(ui, t("Voir la courbe", "See the trend")) {
                    self.tab = Tab::Automation;
                    self.automation.page = super::automation::Page::Leaks;
                }
            }
        }
    }

    pub(super) fn open_process(&mut self, key: &str) {
        self.tab = Tab::Processes;
        self.processes.search.clear();
        self.processes.category = None;
        self.processes.tree = true;
        self.worker.inspect(Some(key.to_owned()));
    }

    fn hogs(&mut self, ui: &mut Ui, v: &View) {
        theme::card(ui, |ui| {
            theme::heading(
                ui,
                icons::STACK,
                t("Les plus gourmands", "Top memory hogs"),
                t("le plus grand de RAM et commit", "larger of RAM and commit"),
            );
            let size = |g: &crate::metrics::Group| g.ws.max(g.commit);
            let mut top: Vec<_> = v.snapshot.groups.iter().collect();
            top.sort_by_key(|g| std::cmp::Reverse(size(g)));
            let max = top.first().map_or(1, |g| size(g));
            for g in top.into_iter().take(8) {
                let color = theme::category_color(g.category);
                ui.horizontal(|ui| {
                    ui.set_height(33.0);
                    self.app_icon(ui, &g.key, &g.name, color);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        if theme::icon_button(ui, icons::MAGNIFYING_GLASS, theme::MUTED, true, t("Inspecter", "Inspect")) {
                            self.open_process(&g.key);
                        }
                        let op = Op::Trim(Target::Group(g.key.clone()), g.name.clone());
                        if theme::icon_button(ui, icons::BROOM, theme::MUTED, !v.is_busy(&op), t("Alléger", "Trim")) {
                            self.worker.run(op);
                        }
                        ui.add_space(6.0);
                        ui.label(theme::mono(f(size(g))));
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            let room = ui.available_rect_before_wrap();
                            let label = v.info.get(&g.key).map(|i| i.description.as_str()).filter(|d| !d.is_empty()).unwrap_or(&g.name);
                            let galley = ui.painter().layout_job({
                                let mut job = text::LayoutJob::simple_singleline(label.to_owned(), FontId::proportional(13.5), theme::TEXT);
                                job.wrap = text::TextWrapping::truncate_at_width(room.width() - 8.0);
                                job
                            });
                            let top = room.center().y - 14.0;
                            ui.painter().galley(pos2(room.left(), top), galley, theme::TEXT);
                            let y = room.center().y + 9.0;
                            theme::bar(
                                ui.painter(),
                                Rect::from_min_max(pos2(room.left(), y), pos2(room.right() - 12.0, y + 4.0)),
                                size(g) as f32 / max as f32,
                                color,
                            );
                        });
                    });
                });
            }
        });
    }
}

fn line(ui: &mut Ui, name: &str, value: String) {
    ui.horizontal(|ui| {
        ui.spacing_mut().interact_size.y = 18.0;
        ui.label(theme::muted(name).small());
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(theme::mono(value).size(12.5)));
    });
}

fn kpis(ui: &mut Ui, v: &View) {
    let s = &v.snapshot.stats;
    let ram = percent(s.used(), s.total);
    let commit = percent(s.commit, s.commit_limit);
    let leak = s.nonpaged > 1 << 30 || s.paged > 2 << 30;
    let state = |p: f32| {
        if p >= 85.0 {
            t("ÉLEVÉ", "HIGH")
        } else if p >= 70.0 {
            t("SERRÉ", "TIGHT")
        } else {
            t("BON", "HEALTHY")
        }
    };
    theme::split(ui, &[1.0; 4], |ui, i| {
        theme::card(ui, |ui| {
            ui.set_height(112.0);
            ui.spacing_mut().item_spacing.y = 5.0;
            let (title, tag, color) = match i {
                0 => (t("RAM physique", "Physical RAM"), state(ram), theme::pressure(ram)),
                1 => (t("Commit privé", "Private Commit"), state(commit), theme::pressure(commit)),
                2 => (t("CPU et activité", "CPU & Activity"), "", theme::pressure(s.cpu)),
                _ => (
                    t("Noyau et fuites", "Kernel & Leak Check"),
                    if leak { t("À VÉRIFIER", "CHECK") } else { "OK" },
                    if leak { theme::RED } else { theme::GREEN },
                ),
            };
            ui.horizontal(|ui| {
                ui.label(theme::bold(title));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if !tag.is_empty() {
                        theme::badge(ui, tag, color);
                    }
                });
            });
            let rows = match i {
                0 => vec![(t("Utilisée", "Used"), f(s.used())), (t("Libre", "Free"), f(s.available)), ("Total", f(s.total))],
                1 => vec![
                    (t("Réservé", "Committed"), f(s.commit)),
                    (t("Limite", "Limit"), f(s.commit_limit)),
                    ("Pagefile", f(s.pagefile_used)),
                ],
                2 => vec![
                    (t("Processus", "Processes"), s.processes.to_string()),
                    ("Threads", s.threads.to_string()),
                    ("Handles", s.handles.to_string()),
                ],
                _ => vec![("Nonpaged Pool", f(s.nonpaged)), ("Paged Pool", f(s.paged)), (t("Cache système", "System Cache"), f(s.cache))],
            };
            let gauge = [ram, commit, s.cpu].get(i).copied();
            ui.horizontal(|ui| {
                if let Some(p) = gauge {
                    ui.push_id(i, |ui| theme::ring(ui, if ui.available_width() < 215.0 { 58.0 } else { 78.0 }, p, theme::pressure(p)));
                    ui.add_space(4.0);
                }
                ui.vertical(|ui| {
                    ui.add_space(6.0);
                    rows.into_iter().for_each(|(n, x)| line(ui, n, x));
                });
            });
        });
    });
}

fn breakdown(ui: &mut Ui, v: &View) {
    let s = &v.snapshot.stats;
    theme::card(ui, |ui| {
        ui.horizontal(|ui| {
            theme::heading(ui, icons::MEMORY, t("Qui occupe la RAM", "Who is using the RAM"), "");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let gap = s.commit.saturating_sub(s.used());
                ui.label(theme::muted(tf!("{} réservés au-delà de la RAM active", "{} committed beyond active RAM", f(gap))).small())
                    .on_hover_text(t(
                        "Mémoire promise aux programmes mais pas en RAM : jamais utilisée, ou envoyée dans le pagefile.",
                        "Memory promised to programs but not in RAM: never touched, or moved to the pagefile.",
                    ));
            });
        });
        let parts = v.snapshot.breakdown();
        let items: Vec<_> = parts
            .iter()
            .map(|(c, b)| (c.label(), *b, theme::category_color(*c)))
            .chain([(t("RAM libre", "Free RAM"), s.available, theme::BORDER)])
            .collect();
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
        let mut x = rect.left();
        for (label, bytes, color) in &items {
            let width = rect.width() * percent(*bytes, s.total) / 100.0;
            let piece = Rect::from_min_size(pos2(x, rect.top()), vec2(width, rect.height()));
            x += width;
            if width < 2.0 {
                continue;
            }
            let r = ui.interact(piece, ui.id().with(label), Sense::hover());
            let fill = if r.hovered() { theme::lighten(*color) } else { *color };
            ui.painter().rect_filled(piece.shrink2(vec2(1.0, 0.0)), 4.0, fill);
            r.on_hover_text(format!("{label} : {} ({:.0}%)", f(*bytes), percent(*bytes, s.total)));
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            for (label, bytes, color) in &items {
                // One block per entry, so that a line never breaks inside one.
                let name = ui.painter().layout_no_wrap((*label).to_owned(), FontId::proportional(12.0), theme::MUTED);
                let size = ui.painter().layout_no_wrap(f(*bytes), FontId::monospace(12.0), theme::TEXT);
                let (rect, _) = ui.allocate_exact_size(vec2(name.size().x + size.size().x + 30.0, 20.0), Sense::hover());
                let p = ui.painter();
                let y = rect.center().y;
                p.rect_filled(Rect::from_center_size(pos2(rect.left() + 5.0, y), Vec2::splat(10.0)), 3.0, *color);
                let after = rect.left() + 21.0 + name.size().x;
                p.galley(pos2(rect.left() + 15.0, y - name.size().y / 2.0), name, theme::MUTED);
                p.galley(pos2(after, y - size.size().y / 2.0), size, theme::TEXT);
            }
        });
    });
}

fn charts(ui: &mut Ui, v: &View) {
    let series = |pick: fn(&Point) -> f32| v.history.iter().map(pick).collect::<Vec<_>>();
    theme::split(ui, &[1.0, 1.0], |ui, i| {
        theme::card(ui, |ui| {
            let legend = |ui: &mut Ui, name: &str, color: Color32| {
                ui.label(RichText::new(name).small().color(theme::lighten(color)));
            };
            ui.horizontal(|ui| {
                theme::heading(
                    ui,
                    icons::CHART_LINE_UP,
                    if i == 0 { t("Mémoire", "Memory") } else { "CPU" },
                    t("2 dernières minutes", "last 2 minutes"),
                );
                if i == 0 {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        legend(ui, "Commit", theme::PINK);
                        legend(ui, "RAM", theme::BLUE);
                    });
                }
            });
            if i == 0 {
                theme::area_chart(ui, 104.0, HISTORY, &[(theme::PINK, series(|p| p.commit)), (theme::BLUE, series(|p| p.ram))]);
            } else {
                theme::area_chart(ui, 104.0, HISTORY, &[(theme::VIOLET, series(|p| p.cpu))]);
            }
        });
    });
}
