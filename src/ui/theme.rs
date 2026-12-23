//! Colours, fonts and the few widgets the window is made of.

use eframe::egui::{
    self, Align2, Color32, Context, CornerRadius, CursorIcon, FontData, FontDefinitions, FontFamily, FontId, Id,
    Painter, Pos2, Rect, Response, Role, Sense, Shadow, Shape, Stroke, StrokeKind, Ui, Vec2, WidgetInfo,
    epaint::PathShape, pos2, vec2,
};
use std::{f32::consts::TAU, sync::Arc};

pub const DEEP: Color32 = Color32::from_rgb(6, 24, 23);
pub const POND: Color32 = Color32::from_rgb(12, 47, 42);
pub const CARD: Color32 = Color32::from_rgb(17, 54, 48);
pub const RAISED: Color32 = Color32::from_rgb(30, 76, 67);
pub const LEAF: Color32 = Color32::from_rgb(143, 214, 160);
pub const PINK: Color32 = Color32::from_rgb(248, 158, 186);
pub const CREAM: Color32 = Color32::from_rgb(255, 243, 230);
pub const SOFT: Color32 = Color32::from_rgb(176, 205, 192);
pub const FAINT: Color32 = Color32::from_rgb(125, 162, 149);
pub const CORAL: Color32 = Color32::from_rgb(255, 164, 142);
/// Text on pink, leaf or cream.
pub const INK: Color32 = Color32::from_rgb(20, 38, 36);

pub fn body(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}
pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}
pub fn serif(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("serif".into()))
}

pub fn apply(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    let files: [(&str, &'static [u8]); 3] = [
        ("nunito", include_bytes!("../../assets/fonts/Nunito-Medium.ttf")),
        ("nunito-bold", include_bytes!("../../assets/fonts/Nunito-ExtraBold.ttf")),
        ("fraunces", include_bytes!("../../assets/fonts/Fraunces-SemiBold.ttf")),
    ];
    // egui's own fonts stay behind ours, for everything those cannot write.
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    for (name, bytes) in files {
        fonts.font_data.insert(name.into(), Arc::new(FontData::from_static(bytes)));
    }
    let families = [
        (FontFamily::Proportional, "nunito"),
        (FontFamily::Name("bold".into()), "nunito-bold"),
        (FontFamily::Name("serif".into()), "fraunces"),
    ];
    for (family, name) in families {
        let list = std::iter::once(name.to_owned()).chain(fallback.clone()).collect();
        fonts.families.insert(family, list);
    }
    ctx.set_fonts(fonts);

    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|style| {
        for (text, size) in
            [(egui::TextStyle::Body, 15.5), (egui::TextStyle::Button, 15.5), (egui::TextStyle::Small, 13.0)]
        {
            style.text_styles.insert(text, body(size));
        }
        style.spacing.item_spacing = vec2(8.0, 6.0);
        style.interaction.selectable_labels = false;
        let v = &mut style.visuals;
        v.override_text_color = Some(CREAM);
        v.window_fill = CARD;
        v.panel_fill = DEEP;
        v.window_stroke = Stroke::new(1.0, CREAM.gamma_multiply(0.14));
        v.menu_corner_radius = CornerRadius::same(12);
        v.popup_shadow = shadow(18, 0.45);
        v.selection.bg_fill = PINK.gamma_multiply(0.45);
        v.widgets.inactive.bg_fill = SOFT;
        v.widgets.hovered.bg_fill = CREAM;
        v.widgets.active.bg_fill = CREAM;
    });
}

pub fn shadow(blur: u8, strength: f32) -> Shadow {
    Shadow {
        offset: [0, (blur / 3) as i8],
        blur,
        spread: 0,
        color: Color32::from_black_alpha((255.0 * strength) as u8),
    }
}

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    a.lerp_to_gamma(b, t)
}

/// A light for the state of something: on is full, anything else is a ring.
pub fn dot(painter: &Painter, center: Pos2, color: Color32, on: bool) {
    if on {
        painter.circle_filled(center, 4.0, color);
    } else {
        painter.circle_stroke(center, 3.3, Stroke::new(1.5, color));
    }
}

/// The ring around whatever the keyboard has reached.
pub fn focus_ring(ui: &Ui, response: &Response, radius: f32) {
    if response.has_focus() {
        let rect = response.rect.expand(3.0);
        ui.painter().rect_stroke(rect, radius + 3.0, Stroke::new(2.0, CREAM), StrokeKind::Middle);
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Icon {
    None,
    Play,
    Download,
    Update,
    Dots,
    Gear,
    Refresh,
    Close,
}

pub fn icon(painter: &Painter, icon: Icon, c: Pos2, size: f32, color: Color32) {
    let r = size / 2.0;
    let stroke = Stroke::new(size * 0.13, color);
    let at = |x: f32, y: f32| c + vec2(x, y) * r;
    let arc = |from: f32, to: f32| {
        let points = (0..=24).map(|i| c + Vec2::angled((from + (to - from) * i as f32 / 24.0) * TAU) * r * 0.78);
        painter.add(Shape::line(points.collect(), stroke));
    };
    let head = |tip: Pos2, dir: Vec2| {
        let side = dir.rot90() * 0.75;
        painter.add(Shape::convex_polygon(vec![tip + dir, tip + side, tip - side], color, Stroke::NONE));
    };
    match icon {
        Icon::None => {}
        Icon::Play => {
            let points = vec![at(-0.55, -0.8), at(0.8, 0.0), at(-0.55, 0.8)];
            painter.add(PathShape::convex_polygon(points, color, Stroke::new(size * 0.12, color)));
        }
        Icon::Download => {
            painter.line_segment([at(0.0, -0.85), at(0.0, 0.3)], stroke);
            painter.line(vec![at(-0.5, -0.12), at(0.0, 0.4), at(0.5, -0.12)], stroke);
            painter.line_segment([at(-0.7, 0.88), at(0.7, 0.88)], stroke);
        }
        Icon::Update => {
            painter.line_segment([at(0.0, 0.85), at(0.0, -0.7)], stroke);
            painter.line(vec![at(-0.6, -0.15), at(0.0, -0.8), at(0.6, -0.15)], stroke);
        }
        Icon::Dots => {
            for x in [-0.62, 0.0, 0.62] {
                painter.circle_filled(at(x, 0.0), r * 0.19, color);
            }
        }
        Icon::Refresh => {
            arc(0.05, 0.42);
            arc(0.55, 0.92);
            head(c + Vec2::angled(0.42 * TAU) * r * 0.78, Vec2::angled(0.67 * TAU) * r * 0.5);
            head(c + Vec2::angled(0.92 * TAU) * r * 0.78, Vec2::angled(1.17 * TAU) * r * 0.5);
        }
        Icon::Gear => {
            for i in 0..8 {
                let dir = Vec2::angled(i as f32 / 8.0 * TAU);
                painter.line_segment([c + dir * r * 0.6, c + dir * r * 0.95], Stroke::new(size * 0.2, color));
            }
            painter.circle_stroke(c, r * 0.55, Stroke::new(size * 0.17, color));
        }
        Icon::Close => {
            painter.line_segment([at(-0.55, -0.55), at(0.55, 0.55)], stroke);
            painter.line_segment([at(0.55, -0.55), at(-0.55, 0.55)], stroke);
        }
    }
}

/// A filled button. `fill` with dark text on it, unless `quiet`.
pub fn button(ui: &mut Ui, id: Id, rect: Rect, text: &str, sign: Icon, fill: Color32, quiet: bool) -> Response {
    let response = ui.interact(rect, id, Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, text));
    let hot = ui.ctx().animate_bool_with_time(id, response.hovered() || response.has_focus(), 0.12);
    let down = response.is_pointer_button_down_on();
    let base = if quiet { mix(fill, CREAM, hot * 0.12) } else { mix(fill, Color32::WHITE, hot * 0.28) };
    let rect = if down { rect.translate(vec2(0.0, 1.0)) } else { rect };
    let painter = ui.painter();
    if !quiet && !down {
        painter.add(
            Shadow { offset: [0, 3], blur: 10, spread: 0, color: fill.gamma_multiply(0.10 + 0.18 * hot) }
                .as_shape(rect, 10),
        );
    }
    painter.rect_filled(rect, 10.0, base);
    let color = if quiet { CREAM } else { INK };
    let galley = painter.layout_no_wrap(text.into(), bold(15.5), color);
    let gap = if sign == Icon::None { 0.0 } else { 20.0 };
    let left = rect.center().x - (galley.size().x + gap) / 2.0;
    icon(painter, sign, pos2(left + 6.0, rect.center().y), 13.0, color);
    painter.galley(pos2(left + gap, rect.center().y - galley.size().y / 2.0), galley, color);
    focus_ring(ui, &response, 10.0);
    response
}

/// A square button that is only a sign.
pub fn icon_button(ui: &mut Ui, id: Id, rect: Rect, sign: Icon, label: &str) -> Response {
    let response = ui.interact(rect, id, Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, label));
    let hot = ui.ctx().animate_bool_with_time(id, response.hovered() || response.has_focus(), 0.12);
    ui.painter().rect_filled(rect, 10.0, mix(RAISED.gamma_multiply(0.55), RAISED, hot));
    icon(ui.painter(), sign, rect.center(), 17.0, mix(SOFT, CREAM, hot));
    focus_ring(ui, &response, 10.0);
    response.on_hover_text(label)
}

/// A line in a menu.
pub fn menu_item(ui: &mut Ui, text: &str, color: Color32) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, text));
    if response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect, 8.0, RAISED);
    }
    ui.painter().text(rect.left_center() + vec2(12.0, 0.0), Align2::LEFT_CENTER, text, body(15.5), color);
    response.clicked()
}

/// A switch with its explanation. Returns whether it was flipped.
pub fn switch(ui: &mut Ui, on: bool, title: &str, details: &str) -> bool {
    let width = ui.available_width();
    let text = ui.painter().layout(details.into(), body(14.0), SOFT, width - 70.0);
    let (rect, response) = ui.allocate_exact_size(vec2(width, 30.0 + text.size().y), Sense::click());
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    response.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, on, title));
    let t = ui.ctx().animate_bool_responsive(response.id, on);
    let painter = ui.painter();
    painter.text(rect.min, Align2::LEFT_TOP, title, bold(16.0), CREAM);
    painter.galley(rect.min + vec2(0.0, 25.0), text, SOFT);
    let track = Rect::from_min_size(pos2(rect.right() - 48.0, rect.top() + 3.0), vec2(46.0, 26.0));
    painter.rect_filled(track, 13.0, mix(DEEP, PINK, t));
    painter.circle_filled(
        pos2(egui::lerp(track.left() + 13.0..=track.right() - 13.0, t), track.center().y),
        9.5,
        mix(SOFT, INK, t),
    );
    if response.has_focus() {
        painter.rect_stroke(track.expand(3.0), 16.0, Stroke::new(2.0, CREAM), StrokeKind::Middle);
    }
    response.clicked()
}
