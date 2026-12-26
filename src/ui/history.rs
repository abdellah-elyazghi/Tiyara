use super::{icons, theme, App, View};
use crate::history::{local, DAYS};
use crate::i18n::{english, t};
use crate::metrics::format_bytes as f;
use eframe::egui::*;

#[derive(Default)]
pub struct State {
    week: bool,
}

fn weekday(i: usize) -> &'static str {
    let fr = ["lun.", "mar.", "mer.", "jeu.", "ven.", "sam.", "dim."];
    let en = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    if english() {
        en[i]
    } else {
        fr[i]
    }
}

fn when(minute: i64, offset: i64) -> String {
    let (w, d, m, h, min) = local(minute, offset);
    format!("{} {d:02}/{m:02} {h:02}:{min:02}", weekday(w))
}

fn lasting(minutes: i64) -> String {
    if minutes >= 60 {
        format!("{} h {:02}", minutes / 60, minutes % 60)
    } else {
        format!("{minutes} min")
    }
}

/// From dark violet to neon pink.
fn heat_color(ram: f32) -> Color32 {
    let middle = Color32::from_rgb(0x7A, 0x48, 0xD6);
    let x = ((ram - 40.0) / 50.0).clamp(0.0, 1.0);
    if x < 0.55 {
        theme::BORDER.lerp_to_gamma(middle, x / 0.55)
    } else {
        middle.lerp_to_gamma(theme::PINK, (x - 0.55) / 0.45)
    }
}

impl App {
    pub(super) fn history(&mut self, ui: &mut Ui, v: &View) {
        let s = v.summary.clone();
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = theme::GAP;
            theme::split(ui, &[1.0; 3], |ui, i| match i {
                0 => theme::stat(ui, &lasting(s.minutes as i64), t("enregistrées sur 7 jours", "recorded over 7 days"), theme::BLUE),
                1 => theme::stat(ui, &lasting(s.saturated as i64), t("avec la RAM au-dessus de 85 %", "with RAM above 85%"), theme::PINK),
                _ => theme::stat(
                    ui,
                    s.culprits.first().map_or("\u{2014}", |c| &c.0),
                    t("programme le plus souvent en cause", "program most often to blame"),
                    theme::AMBER,
                ),
            });
            theme::card(ui, |ui| {
                ui.horizontal(|ui| {
                    theme::heading(ui, icons::CHART_LINE_UP, t("RAM et commit", "RAM and commit"), "");
                    theme::chips(ui, &mut self.history.week, &[(false, t("24 heures", "24 hours")), (true, t("7 jours", "7 days"))]);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new("Commit").small().color(theme::lighten(theme::PINK)));
                        ui.label(RichText::new("RAM").small().color(theme::lighten(theme::BLUE)));
                    });
                });
                let (data, span) = if self.history.week { (&s.week, DAYS as i64 * 1440) } else { (&s.day, 1440) };
                chart(ui, data, s.now - span, span, s.offset);
            });
            theme::card(ui, |ui| {
                theme::heading(
                    ui,
                    icons::CALENDAR_BLANK,
                    t("Quand la RAM se remplit", "When RAM fills up"),
                    t("moyenne par heure ; plus c'est rose, plus c'est plein", "hourly average; the pinker, the fuller"),
                );
                heatmap(ui, &s);
            });
            theme::split(ui, &[1.3, 1.0], |ui, i| {
                theme::card(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    if i == 1 {
                        theme::heading(ui, icons::STACK, t("À cause de quoi", "What causes it"), "");
                        if s.culprits.is_empty() {
                            theme::empty(ui, icons::CHECK_CIRCLE, t("Aucune saturation enregistrée.", "No saturation recorded."));
                        }
                        let max = s.culprits.iter().map(|c| c.2).max().unwrap_or(1);
                        for (name, minutes, mb) in &s.culprits {
                            ui.horizontal(|ui| {
                                theme::clipped_to(ui, name, 150.0);
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(theme::mono(f(u64::from(*mb) << 20)));
                                    ui.label(theme::muted(lasting(*minutes as i64)).small());
                                });
                            });
                            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 5.0), Sense::hover());
                            theme::bar(ui.painter(), r, *mb as f32 / max as f32, theme::PINK);
                        }
                        return;
                    }
                    theme::heading(
                        ui,
                        icons::WARNING,
                        t("Moments de saturation", "Saturated moments"),
                        t("RAM au-dessus de 85 % pendant 3 min ou plus", "RAM above 85% for 3 min or more"),
                    );
                    if s.peaks.is_empty() {
                        theme::empty(ui, icons::CHECK_CIRCLE, t("Rien à signaler pour l'instant.", "Nothing to report so far."));
                    }
                    Grid::new("peaks").num_columns(4).striped(true).spacing([18.0, 7.0]).show(ui, |ui| {
                        for p in s.peaks.iter().take(12) {
                            ui.label(when(p.start, s.offset));
                            ui.label(theme::muted(lasting(p.end - p.start + 1)));
                            ui.label(theme::mono(format!("{}%", p.max)).color(theme::PINK));
                            ui.label(format!("{} ({})", p.culprit, f(u64::from(p.mb) << 20)));
                            ui.end_row();
                        }
                    });
                });
            });
        });
    }
}

fn chart(ui: &mut Ui, data: &[Option<[f32; 2]>], from: i64, span: i64, offset: i64) {
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 170.0), Sense::hover());
    let p = ui.painter();
    let plot = Rect::from_min_max(rect.min + vec2(30.0, 6.0), rect.max - vec2(4.0, 20.0));
    for mark in [0, 50, 85, 100] {
        let y = plot.bottom() - plot.height() * mark as f32 / 100.0;
        let color = if mark == 85 { theme::tint(theme::PINK, 110) } else { theme::BORDER };
        p.hline(plot.x_range(), y, Stroke::new(1.0_f32, color));
        if mark != 100 {
            p.text(pos2(rect.left(), y), Align2::LEFT_CENTER, mark.to_string(), FontId::monospace(10.5), theme::MUTED);
        }
    }
    // Round local hours (or midnights) as marks.
    let step = if span > 1440 { 1440 } else { 240 };
    let mut at = (from + offset).div_euclid(step) * step + step - offset;
    while at < from + span {
        let x = plot.left() + plot.width() * (at - from) as f32 / span as f32;
        p.vline(x, plot.y_range(), Stroke::new(1.0_f32, theme::tint(theme::BORDER, 140)));
        let (w, d, _, h, _) = local(at, offset);
        let text = if span > 1440 { format!("{} {d}", weekday(w)) } else { format!("{h} h") };
        p.text(pos2(x, rect.bottom()), Align2::CENTER_BOTTOM, text, FontId::proportional(11.0), theme::MUTED);
        at += step;
    }
    let width = plot.width() / data.len() as f32;
    let point = |i: usize, v: f32| pos2(plot.left() + (i as f32 + 0.5) * width, plot.bottom() - plot.height() * v / 100.0);
    for (k, color) in [(1, theme::PINK), (0, theme::BLUE)] {
        let mut line = Vec::new();
        for i in 0..=data.len() {
            match data.get(i).copied().flatten() {
                Some(v) => line.push(point(i, v[k])),
                None if line.len() > 1 => drop(p.line(std::mem::take(&mut line), Stroke::new(1.8_f32, color))),
                // A lone reading would be invisible as a line.
                None => line.drain(..).for_each(|q| {
                    p.circle_filled(q, 2.2, color);
                }),
            }
        }
    }
    if let Some(q) = r.hover_pos().filter(|q| plot.contains(*q)) {
        let i = ((q.x - plot.left()) / width) as usize;
        let at = from + (i as i64 * span) / data.len() as i64;
        let text = match data.get(i).copied().flatten() {
            Some([ram, commit]) => format!("{}\nRAM {ram:.0}%  ·  Commit {commit:.0}%", when(at, offset)),
            None => format!("{}\n{}", when(at, offset), t("PC ou Tiyara éteint", "PC or Tiyara off")),
        };
        p.vline(q.x, plot.y_range(), Stroke::new(1.0_f32, theme::MUTED));
        r.on_hover_text_at_pointer(text);
    }
}

fn heatmap(ui: &mut Ui, s: &crate::history::Summary) {
    let left = 62.0;
    let cell = vec2(((ui.available_width() - left) / 24.0).floor(), 21.0);
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), cell.y * DAYS as f32 + 18.0), Sense::hover());
    let p = ui.painter();
    let at =
        |day: usize, hour: usize| Rect::from_min_size(rect.min + vec2(left + hour as f32 * cell.x, day as f32 * cell.y), cell).shrink(1.5);
    for (day, hours) in s.heat.iter().enumerate() {
        let (w, d, ..) = local(s.now - (DAYS - 1 - day) as i64 * 1440, s.offset);
        p.text(
            pos2(rect.left(), at(day, 0).center().y),
            Align2::LEFT_CENTER,
            format!("{} {d:02}", weekday(w)),
            FontId::proportional(12.5),
            theme::MUTED,
        );
        for (hour, ram) in hours.iter().enumerate() {
            let c = at(day, hour);
            match ram {
                Some(x) => p.rect_filled(c, 4.0, heat_color(*x)),
                None => p.rect_stroke(c, 4.0, Stroke::new(1.0_f32, theme::BORDER), StrokeKind::Inside),
            };
        }
    }
    for hour in (0..24).step_by(3) {
        p.text(
            pos2(at(0, hour).center().x, rect.bottom()),
            Align2::CENTER_BOTTOM,
            format!("{hour} h"),
            FontId::proportional(11.0),
            theme::MUTED,
        );
    }
    if let Some(q) = r.hover_pos() {
        let (day, hour) = (((q.y - rect.top()) / cell.y) as usize, ((q.x - rect.left() - left) / cell.x).floor());
        if day < s.heat.len() && (0.0..24.0).contains(&hour) {
            let text = s.heat[day][hour as usize].map_or(t("Aucune mesure", "No reading").to_owned(), |x| format!("RAM {x:.0}%"));
            r.on_hover_text_at_pointer(format!("{hour} h : {text}"));
        }
    }
}
