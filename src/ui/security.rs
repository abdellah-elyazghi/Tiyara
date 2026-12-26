use super::dialogs::Dialog;
use super::{icons, theme, App, View};
use crate::fileinfo;
use crate::i18n::t;
use crate::metrics::format_bytes as f;
use crate::security::{dossier, Finding, Risk, Signature};
use crate::worker::{Op, Target};
use eframe::egui::*;
use egui_extras::{Column, TableBuilder};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Filter {
    #[default]
    All,
    Suspicious,
    Unsigned,
    Network,
    Running,
    Files,
}

pub struct State {
    filter: Filter,
    search: String,
    recent_files: bool,
    selected: Option<String>,
}

impl Default for State {
    fn default() -> Self {
        Self { filter: Filter::All, search: String::new(), recent_files: true, selected: None }
    }
}

fn risk(r: Risk) -> (&'static str, Color32) {
    match r {
        Risk::High => (t("ÉLEVÉ", "HIGH"), theme::RED),
        Risk::Medium => (t("MOYEN", "MEDIUM"), theme::AMBER),
        Risk::Low => (t("FAIBLE", "LOW"), theme::BLUE),
        Risk::Clean => (t("SAIN", "CLEAN"), theme::GREEN),
    }
}

fn signature_color(s: Signature) -> Color32 {
    match s {
        Signature::Valid => theme::GREEN,
        Signature::Unreadable | Signature::Missing => theme::MUTED,
        Signature::Unsigned | Signature::Expired => theme::AMBER,
        _ => theme::RED,
    }
}

impl App {
    pub(super) fn security(&mut self, ui: &mut Ui, v: &View) {
        let scanning = v.busy.contains("scan");
        ui.horizontal(|ui| {
            let go = theme::primary(&format!("{}  {}", icons::CROSSHAIR, t("Analyser maintenant", "Deep Scan Now")), theme::BLUE)
                .min_size(vec2(0.0, 34.0));
            if ui.add_enabled(!scanning, go).clicked() {
                self.worker.run(Op::Scan { recent_files: self.security.recent_files });
            }
            theme::check(
                ui,
                &mut self.security.recent_files,
                t("Inclure les fichiers récents (14 jours)", "Include recent files (14 days)"),
            );
            if scanning {
                ui.spinner();
                ui.label(theme::muted(&v.scan_progress));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button(t("Sécurité Windows", "Windows Security")).clicked() {
                    self.worker.run(Op::OpenTool {
                        label: "Windows Security",
                        file: "windowsdefender://threat/".into(),
                        args: String::new(),
                    });
                }
                let quick = theme::button(&format!("{}  {}", icons::SHIELD_CHECK, t("Analyse rapide Defender", "Defender Quick Scan")));
                if ui.add_enabled(!v.busy.contains("defender"), quick).clicked() {
                    self.worker.run(Op::DefenderQuick);
                }
            });
        });
        ui.label(theme::muted(t(
            "Ces indices aident à repérer un fichier louche. Ils ne remplacent pas un antivirus ni une analyse hors ligne de Microsoft Defender.",
            "These clues help spot a shady file. They do not replace an antivirus or a Microsoft Defender Offline scan.",
        )).small());
        let Some(scan) = v.scan.clone() else {
            theme::card(ui, |ui| {
                theme::empty(
                    ui,
                    icons::FINGERPRINT,
                    if scanning {
                        t("Analyse en cours...", "Scanning...")
                    } else {
                        t(
                            "Lance une analyse pour vérifier ce qui tourne, ce qui démarre et ce qui vient d'arriver.",
                            "Run a scan to check what runs, what starts and what just arrived.",
                        )
                    },
                )
            });
            return;
        };
        let count = |test: &dyn Fn(&Finding) -> bool| scan.findings.iter().filter(|x| test(x)).count().to_string();
        theme::split(ui, &[1.0; 4], |ui, i| match i {
            0 => theme::stat(ui, &count(&|x| x.risk() == Risk::High), t("Risque élevé", "High risk"), theme::RED),
            1 => theme::stat(ui, &count(&|x| x.signature.bad()), t("Non signés ou invalides", "Unsigned / invalid"), theme::AMBER),
            2 => theme::stat(ui, &count(&|x| !x.remotes.is_empty()), t("Connectés à Internet", "External sockets"), theme::ORANGE),
            _ => theme::stat(
                ui,
                &scan.findings.len().to_string(),
                &tf!("Éléments vérifiés à {}", "Items inspected at {}", scan.time),
                theme::BLUE,
            ),
        });
        let st = &mut self.security;
        ui.horizontal_wrapped(|ui| {
            theme::chips(
                ui,
                &mut st.filter,
                &[
                    (Filter::All, t("Tout", "All")),
                    (Filter::Suspicious, t("Suspects", "Suspicious")),
                    (Filter::Unsigned, t("Non signés", "Unsigned")),
                    (Filter::Network, "Internet"),
                    (Filter::Running, t("En cours", "Running")),
                    (Filter::Files, t("Fichiers et démarrage", "Files & autoruns")),
                ],
            );
            theme::search(ui, &mut st.search, t("Nom, dossier, éditeur", "Name, folder, publisher"), 200.0);
        });
        let search = st.search.trim().to_lowercase();
        let rows: Vec<&Finding> = scan
            .findings
            .iter()
            .filter(|x| match st.filter {
                Filter::All => true,
                Filter::Suspicious => x.risk() >= Risk::Medium,
                Filter::Unsigned => x.signature.bad(),
                Filter::Network => !x.remotes.is_empty(),
                Filter::Running => !x.pids.is_empty(),
                Filter::Files => x.recent || x.autorun.is_some(),
            })
            .filter(|x| x.path.to_lowercase().contains(&search) || x.publisher.to_lowercase().contains(&search))
            .collect();
        let selected = st.selected.as_ref().and_then(|id| scan.findings.iter().find(|x| ident(x) == *id));
        let mut clicked = None;
        let weights: &[f32] = if selected.is_some() { &[1.35, 1.0] } else { &[1.0] };
        let height = ui.available_height();
        theme::split(ui, weights, |ui, i| {
            if let (1, Some(x)) = (i, selected) {
                ui.set_max_height(height);
                ui.set_max_width(ui.available_width());
                self.detail(ui, v, x);
                return;
            }
            theme::card(ui, |ui| {
                ui.set_height(height - 30.0);
                if rows.is_empty() {
                    theme::empty(ui, icons::SHIELD_CHECK, t("Rien dans cette catégorie.", "Nothing in this category."));
                    return;
                }
                TableBuilder::new(ui)
                    .id_salt(selected.is_some())
                    .striped(true)
                    .auto_shrink(false)
                    .min_scrolled_height(0.0)
                    .sense(Sense::click())
                    .cell_layout(Layout::left_to_right(Align::Center))
                    .column(Column::exact(88.0))
                    .column(Column::remainder().at_least(180.0).clip(true))
                    .column(Column::exact(112.0))
                    .column(Column::exact(150.0).clip(true))
                    .header(24.0, |mut h| {
                        theme::header(
                            &mut h,
                            &[
                                (t("Risque", "Risk"), false),
                                (t("Élément", "Item"), false),
                                (t("Signature", "Signature"), false),
                                (t("Éditeur", "Publisher"), false),
                            ],
                        )
                    })
                    .body(|body| {
                        body.rows(42.0, rows.len(), |mut row| {
                            let x = rows[row.index()];
                            row.set_selected(selected.is_some_and(|s| ident(s) == ident(x)));
                            row.col(|ui| {
                                let (text, color) = risk(x.risk());
                                ui.label(theme::mono(format!("{:>3}", x.score)));
                                theme::badge(ui, text, color);
                            });
                            row.col(|ui| {
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 0.0;
                                    ui.add_space(2.0);
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().interact_size.y = 18.0;
                                        ui.label(theme::bold(&x.name));
                                        for (show, icon, tip) in [
                                            (!x.pids.is_empty(), icons::PLAY, t("En cours d'exécution", "Running")),
                                            (x.autorun.is_some(), icons::ROCKET_LAUNCH, t("Démarre avec Windows", "Starts with Windows")),
                                            (x.recent, icons::TIMER, t("Fichier récent", "Recent file")),
                                            (!x.remotes.is_empty(), icons::GLOBE, t("Connecté à Internet", "Connected to the Internet")),
                                        ] {
                                            if show {
                                                ui.label(RichText::new(icon).size(13.0).color(theme::MUTED)).on_hover_text(tip);
                                            }
                                        }
                                    });
                                    theme::clipped(ui, theme::muted(&x.path).small());
                                });
                            });
                            row.col(|ui| drop(theme::badge(ui, x.signature.label(), signature_color(x.signature))));
                            row.col(|ui| drop(theme::clipped(ui, theme::muted(&x.publisher).small())));
                            if row.response().clicked() {
                                clicked = Some(ident(x));
                            }
                        })
                    });
            });
        });
        if clicked.is_some() {
            self.security.selected = clicked;
        }
    }

    fn detail(&mut self, ui: &mut Ui, v: &View, x: &Finding) {
        theme::card(ui, |ui| {
            ui.horizontal(|ui| {
                let (text, color) = risk(x.risk());
                ui.label(theme::bold(&x.name).size(16.0));
                theme::badge(ui, &format!("{text} · {}/100", x.score), color);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if theme::icon_button(ui, icons::X, theme::MUTED, true, t("Fermer", "Close")) {
                        self.security.selected = None;
                    }
                });
            });
            let hash = v.hashes.get(&x.path).cloned();
            ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
                self.detail_buttons(ui, v, x, hash.as_deref());
                ui.add_space(4.0);
                if x.reasons.is_empty() {
                    ui.label(RichText::new(t("Aucun indice suspect.", "No suspicious clue.")).color(theme::lighten(theme::GREEN)));
                }
                for r in &x.reasons {
                    ui.add(Label::new(RichText::new(r).color(theme::lighten(theme::AMBER)).size(13.0)).wrap());
                }
                ui.separator();
                let when = |t: Option<std::time::SystemTime>| t.map(fileinfo::date).unwrap_or_default();
                let pids = x.pids.iter().map(|p| p.0.to_string()).collect::<Vec<_>>().join(", ");
                for (name, value, code) in [
                    (t("Chemin", "Path"), x.path.clone(), true),
                    (t("Signature", "Signature"), format!("{} {}", x.signature.label(), x.publisher), false),
                    (t("Description", "Description"), x.description.clone(), false),
                    (t("Taille", "Size"), if x.size > 0 { f(x.size) } else { String::new() }, false),
                    (t("Créé", "Created"), when(x.created), false),
                    (t("Modifié", "Modified"), when(x.modified), false),
                    ("PID", pids, true),
                    (t("Lancé par", "Parent"), x.parent.clone(), false),
                    (t("Démarrage", "Autorun"), x.autorun.clone().unwrap_or_default(), false),
                    (t("Commande", "Command"), x.command.clone(), true),
                    (t("Connexions", "Remote"), x.remotes.join("\n"), true),
                    ("SHA-256", hash.clone().unwrap_or_default(), true),
                ] {
                    if value.trim().is_empty() {
                        continue;
                    }
                    ui.label(theme::muted(name).small());
                    let text = if code { theme::mono(value).size(12.5) } else { RichText::new(value).size(13.0) };
                    ui.add(Label::new(text).wrap().selectable(true));
                }
            });
        });
    }

    fn detail_buttons(&mut self, ui: &mut Ui, v: &View, x: &Finding, hash: Option<&str>) {
        let exists = x.signature != Signature::Missing;
        let valid_hash = hash.filter(|h| h.len() == 64);
        ui.horizontal_wrapped(|ui| {
            if ui.add_enabled(exists, theme::button(&format!("{}  {}", icons::FOLDER_OPEN, t("Dossier", "Open Folder")))).clicked() {
                self.open_folder(&x.path);
            }
            let scan = theme::button(&format!("{}  {}", icons::SHIELD_CHECK, t("Analyser avec Defender", "Defender Scan File")));
            if ui.add_enabled(exists && !v.busy.contains("defender"), scan).clicked() {
                self.worker.run(Op::DefenderFile(x.path.clone()));
            }
            match valid_hash {
                Some(h) => {
                    if ui
                        .button(format!("{}  VirusTotal", icons::ARROW_SQUARE_OUT))
                        .on_hover_text(t(
                            "Ouvre la page de cette empreinte. Aucun fichier n'est envoyé.",
                            "Opens the page of this fingerprint. No file is uploaded.",
                        ))
                        .clicked()
                    {
                        self.worker.run(Op::OpenTool {
                            label: "VirusTotal",
                            file: format!("https://www.virustotal.com/gui/file/{h}"),
                            args: String::new(),
                        });
                    }
                    if ui.button(format!("{}  {}", icons::COPY, t("Empreinte", "Hash"))).clicked() {
                        ui.ctx().copy_text(h.to_owned());
                    }
                }
                None => {
                    let op = Op::Hash(x.path.clone());
                    if ui
                        .add_enabled(
                            exists && !v.is_busy(&op),
                            theme::button(&format!("{}  {}", icons::FINGERPRINT, t("Calculer l'empreinte", "Compute hash"))),
                        )
                        .clicked()
                    {
                        self.worker.run(op);
                    }
                }
            }
            if ui.button(format!("{}  {}", icons::FILE_TEXT, t("Copier la fiche", "Copy Dossier"))).clicked() {
                ui.ctx().copy_text(dossier(x, hash));
            }
            // Only what is still running, as last seen by the sampler.
            let Some(p) = v.snapshot.processes.iter().find(|p| x.pids.contains(&(p.pid, p.created))) else { return };
            if ui.button(format!("{}  {}", icons::TREE_STRUCTURE, t("Voir l'arbre", "Jump to Tree"))).clicked() {
                self.open_process(&p.key);
            }
            // A fake svchost must be stoppable, even with its protected name.
            let blocked = crate::catalog::is_protected(&p.key) && !x.spoofed || p.pid == std::process::id();
            let paused = v.paused.contains(&(p.pid, p.created));
            let label = format!("{} (PID {})", p.name, p.pid);
            let (icon, text) = if paused { (icons::PLAY, t("Reprendre", "Resume")) } else { (icons::PAUSE, t("Geler", "Freeze")) };
            if ui.add_enabled(!blocked, theme::colored(&format!("{icon}  {text}"), theme::AMBER)).clicked() {
                for id in &x.pids {
                    self.worker.run(Op::Pause(Target::One(id.0, id.1), label.clone(), !paused));
                }
            }
            if ui
                .add_enabled(
                    !blocked,
                    theme::colored(&format!("{}  {}", icons::SKULL, t("Terminer avec ses enfants", "Kill Tree")), theme::RED),
                )
                .clicked()
            {
                self.dialog = Some(Dialog::kill(&label, x.pids.len(), "", Op::KillTree(p.pid, p.created, label.clone())));
            }
        });
    }
}

/// Stable identity of a line across frames.
fn ident(x: &Finding) -> String {
    format!("{}|{}", x.path, x.pids.first().map_or(0, |p| p.0))
}
