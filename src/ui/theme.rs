//! Colours, fonts and shared widgets.

use super::icons;
use crate::catalog::Category;
use crate::metrics::format_bytes;
use crate::win;
use eframe::egui::{self, *};
use std::sync::Arc;

pub const CANVAS: Color32 = Color32::from_rgb(0x17, 0x0B, 0x2B);
pub const SIDE: Color32 = Color32::from_rgb(0x11, 0x07, 0x20);
pub const CARD: Color32 = Color32::from_rgb(0x21, 0x10, 0x38);
pub const SURFACE: Color32 = Color32::from_rgb(0x30, 0x1A, 0x4B);
pub const BORDER: Color32 = Color32::from_rgb(0x3A, 0x21, 0x58);
pub const BORDER_STRONG: Color32 = Color32::from_rgb(0x6B, 0x44, 0x94);
pub const TEXT: Color32 = Color32::from_rgb(0xF7, 0xEE, 0xFF);
pub const MUTED: Color32 = Color32::from_rgb(0xC2, 0xA8, 0xDD);
pub const BLUE: Color32 = Color32::from_rgb(0x38, 0xD6, 0xF5);
pub const GREEN: Color32 = Color32::from_rgb(0x38, 0xD6, 0xF5);
pub const AMBER: Color32 = Color32::from_rgb(0xFF, 0xB3, 0x47);
pub const RED: Color32 = Color32::from_rgb(0xFF, 0x5C, 0x7A);
pub const VIOLET: Color32 = Color32::from_rgb(0xA0, 0x7B, 0xFF);
pub const CYAN: Color32 = Color32::from_rgb(0x5C, 0x8D, 0xFF);
pub const ORANGE: Color32 = Color32::from_rgb(0xFF, 0x8A, 0x4C);
pub const PINK: Color32 = Color32::from_rgb(0xFF, 0x4F, 0xA3);

pub const ROW: f32 = 36.0;
pub const GAP: f32 = 12.0;

pub fn category_color(c: Category) -> Color32 {
    match c {
        Category::Database => VIOLET,
        Category::Dev => BLUE,
        Category::Browser => ORANGE,
        Category::Apps => PINK,
        Category::System => CYAN,
        Category::Other => Color32::from_rgb(0x8E, 0x79, 0xB3),
    }
}

pub fn semibold() -> FontFamily {
    FontFamily::Name("semibold".into())
}

/// Exo 2 is built in. Consolas comes from Windows; Segoe UI and the fonts of
/// egui stay behind for the characters the others lack.
fn fonts() -> FontDefinitions {
    let mut f = FontDefinitions::default();
    let mut icon = FontData::from_static(include_bytes!("../../assets/icons.ttf"));
    icon.tweak.y_offset_factor = 0.03;
    icon.tweak.scale = 1.12;
    f.font_data.insert("icons".into(), Arc::new(icon));
    let base = f.families[&FontFamily::Proportional].clone();
    f.families.insert(semibold(), base);
    for (file, name, family) in [
        ("segoeui.ttf", "segoe", FontFamily::Proportional),
        ("seguisb.ttf", "segoe-semibold", semibold()),
        ("consola.ttf", "consolas", FontFamily::Monospace),
    ] {
        if let Ok(data) = std::fs::read(win::system_exe(&format!(r"Fonts\{file}"))) {
            f.font_data.insert(name.into(), Arc::new(FontData::from_owned(data)));
            f.families.entry(family).or_default().insert(0, name.into());
        }
    }
    for (name, data, family) in [
        ("exo", include_bytes!("../../assets/exo2-400.ttf").as_slice(), FontFamily::Proportional),
        ("exo-semibold", include_bytes!("../../assets/exo2-600.ttf").as_slice(), semibold()),
    ] {
        f.font_data.insert(name.into(), Arc::new(FontData::from_static(data)));
        f.families.entry(family).or_default().insert(0, name.into());
    }
    for list in f.families.values_mut() {
        list.insert(1.min(list.len()), "icons".into());
    }
    f
}

pub fn apply(ctx: &Context) {
    ctx.set_fonts(fonts());
    ctx.set_theme(egui::Theme::Dark);
    ctx.style_mut_of(egui::Theme::Dark, |s| {
        s.interaction.selectable_labels = false;
        s.interaction.tooltip_delay = 0.35;
        s.spacing.item_spacing = vec2(8.0, 6.0);
        s.spacing.button_padding = vec2(11.0, 5.0);
        s.spacing.interact_size.y = 26.0;
        s.spacing.scroll = style::ScrollStyle::thin();
        s.text_styles.insert(TextStyle::Body, FontId::proportional(14.0));
        s.text_styles.insert(TextStyle::Button, FontId::proportional(13.5));
        s.text_styles.insert(TextStyle::Small, FontId::proportional(12.0));
        s.text_styles.insert(TextStyle::Monospace, FontId::monospace(13.0));
        s.text_styles.insert(TextStyle::Heading, FontId::new(17.0, semibold()));
        let v = &mut s.visuals;
        v.panel_fill = CANVAS;
        v.window_fill = CARD;
        v.window_stroke = Stroke::new(1.0_f32, BORDER_STRONG);
        v.window_corner_radius = 12.into();
        v.menu_corner_radius = 8.into();
        v.extreme_bg_color = CANVAS;
        v.faint_bg_color = Color32::from_rgb(0x28, 0x15, 0x42);
        v.weak_text_color = Some(MUTED);
        v.selection.bg_fill = tint(BLUE, 60);
        v.selection.stroke = Stroke::new(1.0_f32, TEXT);
        v.hyperlink_color = BLUE;
        v.text_cursor.stroke = Stroke::new(2.0_f32, BLUE);
        let w = &mut v.widgets;
        for (state, fill, line) in [
            (&mut w.noninteractive, CARD, BORDER),
            (&mut w.inactive, SURFACE, BORDER),
            (&mut w.hovered, Color32::from_rgb(0x3F, 0x23, 0x61), BORDER_STRONG),
            (&mut w.active, Color32::from_rgb(0x4C, 0x2B, 0x73), BLUE),
            (&mut w.open, Color32::from_rgb(0x3F, 0x23, 0x61), BORDER_STRONG),
        ] {
            state.weak_bg_fill = fill;
            state.bg_fill = fill;
            state.bg_stroke = Stroke::new(1.0_f32, line);
            state.fg_stroke = Stroke::new(1.0_f32, TEXT);
            state.corner_radius = 7.into();
            state.expansion = 0.0;
        }
    });
}

pub fn tint(c: Color32, alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), alpha)
}

pub fn muted(text: impl Into<String>) -> RichText {
    RichText::new(text).color(MUTED)
}

pub fn bold(text: impl Into<String>) -> RichText {
    RichText::new(text).family(semibold())
}

pub fn mono(text: impl Into<String>) -> RichText {
    RichText::new(text).monospace()
}

/// Dark ink for bright buttons.
pub const INK: Color32 = Color32::from_rgb(0x17, 0x0B, 0x2B);

/// Cyan, amber, then pink as a level fills up.
pub fn pressure(percent: f32) -> Color32 {
    if percent >= 85.0 {
        PINK
    } else if percent >= 70.0 {
        AMBER
    } else {
        GREEN
    }
}

pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    Frame::new()
        .fill(CARD)
        .stroke(Stroke::new(1.0_f32, BORDER))
        .corner_radius(10)
        .inner_margin(14)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// Side-by-side columns with relative widths.
pub fn split(ui: &mut Ui, weights: &[f32], mut add: impl FnMut(&mut Ui, usize)) {
    let total: f32 = weights.iter().sum();
    let room = ui.available_width() - GAP * (weights.len() - 1) as f32;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = GAP;
        for (i, w) in weights.iter().enumerate() {
            let size = vec2((room * w / total).floor(), 0.0);
            ui.allocate_ui_with_layout(size, Layout::top_down(Align::Min), |ui| {
                ui.set_width(size.x);
                ui.spacing_mut().item_spacing.x = 8.0;
                add(ui, i);
            });
        }
    });
}

pub fn heading(ui: &mut Ui, icon: &str, text: &str, note: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(icon).size(17.0).color(MUTED));
        ui.label(bold(text).size(15.0));
        if !note.is_empty() {
            ui.label(muted(note).small());
        }
    });
}

pub fn badge(ui: &mut Ui, text: &str, color: Color32) -> Response {
    let color = if color == MUTED { Color32::from_rgb(0xC2, 0xA8, 0xDD) } else { color };
    let galley = ui.painter().layout_no_wrap(text.to_owned(), FontId::new(11.0, semibold()), lighten(color));
    let (rect, r) = ui.allocate_exact_size(vec2(galley.size().x + 13.0, 18.0), Sense::hover());
    ui.painter().rect_filled(rect, 5.0, tint(color, 38));
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, color);
    r
}

/// Checkbox with a visible outline.
pub fn check(ui: &mut Ui, on: &mut bool, text: &str) -> Response {
    let galley = ui.painter().layout_no_wrap(text.to_owned(), FontId::proportional(13.5), TEXT);
    let enabled = ui.is_enabled();
    let (rect, mut r) = ui.allocate_exact_size(vec2(galley.size().x + 25.0, 26.0), if enabled { Sense::click() } else { Sense::hover() });
    if r.clicked() {
        *on = !*on;
        r.mark_changed();
    }
    let b = Rect::from_center_size(pos2(rect.left() + 9.0, rect.center().y), Vec2::splat(17.0));
    let p = ui.painter();
    let line = if r.hovered() { MUTED } else { Color32::from_rgb(0x8A, 0x63, 0xB5) };
    p.rect(b, 5.0, if *on { BLUE } else { CANVAS }, Stroke::new(1.0_f32, if *on { BLUE } else { line }), StrokeKind::Inside);
    if *on {
        let at = |x: f32, y: f32| b.min + vec2(x, y) * 17.0;
        p.line(vec![at(0.26, 0.52), at(0.44, 0.70), at(0.75, 0.33)], Stroke::new(2.0_f32, INK));
    }
    p.galley(pos2(rect.left() + 24.0, rect.center().y - galley.size().y / 2.0), galley, TEXT);
    r.widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, enabled, *on, text));
    r.on_hover_cursor(CursorIcon::PointingHand)
}

/// Percentage with one decimal, written the way of the current language.
pub fn percent(x: f32) -> String {
    if crate::i18n::english() {
        format!("{x:.1}%")
    } else {
        decimal(format!("{x:.1} %"))
    }
}

/// Small coloured text needs more light than a coloured area.
pub fn lighten(c: Color32) -> Color32 {
    c.lerp_to_gamma(Color32::WHITE, 0.28)
}

pub fn button(text: &str) -> Button<'static> {
    Button::new(text.to_owned())
}

pub fn colored(text: &str, color: Color32) -> Button<'static> {
    Button::new(RichText::new(text).color(lighten(color))).fill(tint(color, 30)).stroke(Stroke::new(1.0_f32, tint(color, 70)))
}

pub fn primary(text: &str, color: Color32) -> Button<'static> {
    Button::new(RichText::new(text).family(semibold()).color(INK)).fill(color).stroke(Stroke::NONE)
}

/// Frameless icon with a tooltip.
pub fn icon_button(ui: &mut Ui, icon: &str, color: Color32, enabled: bool, tip: &str) -> bool {
    ui.scope(|ui| {
        ui.spacing_mut().button_padding = vec2(4.0, 2.0);
        let v = &mut ui.visuals_mut().widgets;
        v.inactive.weak_bg_fill = Color32::TRANSPARENT;
        v.inactive.bg_stroke = Stroke::NONE;
        let b = Button::new(RichText::new(icon).size(17.0).color(color)).min_size(vec2(27.0, 26.0));
        ui.add_enabled(enabled, b).on_hover_text(tip).on_disabled_hover_text(tip).clicked()
    })
    .inner
}

/// Filter choice; returns true when clicked.
pub fn chip(ui: &mut Ui, selected: bool, text: &str) -> bool {
    let (fill, line, color) = if selected { (tint(BLUE, 48), tint(BLUE, 130), TEXT) } else { (Color32::TRANSPARENT, BORDER, MUTED) };
    let b = Button::new(RichText::new(text).color(color)).fill(fill).stroke(Stroke::new(1.0_f32, line)).corner_radius(14);
    ui.add(b).clicked()
}

pub fn chips<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, items: &[(T, &str)]) {
    for (x, text) in items {
        if chip(ui, *value == *x, text) {
            *value = *x;
        }
    }
}

/// ON / OFF switch. Returns true when clicked.
pub fn switch(ui: &mut Ui, on: bool, enabled: bool) -> Response {
    let (rect, mut r) = ui.allocate_exact_size(vec2(38.0, 21.0), if enabled { Sense::click() } else { Sense::hover() });
    let slide = ui.ctx().animate_bool_with_time(r.id, on, 0.12);
    let mut track = BORDER_STRONG.lerp_to_gamma(GREEN, slide);
    if !enabled {
        track = track.gamma_multiply(0.5);
    }
    let p = ui.painter();
    p.rect(rect, 11.0, track, Stroke::new(1.0_f32, if r.hovered() && enabled { TEXT } else { Color32::TRANSPARENT }), StrokeKind::Inside);
    let x = egui::lerp(rect.left() + 11.0..=rect.right() - 11.0, slide);
    p.circle_filled(pos2(x, rect.center().y), 7.0, INK);
    if enabled {
        r = r.on_hover_cursor(CursorIcon::PointingHand);
    }
    r.widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, enabled, on, ""));
    r
}

pub fn search(ui: &mut Ui, text: &mut String, hint: &str, width: f32) {
    let edit = TextEdit::singleline(text)
        .hint_text(format!("{}  {hint}", icons::MAGNIFYING_GLASS))
        .desired_width(width)
        .margin(Margin::symmetric(9, 5));
    ui.add(edit);
}

fn hexagon(c: Pos2, r: f32) -> Vec<Pos2> {
    (0..6)
        .map(|i| {
            let a = i as f32 / 6.0 * std::f32::consts::TAU;
            c + r * vec2(a.sin(), -a.cos())
        })
        .collect()
}

/// Hexagon filled clockwise from the top, with the figure in its centre.
pub fn ring(ui: &mut Ui, size: f32, percent: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let c = rect.center();
    let corners = hexagon(c, size / 2.0 - 3.0);
    let width = size * 0.085;
    let p = ui.painter();
    p.add(Shape::closed_line(corners.clone(), Stroke::new(width, SURFACE)));
    let level = ui.ctx().animate_value_with_time(ui.id().with(("ring", size as u32)), (percent / 100.0).clamp(0.0, 1.0), 0.3);
    let sides = level * 6.0;
    if level >= 0.995 {
        p.add(Shape::closed_line(corners, Stroke::new(width, color)));
    } else if level > 0.005 {
        let whole = sides.floor() as usize;
        let mut line: Vec<Pos2> = corners.iter().copied().take(whole + 1).collect();
        line.push(corners[whole].lerp(corners[(whole + 1) % 6], sides.fract().max(0.02)));
        p.line(line, Stroke::new(width, color));
    }
    p.text(c, Align2::CENTER_CENTER, format!("{percent:.0}%"), FontId::new(size * 0.25, semibold()), TEXT);
}

/// Lines with a soft fill, on a scale from 0 to 100%.
pub fn area_chart(ui: &mut Ui, height: f32, slots: usize, lines: &[(Color32, Vec<f32>)]) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let p = ui.painter().with_clip_rect(rect);
    let plot = Rect::from_min_max(rect.min + vec2(30.0, 6.0), rect.max - vec2(2.0, 6.0));
    for mark in [0, 50, 100] {
        let y = plot.bottom() - plot.height() * mark as f32 / 100.0;
        p.hline(plot.x_range(), y, Stroke::new(1.0_f32, BORDER));
        p.text(pos2(rect.left(), y), Align2::LEFT_CENTER, mark.to_string(), FontId::monospace(10.5), MUTED);
    }
    let step = plot.width() / (slots - 1) as f32;
    for (color, values) in lines {
        let n = values.len();
        let points: Vec<Pos2> = values
            .iter()
            .enumerate()
            .map(|(i, v)| pos2(plot.right() - (n - 1 - i) as f32 * step, plot.bottom() - plot.height() * (v / 100.0).clamp(0.0, 1.0)))
            .collect();
        let mut mesh = Mesh::default();
        for (i, q) in points.iter().enumerate() {
            mesh.colored_vertex(*q, tint(*color, 58));
            mesh.colored_vertex(pos2(q.x, plot.bottom()), tint(*color, 4));
            if i > 0 {
                let k = 2 * i as u32;
                mesh.add_triangle(k - 2, k - 1, k);
                mesh.add_triangle(k - 1, k, k + 1);
            }
        }
        p.add(mesh);
        if let Some(last) = points.last() {
            p.circle_filled(*last, 3.0, *color);
        }
        p.line(points, Stroke::new(1.8_f32, *color));
    }
}

/// Slanted bar.
pub fn bar(p: &Painter, rect: Rect, share: f32, color: Color32) {
    let slant = rect.height() * 0.45;
    let piece = |to: f32, color| {
        let right = rect.left() + (rect.width() - slant) * to;
        Shape::convex_polygon(
            vec![pos2(rect.left() + slant, rect.top()), pos2(right + slant, rect.top()), pos2(right, rect.bottom()), rect.left_bottom()],
            color,
            Stroke::NONE,
        )
    };
    p.add(piece(1.0, SURFACE));
    if share > 0.004 {
        p.add(piece(share.clamp(0.01, 1.0), color));
    }
}

/// Memory figure above a bar that compares it with the largest of the list.
pub fn memory(ui: &mut Ui, bytes: Option<u64>, max: u64, color: Color32) {
    let rect = ui.max_rect().shrink2(vec2(4.0, 0.0));
    let p = ui.painter();
    let (text, share) = bytes.map_or(("\u{2014}".into(), 0.0), |b| (format_bytes(b), b as f32 / max.max(1) as f32));
    p.text(
        rect.right_center() - vec2(0.0, 3.0),
        Align2::RIGHT_CENTER,
        text,
        FontId::monospace(13.0),
        if bytes.is_some() { TEXT } else { MUTED },
    );
    if bytes.is_some() {
        let y = rect.center().y + 9.0;
        bar(p, Rect::from_min_max(pos2(rect.left(), y), pos2(rect.right(), y + 3.0)), share, color);
    }
}

/// Right-aligned table figure.
pub fn figure(ui: &mut Ui, text: String, faded: bool) {
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.label(mono(text).color(if faded { MUTED } else { TEXT }));
    });
}

pub fn header(row: &mut egui_extras::TableRow, titles: &[(&str, bool)]) {
    for (title, right) in titles {
        row.col(|ui| {
            let text = muted(*title).small();
            if *right {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(text));
            } else {
                ui.label(text);
            }
        });
    }
}

/// One-line label, cut with "..." and shown in full on hover.
pub fn clipped(ui: &mut Ui, text: impl Into<WidgetText>) -> Response {
    ui.add(Label::new(text).truncate())
}

/// Big number with a caption, for the top of a tab.
pub fn stat(ui: &mut Ui, value: &str, caption: &str, color: Color32) {
    card(ui, |ui| {
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(4.0, 34.0), Sense::hover());
            ui.painter().rect_filled(r, 2.0, color);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.label(bold(value).size(20.0));
                ui.label(muted(caption).small());
            });
        });
    });
}

pub fn empty(ui: &mut Ui, icon: &str, text: &str) {
    ui.add_space(28.0);
    ui.vertical_centered(|ui| {
        ui.label(RichText::new(icon).size(34.0).color(BORDER_STRONG));
        ui.label(muted(text));
    });
    ui.add_space(28.0);
}

/// The Tiyara logo.
pub fn logo(ui: &mut Ui, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let id = Id::new("logo-texture");
    let texture = ui.data(|d| d.get_temp::<TextureHandle>(id)).unwrap_or_else(|| {
        let image = ColorImage::from_rgba_unmultiplied([96, 96], include_bytes!("../../assets/logo_96.rgba"));
        let t = ui.ctx().load_texture("logo", image, TextureOptions::LINEAR);
        ui.data_mut(|d| d.insert_temp(id, t.clone()));
        t
    });
    ui.painter().image(texture.id(), rect, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
}

/// Label of a fixed width.
pub fn clipped_to(ui: &mut Ui, text: &str, width: f32) {
    ui.allocate_ui_with_layout(vec2(width, 24.0), Layout::left_to_right(Align::Center), |ui| {
        ui.set_min_width(width);
        ui.add(Label::new(text).truncate());
    });
}

/// Decimal comma in French.
pub fn decimal(text: String) -> String {
    if crate::i18n::english() {
        text
    } else {
        text.replace('.', ",")
    }
}
