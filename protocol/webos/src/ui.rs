//! Drawing Nightjar's TV screens: a 1920×1080 canvas painted with egui, navigated by focus (the
//! app moves it with the remote, the arrow keys or a controller, never a pointer hover). These
//! functions only draw what `app` hands them.

use std::sync::Arc;

use egui::{
    Align2, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Painter, Pos2,
    Rect, Stroke, StrokeKind, pos2, vec2,
};

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

pub const BACKGROUND: Color32 = rgb(0x101114);
const SURFACE: Color32 = rgb(0x1C1D22);
const SURFACE_HIGH: Color32 = rgb(0x2A2C33);
const OUTLINE: Color32 = rgb(0x3F4250);
const TEXT: Color32 = rgb(0xF2F3F8);
const TEXT_DIM: Color32 = rgb(0xA0A3B1);
pub const MOON: Color32 = rgb(0xF5B041);
const ON_MOON: Color32 = rgb(0x1C1300);
const ONLINE: Color32 = rgb(0x5BD18B);
const OFFLINE: Color32 = rgb(0xE5675F);

/// Figtree, the desktop app's typeface, with egui's own fonts behind it for anything it lacks.
const FIGTREE: &[u8] = include_bytes!("../../desktop/assets/Figtree-400.ttf");
const FIGTREE_SEMIBOLD: &[u8] = include_bytes!("../../desktop/assets/Figtree-600.ttf");
const SEMIBOLD: &str = "semibold";

pub fn style(ctx: &egui::Context) {
    ctx.set_visuals(egui::Visuals::dark());
    let mut fonts = FontDefinitions::default();
    fonts
        .font_data
        .insert("Figtree".into(), Arc::new(FontData::from_static(FIGTREE)));
    fonts.font_data.insert(
        "Figtree-SemiBold".into(),
        Arc::new(FontData::from_static(FIGTREE_SEMIBOLD)),
    );
    let fallback = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    fonts
        .families
        .entry(FontFamily::Proportional)
        .or_default()
        .insert(0, "Figtree".into());
    let mut semibold = vec!["Figtree-SemiBold".to_owned()];
    semibold.extend(fallback);
    fonts
        .families
        .insert(FontFamily::Name(SEMIBOLD.into()), semibold);
    ctx.set_fonts(fonts);
}

fn font(size: f32) -> FontId {
    FontId::proportional(size)
}

fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SEMIBOLD.into()))
}

pub fn background(p: &Painter, screen: Rect) {
    p.rect_filled(screen, CornerRadius::ZERO, BACKGROUND);
    // A soft amber glow behind the title, the moon over the nightjar.
    for i in 0..12 {
        let r = 520.0 - i as f32 * 40.0;
        p.circle_filled(
            pos2(screen.right() - 220.0, screen.top() + 80.0),
            r,
            Color32::from_rgba_unmultiplied(245, 176, 65, 2 + i as u8),
        );
    }
}

pub fn header(p: &Painter, title: &str, subtitle: &str) {
    p.text(pos2(96.0, 64.0), Align2::LEFT_TOP, title, bold(54.0), TEXT);
    if !subtitle.is_empty() {
        p.text(pos2(98.0, 136.0), Align2::LEFT_TOP, subtitle, font(26.0), TEXT_DIM);
    }
}

/// The button hints along the bottom edge, e.g. `[("OK", "Open"), ("BACK", "Back")]`.
pub fn hints(p: &Painter, screen: Rect, hints: &[(&str, &str)]) {
    let mut x = 96.0;
    let y = screen.bottom() - 64.0;
    for (key, what) in hints {
        let key_rect = p.text(pos2(x + 14.0, y), Align2::LEFT_CENTER, *key, bold(22.0), ON_MOON);
        let pill = key_rect.expand2(vec2(14.0, 6.0));
        p.rect_filled(pill, CornerRadius::same(14), MOON);
        p.text(pos2(x + 14.0, y), Align2::LEFT_CENTER, *key, bold(22.0), ON_MOON);
        let w = p.text(pos2(pill.right() + 12.0, y), Align2::LEFT_CENTER, *what, font(24.0), TEXT_DIM);
        x = w.right() + 40.0;
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Pc,
    Add,
    Settings,
    Game,
}

pub struct Tile {
    pub title: String,
    pub subtitle: String,
    pub icon: Icon,
    /// A small status dot and word: (text, colour).
    pub badge: Option<(String, Color32)>,
    /// A cover drawn over the whole tile, with its pixel size.
    pub image: Option<(egui::TextureId, egui::Vec2)>,
}

pub fn online_badge(online: Option<bool>, paired: bool) -> Option<(String, Color32)> {
    Some(match online {
        Some(true) if paired => ("Online".into(), ONLINE),
        Some(true) => ("Not paired".into(), MOON),
        Some(false) => ("Offline".into(), OFFLINE),
        None => ("Looking…".into(), TEXT_DIM),
    })
}

pub fn running_badge() -> (String, Color32) {
    ("Running".into(), ONLINE)
}

fn draw_icon(p: &Painter, icon: Icon, center: Pos2, size: f32, color: Color32, title: &str) {
    let stroke = Stroke::new(size * 0.06, color);
    match icon {
        Icon::Pc => {
            let screen = Rect::from_center_size(center - vec2(0.0, size * 0.08), vec2(size, size * 0.62));
            p.rect_stroke(screen, CornerRadius::same(6), stroke, StrokeKind::Middle);
            p.line_segment(
                [pos2(center.x, screen.bottom()), pos2(center.x, screen.bottom() + size * 0.16)],
                stroke,
            );
            p.line_segment(
                [
                    pos2(center.x - size * 0.25, screen.bottom() + size * 0.18),
                    pos2(center.x + size * 0.25, screen.bottom() + size * 0.18),
                ],
                stroke,
            );
        }
        Icon::Add => {
            let h = size * 0.4;
            p.line_segment([center - vec2(h, 0.0), center + vec2(h, 0.0)], stroke);
            p.line_segment([center - vec2(0.0, h), center + vec2(0.0, h)], stroke);
        }
        Icon::Settings => {
            p.circle_stroke(center, size * 0.22, stroke);
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::TAU / 8.0;
                let d = vec2(a.cos(), a.sin());
                p.line_segment([center + d * size * 0.3, center + d * size * 0.42], stroke);
            }
        }
        Icon::Game => {
            let initial: String = title
                .chars()
                .find(|c| c.is_alphanumeric())
                .map(|c| c.to_uppercase().collect())
                .unwrap_or_else(|| "?".into());
            p.text(center, Align2::CENTER_CENTER, initial, font(size * 0.8), color);
        }
    }
}

/// The part of an image that fills a tile of `tile` size without stretching (centre crop).
fn cover_uv(image: egui::Vec2, tile: egui::Vec2) -> Rect {
    let (ia, ta) = (image.y / image.x.max(1.0), tile.y / tile.x.max(1.0));
    if ia > ta {
        let v = ta / ia;
        Rect::from_min_max(pos2(0.0, (1.0 - v) / 2.0), pos2(1.0, (1.0 + v) / 2.0))
    } else {
        let u = ia / ta;
        Rect::from_min_max(pos2((1.0 - u) / 2.0, 0.0), pos2((1.0 + u) / 2.0, 1.0))
    }
}

/// A grid of tiles `height_ratio` times as tall as they are wide inside `area`, scrolled so the
/// focused one is visible. Returns each visible tile's index and area, for the pointer.
pub fn tile_grid(
    p: &Painter,
    area: Rect,
    tiles: &[Tile],
    focus: usize,
    columns: usize,
    height_ratio: f32,
    time: f64,
) -> Vec<(usize, Rect)> {
    let mut hits = Vec::new();
    let gap = if height_ratio > 1.0 { 28.0 } else { 36.0 };
    let w = (area.width() - gap * (columns as f32 - 1.0)) / columns as f32;
    let h = w * height_ratio;
    let rows_visible = (((area.height() + gap) / (h + gap)).floor() as usize).max(1);
    let focus_row = focus / columns;
    let first_row = focus_row.saturating_sub(rows_visible - 1);
    for (i, tile) in tiles.iter().enumerate() {
        let row = i / columns;
        if row < first_row || row >= first_row + rows_visible {
            continue;
        }
        let col = i % columns;
        let min = pos2(
            area.left() + col as f32 * (w + gap),
            area.top() + (row - first_row) as f32 * (h + gap),
        );
        let mut rect = Rect::from_min_size(min, vec2(w, h));
        hits.push((i, rect));
        let focused = i == focus;
        if focused {
            rect = rect.expand(10.0);
        }
        let radius = CornerRadius::same(18);
        if let Some((texture, size)) = tile.image {
            p.add(
                egui::epaint::RectShape::filled(rect, radius, Color32::WHITE)
                    .with_texture(texture, cover_uv(size, rect.size())),
            );
            // The title on a dark band along the bottom, readable over any cover.
            let title = p.layout(tile.title.clone(), bold(24.0), TEXT, rect.width() - 28.0);
            let band_h = title.size().y + 28.0;
            let band = Rect::from_min_max(pos2(rect.left(), rect.bottom() - band_h), rect.max);
            p.rect_filled(
                band,
                CornerRadius { nw: 0, ne: 0, sw: 18, se: 18 },
                Color32::from_black_alpha(if focused { 200 } else { 160 }),
            );
            p.galley(band.min + vec2(14.0, 14.0), title, TEXT);
            if let Some((text, color)) = &tile.badge {
                let pill_text = p.layout_no_wrap(text.clone(), font(20.0), *color);
                let pill = Rect::from_min_size(
                    rect.min + vec2(12.0, 12.0),
                    pill_text.size() + vec2(40.0, 12.0),
                );
                p.rect_filled(pill, CornerRadius::same(14), Color32::from_black_alpha(190));
                p.circle_filled(pos2(pill.left() + 15.0, pill.center().y), 5.0, *color);
                p.galley(pill.min + vec2(28.0, 6.0), pill_text, *color);
            }
        } else {
            p.rect_filled(rect, radius, if focused { SURFACE_HIGH } else { SURFACE });
            let icon_color = if focused { MOON } else { TEXT_DIM };
            let landscape = height_ratio <= 1.0;
            let icon_size = if landscape { rect.height() * 0.34 } else { rect.width() * 0.4 };
            draw_icon(
                p,
                tile.icon,
                pos2(rect.center().x, rect.top() + rect.height() * if landscape { 0.36 } else { 0.38 }),
                icon_size,
                icon_color,
                &tile.title,
            );
            let size = if landscape { 30.0 } else { 26.0 };
            let title = p.layout(tile.title.clone(), bold(size), TEXT, rect.width() - 32.0);
            let title_pos = pos2(rect.center().x - title.size().x / 2.0, rect.top() + rect.height() * 0.62);
            p.galley(title_pos, title, TEXT);
            let mut line_y = rect.bottom() - 34.0;
            if let Some((text, color)) = &tile.badge {
                let r = p.text(pos2(rect.center().x + 10.0, line_y), Align2::CENTER_CENTER, text, font(22.0), *color);
                p.circle_filled(pos2(r.left() - 14.0, line_y), 6.0, *color);
                line_y -= 30.0;
            }
            if !tile.subtitle.is_empty() && tile.badge.is_none() {
                p.text(pos2(rect.center().x, line_y), Align2::CENTER_CENTER, &tile.subtitle, font(22.0), TEXT_DIM);
            }
        }
        if focused {
            let pulse = 0.75 + 0.25 * ((time * 3.0).sin() as f32 * 0.5 + 0.5);
            p.rect_stroke(rect, radius, Stroke::new(5.0, MOON.gamma_multiply(pulse)), StrokeKind::Outside);
        }
    }
    hits
}

pub struct Row {
    pub label: String,
    pub value: String,
}

/// A settings list with the focused row's help under it. Returns each row's index and area.
pub fn list(p: &Painter, area: Rect, rows: &[Row], focus: usize, help: &str) -> Vec<(usize, Rect)> {
    let h = 84.0;
    let mut hits = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        let rect = Rect::from_min_size(pos2(area.left(), area.top() + i as f32 * (h + 12.0)), vec2(area.width(), h));
        hits.push((i, rect));
        let focused = i == focus;
        p.rect_filled(rect, CornerRadius::same(16), if focused { SURFACE_HIGH } else { SURFACE });
        if focused {
            p.rect_stroke(rect, CornerRadius::same(16), Stroke::new(4.0, MOON), StrokeKind::Outside);
        }
        p.text(pos2(rect.left() + 32.0, rect.center().y), Align2::LEFT_CENTER, &row.label, font(30.0), TEXT);
        let value = if focused {
            format!("‹  {}  ›", row.value)
        } else {
            row.value.clone()
        };
        p.text(
            pos2(rect.right() - 32.0, rect.center().y),
            Align2::RIGHT_CENTER,
            value,
            font(28.0),
            if focused { MOON } else { TEXT_DIM },
        );
    }
    let help_top = area.top() + rows.len() as f32 * (h + 12.0) + 24.0;
    let galley = p.layout(help.to_owned(), font(26.0), TEXT_DIM, area.width());
    p.galley(pos2(area.left() + 8.0, help_top), galley, TEXT_DIM);
    hits
}

pub struct DialogView<'a> {
    pub title: &'a str,
    pub body: &'a str,
    pub buttons: Vec<&'a str>,
    pub focus: usize,
    /// A large line in the middle, e.g. a pairing PIN.
    pub big: Option<&'a str>,
}

/// Draws a dialog; returns each button's index and area. It grows wide enough for its buttons
/// (up to the screen less a margin) and wraps them onto more rows when they still don't fit.
pub fn dialog(p: &Painter, screen: Rect, d: &DialogView<'_>) -> Vec<(usize, Rect)> {
    const PAD: f32 = 48.0;
    const BUTTON_H: f32 = 64.0;
    const GAP: f32 = 20.0;
    let mut hits = Vec::new();
    p.rect_filled(screen, CornerRadius::ZERO, Color32::from_black_alpha(170));
    let labels: Vec<_> = d
        .buttons
        .iter()
        .map(|label| p.layout_no_wrap((*label).to_owned(), bold(28.0), TEXT))
        .collect();
    let widths: Vec<f32> = labels.iter().map(|g| g.size().x + 64.0).collect();
    let one_row = widths.iter().sum::<f32>() + GAP * widths.len().saturating_sub(1) as f32;
    let width = (one_row + 2.0 * PAD).clamp(1000.0, screen.width() - 160.0);
    let inner = width - 2.0 * PAD;
    // Buttons in reading order, packed into rows that fit.
    let mut rows: Vec<Vec<usize>> = vec![Vec::new()];
    let mut row_w = 0.0;
    for (i, w) in widths.iter().enumerate() {
        let needed = if rows.last().is_some_and(Vec::is_empty) { *w } else { row_w + GAP + w };
        if needed > inner && !rows.last().is_some_and(Vec::is_empty) {
            rows.push(vec![i]);
            row_w = *w;
        } else {
            if let Some(row) = rows.last_mut() {
                row.push(i);
            }
            row_w = needed;
        }
    }
    let body = p.layout(d.body.to_owned(), font(28.0), TEXT_DIM, inner);
    let big_h = if d.big.is_some() { 150.0 } else { 0.0 };
    let buttons_h = rows.len() as f32 * BUTTON_H + (rows.len() as f32 - 1.0) * GAP;
    let height = 110.0 + body.size().y + big_h + 40.0 + buttons_h + PAD;
    let rect = Rect::from_center_size(screen.center(), vec2(width, height));
    p.rect_filled(rect, CornerRadius::same(28), SURFACE);
    p.rect_stroke(rect, CornerRadius::same(28), Stroke::new(1.5, OUTLINE), StrokeKind::Inside);
    p.text(pos2(rect.left() + PAD, rect.top() + 44.0), Align2::LEFT_TOP, d.title, bold(40.0), TEXT);
    let body_top = rect.top() + 110.0;
    let body_h = body.size().y;
    p.galley(pos2(rect.left() + PAD, body_top), body, TEXT_DIM);
    if let Some(big) = d.big {
        p.text(
            pos2(rect.center().x, body_top + body_h + big_h / 2.0),
            Align2::CENTER_CENTER,
            big,
            FontId::monospace(110.0),
            MOON,
        );
    }
    let mut y = rect.bottom() - PAD - buttons_h;
    for row in &rows {
        let row_w: f32 = row.iter().map(|i| widths[*i]).sum::<f32>() + GAP * (row.len() as f32 - 1.0);
        let mut x = rect.right() - PAD - row_w;
        for &i in row {
            let b = Rect::from_min_size(pos2(x, y), vec2(widths[i], BUTTON_H));
            hits.push((i, b));
            let focused = i == d.focus;
            p.rect_filled(b, CornerRadius::same(32), if focused { MOON } else { SURFACE_HIGH });
            p.text(b.center(), Align2::CENTER_CENTER, d.buttons[i], bold(28.0), if focused { ON_MOON } else { TEXT });
            x = b.right() + GAP;
        }
        y += BUTTON_H + GAP;
    }
    hits
}

/// The address keypad: digits and dots for a remote without a keyboard. Returns each key's
/// index and area.
pub fn keypad(
    p: &Painter,
    area: Rect,
    keys: &[&str],
    columns: usize,
    focus: usize,
    text: &str,
) -> Vec<(usize, Rect)> {
    let mut hits = Vec::new();
    let field = Rect::from_min_size(area.min, vec2(area.width(), 110.0));
    p.rect_filled(field, CornerRadius::same(18), SURFACE);
    p.rect_stroke(field, CornerRadius::same(18), Stroke::new(2.0, OUTLINE), StrokeKind::Inside);
    let shown = if text.is_empty() { "192.168.1.20" } else { text };
    p.text(
        pos2(field.left() + 36.0, field.center().y),
        Align2::LEFT_CENTER,
        shown,
        FontId::monospace(52.0),
        if text.is_empty() { OUTLINE } else { TEXT },
    );
    let gap = 20.0;
    let top = field.bottom() + 40.0;
    let w = (area.width() - gap * (columns as f32 - 1.0)) / columns as f32;
    let h = 96.0;
    for (i, key) in keys.iter().enumerate() {
        let (row, col) = (i / columns, i % columns);
        let rect = Rect::from_min_size(
            pos2(area.left() + col as f32 * (w + gap), top + row as f32 * (h + gap)),
            vec2(w, h),
        );
        hits.push((i, rect));
        let focused = i == focus;
        p.rect_filled(rect, CornerRadius::same(18), if focused { MOON } else { SURFACE });
        p.text(rect.center(), Align2::CENTER_CENTER, *key, font(38.0), if focused { ON_MOON } else { TEXT });
    }
    hits
}

pub fn busy(p: &Painter, screen: Rect, title: &str, line: &str, time: f64) {
    let c = screen.center() - vec2(0.0, 60.0);
    for i in 0..12 {
        let a = i as f32 * std::f32::consts::TAU / 12.0 + (time * 4.0) as f32;
        let alpha = ((i as f32 / 12.0) * 255.0) as u8;
        p.circle_filled(c + vec2(a.cos(), a.sin()) * 46.0, 8.0, Color32::from_rgba_unmultiplied(245, 176, 65, alpha));
    }
    p.text(c + vec2(0.0, 110.0), Align2::CENTER_CENTER, title, bold(40.0), TEXT);
    p.text(c + vec2(0.0, 166.0), Align2::CENTER_CENTER, line, font(28.0), TEXT_DIM);
}

pub fn toast(p: &Painter, screen: Rect, text: &str) {
    let galley = p.layout(text.to_owned(), font(28.0), TEXT, 1100.0);
    let size = galley.size() + vec2(64.0, 36.0);
    let rect = Rect::from_center_size(pos2(screen.center().x, screen.bottom() - 150.0), size);
    p.rect_filled(rect, CornerRadius::same(24), Color32::from_rgba_unmultiplied(28, 29, 34, 235));
    p.galley(rect.min + vec2(32.0, 18.0), galley, TEXT);
}

/// The statistics panel over a stream.
pub fn stats(p: &Painter, lines: &[String]) {
    let text = lines.join("\n");
    let galley = p.layout(text, FontId::monospace(22.0), TEXT, 900.0);
    let rect = Rect::from_min_size(pos2(32.0, 32.0), galley.size() + vec2(40.0, 28.0));
    p.rect_filled(rect, CornerRadius::same(14), Color32::from_black_alpha(170));
    p.galley(rect.min + vec2(20.0, 14.0), galley, TEXT);
}

/// A small warning in the corner while the connection is poor.
pub fn poor_connection(p: &Painter, screen: Rect) {
    let rect = Rect::from_min_size(pos2(screen.right() - 360.0, 32.0), vec2(328.0, 56.0));
    p.rect_filled(rect, CornerRadius::same(28), Color32::from_black_alpha(170));
    p.circle_filled(pos2(rect.left() + 32.0, rect.center().y), 8.0, OFFLINE);
    p.text(pos2(rect.left() + 54.0, rect.center().y), Align2::LEFT_CENTER, "Poor connection", font(24.0), TEXT);
}

/// A quiet line along the bottom right, e.g. where the log is kept.
pub fn footnote(p: &Painter, screen: Rect, text: &str) {
    p.text(
        pos2(screen.right() - 96.0, screen.bottom() - 64.0),
        Align2::RIGHT_CENTER,
        text,
        font(22.0),
        TEXT_DIM,
    );
}

pub fn centered_note(p: &Painter, area: Rect, text: &str) {
    let galley = p.layout(text.to_owned(), font(30.0), TEXT_DIM, area.width().min(1200.0));
    let size = galley.size();
    p.galley(area.center() - size / 2.0, galley, TEXT_DIM);
}
