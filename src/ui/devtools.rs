use super::dialogs::Dialog;
use super::{icons, theme, App, View};
use crate::apps::kill_refusal;
use crate::i18n::t;
use crate::metrics::format_bytes as f;
use crate::ports::{is_loopback, Scope, Socket};
use crate::worker::{Op, Target};
use crate::{win, wsl};
use eframe::egui::*;
use egui_extras::{Column, TableBuilder};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Page {
    #[default]
    Ports,
    Crashes,
    Wsl,
}

#[derive(Default)]
pub struct State {
    pub page: Page,
    search: String,
    listening: bool,
    external: bool,
    hide_local: bool,
    minutes: Option<u32>,
    limits: Option<wsl::Limits>,
    limits_note: String,
}

fn scope(s: Scope) -> (&'static str, Color32, &'static str) {
    match s {
        Scope::Local => (t("CE PC", "LOCAL"), theme::GREEN, t("Accessible seulement depuis ce PC.", "Reachable from this PC only.")),
        Scope::Lan => (t("RÉSEAU LOCAL", "LAN"), theme::BLUE, t("Réseau local ou VPN.", "Local network or VPN.")),
        Scope::AllInterfaces => (
            t("TOUTES CARTES", "ALL IF"),
            theme::AMBER,
            t(
                "Écoute sur toutes les cartes réseau : le pare-feu décide qui peut entrer.",
                "Listens on every network card: the firewall decides who gets in.",
            ),
        ),
        Scope::External => ("INTERNET", theme::ORANGE, t("Connecté à une adresse Internet.", "Connected to an Internet address.")),
    }
}

impl App {
    pub(super) fn devtools(&mut self, ui: &mut Ui, v: &View) {
        ui.horizontal(|ui| {
            theme::chips(
                ui,
                &mut self.dev.page,
                &[
                    (Page::Ports, t("Ports et connexions", "Ports & connections")),
                    (Page::Crashes, t("Plantages en boucle", "Crash loops")),
                    (Page::Wsl, "WSL2 / Docker"),
                ],
            )
        });
        ui.add_space(4.0);
        match self.dev.page {
            Page::Ports => self.ports(ui, v),
            Page::Crashes => self.crashes(ui, v),
            Page::Wsl => self.wsl(ui, v),
        }
    }

    fn ports(&mut self, ui: &mut Ui, v: &View) {
        let st = &mut self.dev;
        ui.horizontal(|ui| {
            theme::search(ui, &mut st.search, t("Port, adresse, programme, PID", "Port, address, program, PID"), 240.0);
            theme::check(ui, &mut st.listening, t("En écoute seulement", "Listening only"));
            theme::check(ui, &mut st.external, t("Internet seulement", "External only"));
            theme::check(ui, &mut st.hide_local, t("Masquer localhost", "Hide localhost"));
        });
        let names: HashMap<u32, &crate::metrics::Process> = v.snapshot.processes.iter().map(|p| (p.pid, p)).collect();
        let owner = |s: &Socket| names.get(&s.pid).map_or(if s.pid == 0 { "\u{2014}" } else { "?" }, |p| p.name.as_str());
        let search = st.search.trim().to_lowercase();
        let rows: Vec<&Socket> = v
            .ports
            .iter()
            .filter(|s| !st.listening || s.listening())
            .filter(|s| !st.external || s.scope() == Scope::External)
            .filter(|s| !st.hide_local || !(is_loopback(s.local) || s.scope() == Scope::Local))
            .filter(|s| {
                search.is_empty()
                    || s.port.to_string().starts_with(&search)
                    || s.pid.to_string() == search
                    || owner(s).to_lowercase().contains(&search)
                    || s.local.to_string().contains(&search)
                    || s.remote.is_some_and(|(ip, p)| ip.to_string().contains(&search) || p.to_string() == search)
            })
            .collect();
        let services: HashSet<u32> = v.snapshot.services.iter().map(|s| s.pid).filter(|p| *p != 0).collect();
        theme::card(ui, |ui| {
            if rows.is_empty() {
                theme::empty(ui, icons::PLUGS, t("Aucune connexion ne correspond.", "No matching connection."));
                return;
            }
            TableBuilder::new(ui)
                .striped(true)
                .auto_shrink(false)
                .min_scrolled_height(0.0)
                .cell_layout(Layout::left_to_right(Align::Center))
                .column(Column::exact(52.0))
                .column(Column::exact(70.0))
                .column(Column::initial(170.0).at_least(90.0).clip(true).resizable(true))
                .column(Column::initial(210.0).at_least(90.0).clip(true).resizable(true))
                .column(Column::exact(110.0))
                .column(Column::exact(124.0))
                .column(Column::remainder().at_least(150.0).clip(true))
                .column(Column::exact(94.0))
                .header(24.0, |mut h| {
                    theme::header(
                        &mut h,
                        &[
                            ("", false),
                            ("Port", true),
                            (t("Adresse locale", "Local address"), false),
                            (t("Distant", "Remote"), false),
                            (t("État", "State"), false),
                            (t("Portée", "Scope"), false),
                            (t("Programme", "Program"), false),
                            ("", false),
                        ],
                    )
                })
                .body(|body| {
                    body.rows(32.0, rows.len(), |mut row| {
                        let s = rows[row.index()];
                        let p = names.get(&s.pid);
                        row.col(|ui| {
                            drop(theme::badge(ui, if s.udp { "UDP" } else { "TCP" }, if s.udp { theme::MUTED } else { theme::BLUE }))
                        });
                        row.col(|ui| theme::figure(ui, s.port.to_string(), false));
                        row.col(|ui| drop(theme::clipped(ui, theme::mono(s.local.to_string()).size(12.5).color(theme::MUTED))));
                        row.col(|ui| {
                            drop(theme::clipped(ui, theme::mono(s.remote.map_or(String::new(), |(ip, p)| format!("{ip}:{p}"))).size(12.5)))
                        });
                        row.col(|ui| drop(ui.label(theme::muted(s.state).small())));
                        row.col(|ui| {
                            let (text, color, tip) = scope(s.scope());
                            theme::badge(ui, text, color).on_hover_text(tip);
                        });
                        row.col(|ui| {
                            if let Some(p) = p {
                                self.app_icon(ui, &p.key, &p.name, theme::BLUE);
                            }
                            theme::clipped(ui, format!("{}  ({})", owner(s), s.pid));
                        });
                        row.col(|ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            let Some(p) = p else { return };
                            if theme::icon_button(ui, icons::MAGNIFYING_GLASS, theme::MUTED, true, t("Inspecter", "Inspect")) {
                                self.open_process(&p.key);
                            }
                            if theme::icon_button(ui, icons::COPY, theme::MUTED, true, t("Copier", "Copy")) {
                                let remote = s.remote.map_or(String::new(), |(ip, p)| format!(" -> {ip}:{p}"));
                                ui.ctx().copy_text(format!(
                                    "{} {}:{}{remote} {} {} (PID {})",
                                    if s.udp { "UDP" } else { "TCP" },
                                    s.local,
                                    s.port,
                                    s.state,
                                    p.name,
                                    p.pid
                                ));
                            }
                            let refusal = kill_refusal(p, &services);
                            let label = format!("{} (PID {})", p.name, p.pid);
                            if theme::icon_button(
                                ui,
                                icons::SKULL,
                                theme::RED,
                                refusal.is_none(),
                                refusal.unwrap_or(t("Terminer ce programme et libérer le port", "Kill this program and free the port")),
                            ) {
                                self.dialog = Some(Dialog::kill(&label, 1, "", Op::Kill(Target::One(p.pid, p.created), label.clone())));
                            }
                        });
                    })
                });
        });
    }

    fn crashes(&mut self, ui: &mut Ui, v: &View) {
        let minutes = self.dev.minutes.unwrap_or(60);
        ui.horizontal(|ui| {
            ui.label(t("Chercher sur", "Look back"));
            for m in [15, 30, 60] {
                if theme::chip(ui, minutes == m, &format!("{m} min")) {
                    self.dev.minutes = Some(m);
                    self.worker.run(Op::Crashes(m));
                }
            }
            if ui
                .add_enabled(
                    !v.busy.contains("crashes"),
                    theme::button(&format!("{}  {}", icons::ARROWS_CLOCKWISE, t("Relire", "Refresh"))),
                )
                .clicked()
            {
                self.worker.run(Op::Crashes(minutes));
            }
            if v.busy.contains("crashes") {
                ui.spinner();
            }
        });
        ui.label(
            theme::muted(t(
                "Programmes et services qui plantent sans rien afficher, d'après le journal de Windows.",
                "Programs and services that crash without a message, from the Windows event log.",
            ))
            .small(),
        );
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            if v.crashes.is_empty() {
                theme::card(ui, |ui| theme::empty(ui, icons::CHECK_CIRCLE, t("Aucun plantage récent.", "No recent crash.")));
            }
            for c in v.crashes.iter() {
                theme::card(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(if c.service { icons::GEAR_SIX } else { icons::BUG }).size(20.0).color(if c.looping() {
                            theme::RED
                        } else {
                            theme::AMBER
                        }));
                        ui.label(theme::bold(&c.name));
                        let (text, color) =
                            if c.looping() { (t("EN BOUCLE", "LOOPING"), theme::RED) } else { (t("A PLANTÉ", "CRASHED"), theme::AMBER) };
                        theme::badge(ui, text, color);
                        ui.label(theme::muted(tf!(
                            "{} fois, dernier à {} UTC",
                            "{} times, last at {} UTC",
                            c.count,
                            c.last.get(11..19).unwrap_or("")
                        )));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if theme::icon_button(ui, icons::COPY, theme::MUTED, true, t("Copier l'erreur", "Copy the error")) {
                                ui.ctx().copy_text(format!("{} x{} {} {}", c.name, c.count, c.last, c.detail));
                            }
                        });
                    });
                    ui.add(Label::new(theme::mono(&c.detail).size(12.5).color(theme::MUTED)).wrap());
                });
            }
        });
    }

    fn wsl(&mut self, ui: &mut Ui, v: &View) {
        let (ram, commit) =
            v.snapshot.groups.iter().filter(|g| g.key.starts_with("vmmem")).fold((0, 0), |t, g| (t.0 + g.ws, t.1 + g.commit));
        let on = ram + commit > 0;
        theme::split(ui, &[1.0, 1.4], |ui, i| {
            if i == 0 {
                theme::card(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 10.0;
                    ui.horizontal(|ui| {
                        theme::heading(ui, icons::CUBE, t("Machine WSL2", "WSL2 machine"), "");
                        theme::badge(
                            ui,
                            if on { t("EN MARCHE", "RUNNING") } else { t("ARRÊTÉE", "STOPPED") },
                            if on { theme::GREEN } else { theme::MUTED },
                        );
                    });
                    ui.label(theme::bold(if on { f(ram.max(commit)) } else { "\u{2014}".into() }).size(28.0));
                    ui.label(
                        theme::muted(t("mémoire occupée par WSL2 et Docker Desktop", "memory used by WSL2 and Docker Desktop")).small(),
                    );
                    let stop = theme::primary(
                        &format!("{}  {}", icons::POWER, t("Arrêter WSL2 et Docker", "Shut down WSL2 & Docker")),
                        theme::RED,
                    );
                    if ui.add_enabled(!v.busy.contains("wsl"), stop.min_size(vec2(0.0, 34.0))).clicked() {
                        self.dialog = Some(Dialog::confirm(
                            t("Arrêter WSL2 ?", "Shut down WSL2?").into(),
                            t("Tous les terminaux Linux et tous les conteneurs Docker s'arrêtent. Tes fichiers restent intacts, mais enregistre ce qui est ouvert.", "Every Linux terminal and Docker container stops. Your files stay intact, but save what is open.").into(),
                            t("Arrêter", "Shut down"),
                            Op::WslShutdown,
                        ));
                    }
                });
                return;
            }
            theme::card(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 10.0;
                theme::heading(ui, icons::SLIDERS, t("Limites", "Limits"), ".wslconfig");
                ui.label(
                    theme::muted(t(
                        "Vide = choix de Windows (la moitié de la RAM). Avec 16 Go, 4 à 6 Go suffisent souvent.",
                        "Empty = Windows decides (half the RAM). With 16 GB, 4 to 6 GB is often enough.",
                    ))
                    .small(),
                );
                let st = &mut self.dev;
                let limits = st.limits.get_or_insert_with(wsl::load);
                Grid::new("wsl").num_columns(2).spacing([18.0, 9.0]).show(ui, |ui| {
                    for (label, hint, value) in [
                        (t("Mémoire maximale", "Memory cap"), "6GB", &mut limits.memory),
                        ("Swap", "2GB", &mut limits.swap),
                        (t("Processeurs", "Processors"), "4", &mut limits.processors),
                    ] {
                        ui.label(label);
                        ui.add(
                            TextEdit::singleline(value)
                                .hint_text(hint)
                                .font(TextStyle::Monospace)
                                .desired_width(130.0)
                                .margin(Margin::symmetric(9, 5)),
                        );
                        ui.end_row();
                    }
                    ui.label(t("Rendre la mémoire inutilisée", "Give back unused memory"));
                    let current = if limits.reclaim.is_empty() { t("(par défaut)", "(default)") } else { &limits.reclaim }.to_owned();
                    ComboBox::from_id_salt("reclaim").width(146.0).selected_text(current).show_ui(ui, |ui| {
                        for x in ["", "gradual", "dropCache", "disabled"] {
                            ui.selectable_value(
                                &mut limits.reclaim,
                                x.to_owned(),
                                if x.is_empty() { t("(par défaut)", "(default)") } else { x },
                            );
                        }
                    });
                    ui.end_row();
                });
                ui.horizontal(|ui| {
                    let save = theme::primary(&format!("{}  {}", icons::FLOPPY_DISK, t("Enregistrer", "Save")), theme::BLUE);
                    if ui
                        .add_enabled(limits.valid(), save)
                        .on_disabled_hover_text(t("Écris par exemple 6GB ou 512MB.", "Write for example 6GB or 512MB."))
                        .clicked()
                    {
                        st.limits_note = match limits.save() {
                            Ok(()) => t("Enregistré. Arrête WSL2 pour appliquer.", "Saved. Shut down WSL2 to apply.").into(),
                            Err(e) => e,
                        };
                    }
                    if ui.button(t("Ouvrir le fichier", "Open file")).clicked() {
                        let path = wsl::path().to_string_lossy().into_owned();
                        self.worker.run(Op::OpenTool {
                            label: ".wslconfig",
                            file: win::system_exe(r"System32\notepad.exe"),
                            args: format!("\"{path}\""),
                        });
                    }
                    if theme::icon_button(ui, icons::ARROWS_CLOCKWISE, theme::MUTED, true, t("Relire le fichier", "Reload the file")) {
                        *limits = wsl::load();
                        st.limits_note.clear();
                    }
                    ui.label(theme::muted(&st.limits_note).small());
                });
            });
        });
    }
}
