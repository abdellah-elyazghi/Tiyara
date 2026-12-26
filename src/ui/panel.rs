//! Small panel opened from the icon near the clock.

use super::{icons, theme};
use crate::health::percent;
use crate::i18n::t;
use crate::metrics::format_bytes as f;
use crate::win;
use crate::worker::{Op, Plan, Worker};
use eframe::egui::*;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const TITLE: &str = "Tiyara panel";
const SIZE: Vec2 = vec2(340.0, 450.0);
/// When it was last shown, and last hidden.
static TIMES: Mutex<(Option<Instant>, Option<Instant>)> = Mutex::new((None, None));

fn recent(t: Option<Instant>, ms: u64) -> bool {
    t.is_some_and(|t| t.elapsed() < Duration::from_millis(ms))
}

fn hide() {
    win::hide_by_title(TITLE);
    TIMES.lock().unwrap_or_else(|e| e.into_inner()).1 = Some(Instant::now());
}

pub fn toggle() {
    let hidden_at = TIMES.lock().unwrap_or_else(|e| e.into_inner()).1;
    if win::window_state(TITLE).0 {
        hide();
    } else if !recent(hidden_at, 300) {
        // Otherwise the click that took the focus away would reopen it at once.
        TIMES.lock().unwrap_or_else(|e| e.into_inner()).0 = Some(Instant::now());
        win::pop_up(TITLE);
    }
}

/// The window always exists, so that it can open while the main one is hidden.
pub fn show(ctx: &Context, worker: &Worker) {
    let b = ViewportBuilder::default()
        .with_title(TITLE)
        .with_inner_size(SIZE)
        .with_resizable(false)
        .with_decorations(false)
        .with_always_on_top()
        .with_taskbar(false)
        .with_active(false)
        .with_position(pos2(-3000.0, -3000.0));
    let worker = worker.clone();
    ctx.show_viewport_deferred(ViewportId::from_hash_of("panel"), b, move |ctx, _| draw(ctx, &worker));
}

fn draw(ctx: &Context, worker: &Worker) {
    let shown_at = TIMES.lock().unwrap_or_else(|e| e.into_inner()).0;
    let (visible, active) = win::window_state(TITLE);
    if visible && (shown_at.is_none() || (!active && !recent(shown_at, 700))) {
        hide();
    }
    win::round_window(TITLE, (26.0 * ctx.pixels_per_point()) as i32);
    let (snapshot, profiles, busy) = {
        let s = worker.lock();
        (s.snapshot.clone(), s.profiles.clone(), s.busy.clone())
    };
    let s = &snapshot.stats;
    let frame = Frame::new().fill(theme::CANVAS).stroke(Stroke::new(1.0_f32, theme::BORDER_STRONG)).corner_radius(13).inner_margin(16);
    CentralPanel::default().frame(frame).show(ctx, |ui| {
        ui.horizontal(|ui| {
            theme::logo(ui, 26.0);
            ui.label(theme::bold("Tiyara").size(17.0));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button(t("Ouvrir", "Open")).clicked() {
                    hide();
                    worker.show_window();
                }
            });
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let width = ui.available_width() / 3.0;
            for (name, value, note) in [
                ("RAM", percent(s.used(), s.total), f(s.used())),
                ("Commit", percent(s.commit, s.commit_limit), f(s.commit)),
                ("CPU", s.cpu, String::new()),
            ] {
                ui.allocate_ui_with_layout(vec2(width, 120.0), Layout::top_down(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.push_id(name, |ui| theme::ring(ui, 78.0, value, theme::pressure(value)));
                    ui.label(theme::bold(name).size(13.0));
                    ui.label(theme::muted(note).small());
                });
            }
        });
        let mut top: Vec<_> = snapshot.groups.iter().collect();
        top.sort_by_key(|g| std::cmp::Reverse(g.ws.max(g.commit)));
        let max = top.first().map_or(1, |g| g.ws.max(g.commit));
        ui.add_space(4.0);
        ui.spacing_mut().item_spacing.y = 3.0;
        for g in top.into_iter().take(5) {
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 27.0), Sense::hover());
            let p = ui.painter();
            let size = g.ws.max(g.commit);
            p.text(rect.left_top(), Align2::LEFT_TOP, &g.name, FontId::proportional(13.0), theme::TEXT);
            p.text(rect.right_top(), Align2::RIGHT_TOP, f(size), FontId::monospace(12.0), theme::MUTED);
            let line = Rect::from_min_max(pos2(rect.left(), rect.bottom() - 6.0), pos2(rect.right(), rect.bottom() - 2.0));
            theme::bar(p, line, size as f32 / max as f32, theme::category_color(g.category));
        }
        ui.add_space(5.0);
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        ui.horizontal_wrapped(|ui| {
            for p in profiles.iter().take(4) {
                if ui
                    .add_enabled(!busy.contains("plan"), theme::colored(&p.name, theme::BLUE))
                    .on_hover_text(super::automation::describe(&Plan::from_profile(p)))
                    .clicked()
                {
                    worker.run(Op::Run(Plan::from_profile(p)));
                }
            }
        });
        let trim = theme::primary(&format!("{}  {}", icons::BROOM, t("Alléger la RAM", "Trim RAM")), theme::PINK);
        ui.vertical_centered_justified(|ui| {
            if ui.add_enabled(!busy.contains("memory"), trim.min_size(vec2(0.0, 34.0))).clicked() {
                worker.run(Op::TrimAll);
            }
        });
    });
}
