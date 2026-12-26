//! Always-on-top mini window.

use super::{icons, theme};
use crate::health::percent;
use crate::i18n::t;
use crate::metrics::format_bytes as f;
use crate::win;
use crate::worker::{Op, Worker};
use eframe::egui::*;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

const TITLE: &str = "Tiyara HUD";
/// Set while the user moves the window: only then is its position worth saving.
static MOVED: AtomicBool = AtomicBool::new(false);
const SIZE: Vec2 = vec2(318.0, 40.0);

pub fn show(ctx: &Context, worker: &Worker, position: Option<[f32; 2]>) {
    let id = ViewportId::from_hash_of("hud");
    let mut b = ViewportBuilder::default()
        .with_title(TITLE)
        .with_inner_size(SIZE)
        .with_min_inner_size(SIZE)
        .with_resizable(false)
        .with_decorations(false)
        .with_always_on_top()
        .with_taskbar(false)
        .with_active(false);
    // The position is only given at birth: afterwards the user drags it.
    static BORN: AtomicU64 = AtomicU64::new(0);
    let now = ctx.cumulative_pass_nr();
    let alive = now.saturating_sub(BORN.swap(now, Ordering::Relaxed)) < 4;
    if !alive {
        let screen = ctx.input(|i| i.viewport().monitor_size).unwrap_or(vec2(1920.0, 1080.0));
        let [x, y] = position.unwrap_or([screen.x - SIZE.x - 24.0, screen.y - SIZE.y - 70.0]);
        // Kept on screen even if a monitor was unplugged since.
        let inside = win::on_screen(x, y, SIZE.x, SIZE.y, ctx.pixels_per_point());
        let place = if inside { pos2(x, y) } else { pos2(screen.x - SIZE.x - 24.0, screen.y - SIZE.y - 70.0) };
        b = b.with_position(place);
    }
    let worker = worker.clone();
    ctx.show_viewport_deferred(id, b, move |ctx, _| draw(ctx, &worker));
}

fn draw(ctx: &Context, worker: &Worker) {
    let (s, busy) = {
        let s = worker.lock();
        (s.snapshot.stats.clone(), s.busy.contains("memory"))
    };
    win::round_window(TITLE, (22.0 * ctx.pixels_per_point()) as i32);
    let ram = percent(s.used(), s.total);
    let frame = Frame::new()
        .fill(theme::CARD)
        .stroke(Stroke::new(1.0_f32, theme::BORDER_STRONG))
        .corner_radius(11)
        .inner_margin(Margin::symmetric(12, 6));
    CentralPanel::default().frame(frame).show(ctx, |ui| {
        let drag = ui.interact(ui.max_rect(), ui.id().with("drag"), Sense::click_and_drag());
        if drag.drag_started() {
            MOVED.store(true, Ordering::Relaxed);
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        }
        if drag.double_clicked() {
            worker.show_window();
        }
        ui.horizontal_centered(|ui| {
            theme::logo(ui, 22.0);
            ui.label(theme::bold(format!("RAM {ram:.0}%")).color(theme::pressure(ram)));
            ui.label(theme::muted(format!("Commit {}", f(s.commit))).size(13.0));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                if theme::icon_button(ui, icons::X, theme::MUTED, true, t("Fermer", "Close")) {
                    worker.toggle_hud_quiet();
                }
                if theme::icon_button(ui, icons::BROOM, theme::lighten(theme::BLUE), !busy, t("Alléger la RAM", "Trim RAM")) {
                    worker.run(Op::TrimAll);
                }
            });
        });
    });
    // Windows moves the window itself and only hands control back once dropped.
    let released = !ctx.input(|i| i.pointer.any_down());
    if let (true, Some(r)) = (released, ctx.input(|i| i.viewport().outer_rect)) {
        if MOVED.swap(false, Ordering::Relaxed) {
            worker.change_settings(|s| s.hud_position = Some([r.min.x, r.min.y]));
        }
    }
}
