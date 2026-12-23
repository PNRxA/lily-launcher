//! One game: its cover, what it is, and the one button that does the obvious thing.

use eframe::egui::{
    Align2, Color32, CornerRadius, Painter, Popup, PopupCloseBehavior, Pos2, Rect, Response, Role, Sense, Stroke,
    StrokeKind, Ui, WidgetInfo, pos2, text::LayoutJob, vec2,
};
use launcher::engine::{Command, Engine, GameView, JobView, Online, Phase};

use super::{
    art::{self, Art},
    dialogs::Dialog,
    megabytes, open_url,
    theme::{self, CARD, CORAL, CREAM, DEEP, FAINT, Icon, LEAF, PINK, RAISED, SOFT, body, bold, mix, serif},
};

/// The height below the picture.
pub const BODY: f32 = 180.0;
const RADIUS: u8 = 16;

pub fn show(
    ui: &mut Ui,
    rect: Rect,
    view: &GameView,
    online: Option<Online>,
    art: &mut Art,
    engine: &Engine,
) -> Option<Dialog> {
    let id = &view.game.id;
    let hover = ui.interact(rect, ui.scope_id(), Sense::hover());
    let inside = hover.contains_pointer();
    let hot = ui.ctx().animate_bool_with_time(ui.scope_id(), inside, 0.16);
    let rect = rect.translate(vec2(0.0, -3.0 * hot));
    let painter = ui.painter().clone();
    painter.add(theme::shadow(16 + (14.0 * hot) as u8, 0.28 + 0.12 * hot).as_shape(rect, RADIUS));
    painter.rect_filled(rect, RADIUS, CARD);

    // The picture.
    let cover = Rect::from_min_size(rect.min, vec2(rect.width(), rect.height() - BODY));
    let (texture, painted) = art.cover(ui.ctx(), id, view.cover.as_deref());
    let top = CornerRadius { nw: RADIUS, ne: RADIUS, sw: 0, se: 0 };
    art::paint_cover(&painter, &texture, cover, top, Color32::WHITE);
    if painted {
        let title = painter.layout(view.game.title.clone(), serif(34.0), CREAM, cover.width() - 40.0);
        painter.galley(cover.center() - title.size() / 2.0, title, CREAM);
    }
    if let Some(online) = online.filter(|_| view.game.online) {
        online_tag(&painter, cover.right_top() + vec2(-12.0, 12.0), online == Online::Available);
    }
    painter.rect_stroke(
        rect,
        RADIUS,
        Stroke::new(1.0 + hot * 0.5, mix(CREAM.gamma_multiply(0.10), PINK.gamma_multiply(0.75), hot)),
        StrokeKind::Inside,
    );

    let inner = Rect::from_min_max(cover.left_bottom(), rect.max).shrink2(vec2(18.0, 0.0));
    let line = |y: f32| pos2(inner.left(), inner.top() + y);

    // Title and version.
    let version = view.installed.clone().unwrap_or_default();
    let version =
        painter.text(pos2(inner.right(), inner.top() + 27.0), Align2::RIGHT_CENTER, version, body(14.0), FAINT);
    let mut title = LayoutJob::single_section(view.game.title.clone(), format(serif(21.0), CREAM));
    title.wrap = eframe::egui::text::TextWrapping::truncate_at_width(version.left() - inner.left() - 10.0);
    let title = painter.layout_job(title);
    painter.galley(line(27.0) - vec2(0.0, title.size().y / 2.0), title, CREAM);

    let mut tagline = LayoutJob::single_section(view.game.tagline.clone(), format(body(14.5), SOFT));
    tagline.wrap.max_width = inner.width();
    tagline.wrap.max_rows = 2;
    painter.galley(line(44.0), painter.layout_job(tagline), SOFT);

    let mut dialog = status_line(ui, line(102.0), inner.width(), view);

    // The buttons.
    let row = Rect::from_min_size(line(BODY - 60.0), vec2(inner.width(), 42.0));
    let dots = Rect::from_min_max(pos2(row.right() - 42.0, row.top()), row.max);
    let main = Rect::from_min_max(row.min, pos2(dots.left() - 8.0, row.bottom()));
    buttons(ui, main, view, engine);
    let more = theme::icon_button(ui, ui.scope_id().with("more"), dots, Icon::Dots, "More");
    dialog = menu(&more, view).or(dialog);
    if more.gained_focus() {
        more.scroll_to_me(None);
    }
    dialog
}

/// Marks games with online play, in the corner of the picture. Without the service it is only an outline.
fn online_tag(painter: &Painter, corner: Pos2, available: bool) {
    let color = if available { CREAM } else { FAINT };
    let text = painter.layout_no_wrap("Online".into(), bold(13.0), color);
    let rect = Rect::from_min_max(corner - vec2(text.size().x + 32.0, 0.0), corner + vec2(0.0, 25.0));
    painter.rect_filled(rect, 12.5, DEEP.gamma_multiply(if available { 0.88 } else { 0.7 }));
    theme::dot(painter, rect.left_center() + vec2(14.0, 0.0), if available { LEAF } else { FAINT }, available);
    painter.galley(rect.left_center() + vec2(23.0, -text.size().y / 2.0), text, color);
}

fn format(font_id: eframe::egui::FontId, color: Color32) -> eframe::egui::TextFormat {
    eframe::egui::TextFormat { font_id, color, ..Default::default() }
}

/// One line about what is going on. Errors open when clicked.
fn status_line(ui: &mut Ui, at: Pos2, width: f32, view: &GameView) -> Option<Dialog> {
    let (text, color) = if let Some(error) = &view.error {
        (error.lines().next().unwrap_or_default().to_owned(), CORAL)
    } else if view.running && view.job.is_some_and(|j| j.phase == Phase::Waiting) {
        ("The update goes in when you close the game".into(), LEAF)
    } else if let Some(job) = view.job {
        (progress(job), LEAF)
    } else {
        match (&view.available, &view.hint) {
            (Some(version), None) if view.installed.is_none() => {
                (format!("{version}  ·  {}", megabytes(view.size)), FAINT)
            }
            (Some(version), _) if view.replaced => {
                (format!("{version} was re-released  ·  {}", megabytes(view.size)), LEAF)
            }
            (Some(version), None) => (format!("{version} is out  ·  {}", megabytes(view.size)), LEAF),
            (Some(version), Some(hint)) => (format!("{version}  ·  {hint}"), FAINT),
            (None, Some(hint)) => (hint.clone(), FAINT),
            (None, None) if view.installed.is_some() && view.known => ("Up to date".into(), FAINT),
            (None, None) => return None,
        }
    };
    let mut job = LayoutJob::single_section(text, format(body(14.0), color));
    let clickable = view.error.is_some();
    job.wrap = eframe::egui::text::TextWrapping::truncate_at_width(width - 14.0 - if clickable { 58.0 } else { 0.0 });
    let galley = ui.painter().layout_job(job);
    ui.painter().circle_filled(at + vec2(4.0, 0.0), 3.5, color);
    let rect = Rect::from_min_size(at + vec2(14.0, -galley.size().y / 2.0), galley.size());
    ui.painter().galley(rect.min, galley, color);
    if clickable {
        let link = Rect::from_min_size(rect.right_top() + vec2(8.0, 0.0), vec2(48.0, rect.height()));
        let response = ui.interact(rect.union(link), ui.scope_id().with("error"), Sense::click());
        response.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Error details"));
        ui.painter().text(link.left_center(), Align2::LEFT_CENTER, "Details", bold(14.0), CREAM);
        theme::focus_ring(ui, &response, 4.0);
        if response.on_hover_cursor(eframe::egui::CursorIcon::PointingHand).clicked() {
            return Some(Dialog::Error(view.game.id.clone()));
        }
    }
    None
}

fn progress(job: JobView) -> String {
    match job.phase {
        Phase::Queued => "Waiting for its turn".into(),
        Phase::Downloading if job.total == 0 => "Connecting…".into(),
        Phase::Downloading => {
            let mut text = format!("{} of {}", megabytes(job.done), megabytes(job.total));
            if job.speed > 0.0 {
                text += &format!("  ·  {}/s", megabytes(job.speed as u64));
            }
            text
        }
        Phase::Installing | Phase::Waiting => "Unpacking…".into(),
    }
}

fn buttons(ui: &mut Ui, rect: Rect, view: &GameView, engine: &Engine) {
    let id = view.game.id.clone();
    let main = ui.scope_id().with("main");
    let half = (rect.width() - 8.0) / 2.0;
    let (left, right) = (rect.with_max_x(rect.left() + half), rect.with_min_x(rect.right() - half));
    let playable = view.installed.is_some();

    // With an update on its way, or on offer, the game can be played all the same.
    let first = if view.running {
        idle(ui, rect, "Playing", true);
        return;
    } else if let Some(job) = view.job {
        let bar = if playable {
            if theme::button(ui, main, left, "Play", Icon::Play, PINK, false).clicked() {
                engine.send(Command::Play(id.clone()));
            }
            right
        } else {
            rect
        };
        if progress_bar(ui, bar, job).clicked() {
            engine.send(Command::Cancel(id));
        }
        return;
    } else if playable && view.available.is_some() {
        if theme::button(ui, ui.scope_id().with("play"), right, "Play", Icon::Play, RAISED, true).clicked() {
            engine.send(Command::Play(id));
            return;
        }
        theme::button(ui, main, left, "Update", Icon::Update, LEAF, false)
    } else if playable {
        theme::button(ui, main, rect, "Play", Icon::Play, PINK, false)
    } else if view.available.is_some() {
        theme::button(ui, main, rect, "Install", Icon::Download, CREAM, false)
    } else {
        let text = match (&view.hint, view.known) {
            (Some(_), _) => "Not ready yet",
            (None, true) => "Not released yet",
            (None, false) => "Nothing known yet",
        };
        idle(ui, rect, text, false);
        return;
    };
    if first.gained_focus() {
        first.scroll_to_me(None);
    }
    if first.clicked() {
        let install = view.available.is_some();
        engine.send(if install { Command::Install(id) } else { Command::Play(id) });
    }
}

/// Where the button would be if there were something to do.
fn idle(ui: &Ui, rect: Rect, text: &str, alive: bool) {
    let painter = ui.painter();
    let (fill, color) = if alive { (PINK.gamma_multiply(0.16), PINK) } else { (DEEP.gamma_multiply(0.45), FAINT) };
    painter.rect(rect, 10.0, fill, Stroke::new(1.0, color.gamma_multiply(0.25)), StrokeKind::Inside);
    let text = painter.text(rect.center(), Align2::CENTER_CENTER, text, bold(15.5), color);
    if alive {
        painter.circle_filled(text.left_center() - vec2(12.0, 0.0), 4.0, color);
    }
}

/// How far a job is, with a cross at its end to stop it. Only that is a button, or a double click on
/// "Install" would do both.
fn progress_bar(ui: &mut Ui, rect: Rect, job: JobView) -> Response {
    let id = ui.scope_id().with("cancel");
    let cross = rect.with_min_x(rect.right() - 40.0);
    let response = ui.interact(cross, id, Sense::click()).on_hover_cursor(eframe::egui::CursorIcon::PointingHand);
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Cancel"));
    let done = match job.phase {
        Phase::Downloading if job.total > 0 => job.done as f32 / job.total as f32,
        Phase::Queued | Phase::Downloading => 0.0,
        Phase::Installing | Phase::Waiting => 1.0,
    };
    let done = ui.ctx().animate_value_with_time(id.with("done"), done, 0.2);
    let hot = ui.ctx().animate_bool_responsive(id, response.hovered() || response.has_focus());
    let painter = ui.painter();
    painter.rect_filled(rect, 10.0, DEEP);
    let fill = Rect::from_min_max(rect.min, pos2(rect.left() + rect.width() * done, rect.bottom()));
    painter.with_clip_rect(fill.intersect(ui.clip_rect())).rect_filled(rect, 10.0, LEAF.gamma_multiply(0.5));
    painter.rect_stroke(rect, 10.0, Stroke::new(1.0, LEAF.gamma_multiply(0.35)), StrokeKind::Inside);
    let text = match job.phase {
        Phase::Queued => "Queued".into(),
        Phase::Downloading => format!("{:.0}%", done * 100.0),
        Phase::Installing | Phase::Waiting => "Installing".to_owned(),
    };
    painter.text(rect.center(), Align2::CENTER_CENTER, text, bold(15.5), CREAM);
    painter.rect_filled(cross.shrink(5.0), 7.0, CORAL.gamma_multiply(0.35 * hot));
    theme::icon(painter, Icon::Close, cross.center(), 12.0, mix(SOFT, CREAM, hot));
    theme::focus_ring(ui, &response, 8.0);
    response.on_hover_text("Cancel")
}

fn menu(button: &Response, view: &GameView) -> Option<Dialog> {
    let mut dialog = None;
    let id = &view.game.id;
    Popup::menu(button).close_behavior(PopupCloseBehavior::CloseOnClick).width(190.0).gap(6.0).show(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        if !view.notes.is_empty() && theme::menu_item(ui, "What’s new", CREAM) {
            dialog = Some(Dialog::Notes(id.clone()));
        }
        if theme::menu_item(ui, "GitHub page", CREAM) {
            open_url(&view.game.url());
        }
        if let Some(dir) = &view.dir {
            if theme::menu_item(ui, "Open folder", CREAM) {
                let _ = open::that_detached(dir);
            }
            if !view.running && theme::menu_item(ui, "Uninstall…", CORAL) {
                dialog = Some(Dialog::Uninstall(id.clone()));
            }
        }
    });
    dialog
}
