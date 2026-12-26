use super::{icons, theme, App, View};
use crate::i18n::t;
use crate::metrics::format_bytes as f;
use crate::pchealth::{battery, drives};
use crate::worker::Op;
use eframe::egui::*;

fn line(ui: &mut Ui, name: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.label(theme::muted(name));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(theme::bold(value)));
    });
}

fn heat(c: f32) -> Color32 {
    theme::pressure(if c >= 85.0 {
        90.0
    } else if c >= 70.0 {
        75.0
    } else {
        10.0
    })
}

impl App {
    pub(super) fn pc_health(&mut self, ui: &mut Ui, v: &View) {
        let busy = v.busy.contains("pchealth");
        if v.pc.is_none() && !busy {
            self.worker.run(Op::PcHealth);
        }
        ui.horizontal(|ui| {
            if ui
                .add_enabled(!busy, theme::button(&format!("{}  {}", icons::ARROWS_CLOCKWISE, t("Mesurer à nouveau", "Measure again"))))
                .clicked()
            {
                self.worker.run(Op::PcHealth);
            }
            if busy {
                ui.spinner();
                ui.label(theme::muted(t("Lecture des capteurs...", "Reading the sensors...")));
            } else if let Some(p) = &v.pc {
                ui.label(theme::muted(tf!("Mesuré à {}", "Measured at {}", p.time)).small());
            }
        });
        ui.add_space(4.0);
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = theme::GAP;
            theme::split(ui, &[1.0, 1.0], |ui, i| {
                theme::card(ui, |ui| {
                    ui.set_min_height(210.0);
                    ui.spacing_mut().item_spacing.y = 9.0;
                    if i == 0 {
                        battery_card(ui, v)
                    } else {
                        temperature_card(ui, v, busy)
                    }
                });
            });
            theme::card(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 9.0;
                ui.horizontal(|ui| {
                    theme::heading(ui, icons::HARD_DRIVE, t("Espace disque", "Disk space"), "");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button(t("Nettoyer", "Clean up")).clicked() {
                            self.tab = super::Tab::Cleaning;
                        }
                    });
                });
                for d in drives() {
                    let used = (d.total - d.free) as f32 / d.total as f32;
                    ui.horizontal(|ui| {
                        ui.label(theme::bold(format!("{}:", d.letter)));
                        ui.label(theme::muted(&d.label));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(tf!("{} libres sur {}", "{} free of {}", f(d.free), f(d.total)));
                        });
                    });
                    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 9.0), Sense::hover());
                    theme::bar(ui.painter(), r, used, theme::pressure(used * 100.0));
                }
            });
            let disks = v.pc.as_ref().map(|p| p.disks.clone()).unwrap_or_default();
            if disks.is_empty() {
                return;
            }
            theme::card(ui, |ui| {
                theme::heading(
                    ui,
                    icons::HEARTBEAT,
                    t("État des disques", "Drive condition"),
                    t("d'après le disque lui-même", "as reported by the drive itself"),
                );
                Grid::new("disks").num_columns(5).striped(true).spacing([26.0, 9.0]).show(ui, |ui| {
                    for d in &disks {
                        ui.label(theme::bold(&d.n));
                        let good = d.h.eq_ignore_ascii_case("healthy");
                        theme::badge(
                            ui,
                            if good { t("EN BON ÉTAT", "HEALTHY") } else { &d.h },
                            if good { theme::GREEN } else { theme::RED },
                        );
                        ui.label(d.t.map_or(String::new(), |c| format!("{c:.0} °C")));
                        ui.label(d.w.map_or(String::new(), |w| tf!("usé à {w:.0} %", "{w:.0}% worn")));
                        ui.label(theme::muted(d.o.map_or(String::new(), |h| tf!("{h} h de service", "{h} h powered on"))));
                        ui.end_row();
                    }
                });
            });
        });
    }
}

fn battery_card(ui: &mut Ui, v: &View) {
    theme::heading(ui, icons::BATTERY_HIGH, t("Batterie", "Battery"), "");
    let Some(b) = battery() else {
        theme::empty(ui, icons::PLUGS, t("Aucune batterie détectée.", "No battery detected."));
        return;
    };
    ui.horizontal(|ui| {
        let level = f32::from(b.percent);
        theme::ring(ui, 96.0, level, if level <= 20.0 && !b.plugged { theme::PINK } else { theme::BLUE });
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            let state = if b.charging {
                t("En charge", "Charging")
            } else if b.plugged {
                t("Sur secteur", "Plugged in")
            } else {
                t("Sur batterie", "On battery")
            };
            line(ui, t("État", "State"), state);
            if let Some(m) = b.minutes_left {
                line(ui, t("Autonomie", "Time left"), &format!("{} h {:02}", m / 60, m % 60));
            }
            if let Some(w) = v.pc.as_ref().and_then(|p| p.wear) {
                let health = (w.full as f64 / w.design as f64 * 100.0).min(100.0);
                line(ui, t("Capacité restante", "Capacity left"), &format!("{health:.0} %"));
                if w.cycles > 0 {
                    line(ui, t("Cycles de charge", "Charge cycles"), &w.cycles.to_string());
                }
            }
        });
    });
    if let Some(w) = v.pc.as_ref().and_then(|p| p.wear) {
        let health = w.full as f64 / w.design as f64;
        let text = if health >= 0.8 {
            t("La batterie est en bon état.", "The battery is in good shape.")
        } else if health >= 0.6 {
            t("Elle a vieilli : l'autonomie a nettement baissé.", "It has aged: battery life is clearly lower.")
        } else {
            t("Très usée : pense à la remplacer.", "Heavily worn: consider replacing it.")
        };
        ui.add(Label::new(theme::muted(text).small()).wrap());
    }
}

fn temperature_card(ui: &mut Ui, v: &View, busy: bool) {
    theme::heading(ui, icons::THERMOMETER, t("Températures", "Temperatures"), "");
    let Some(p) = &v.pc else {
        if busy {
            ui.spinner();
        }
        return;
    };
    let readings: Vec<(String, f32)> = p
        .zones
        .iter()
        .map(|(n, c)| (tf!("Zone {n}", "Zone {n}"), *c))
        .chain(p.disks.iter().filter_map(|d| d.t.map(|c| (d.n.clone(), c))))
        .collect();
    for (name, c) in &readings {
        ui.horizontal(|ui| {
            theme::clipped_to(ui, name, 200.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(theme::bold(format!("{c:.0} °C")).size(17.0).color(heat(*c)))
            });
        });
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), Sense::hover());
        theme::bar(ui.painter(), r, c / 100.0, heat(*c));
    }
    if p.zones.is_empty() {
        let text = if v.admin {
            t(
                "Ce PC ne donne pas la température du processeur à Windows. C'est courant sur les portables.",
                "This PC does not report its processor temperature to Windows. This is common on laptops.",
            )
        } else {
            t("Passe en administrateur pour lire la température du PC.", "Relaunch as administrator to read the PC temperature.")
        };
        ui.add(Label::new(theme::muted(text)).wrap());
    } else {
        ui.add(
            Label::new(
                theme::muted(t(
                    "Zone = capteur de la carte mère, proche du processeur selon les modèles.",
                    "Zone = motherboard sensor, close to the processor on some models.",
                ))
                .small(),
            )
            .wrap(),
        );
    }
}
