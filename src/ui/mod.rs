//! The window.

mod art;
mod card;
mod dialogs;
mod theme;

use std::{path::PathBuf, sync::Arc, time::Duration};

use eframe::egui::{
    self, Align2, Color32, Context, Id, Pos2, Rect, Role, ScrollArea, Sense, Stroke, StrokeKind, Ui, UiBuilder,
    ViewportCommand, WidgetInfo, pos2, vec2,
};
use launcher::{
    NAME, OWNER, REPO,
    engine::{Command, Engine, LauncherView, Online, Phase, View},
    github::now,
};

use art::Art;
use dialogs::Dialog;
use theme::{CORAL, CREAM, DEEP, FAINT, Icon, LEAF, RAISED, SOFT, body, serif};

const HEADER: f32 = 92.0;
const GAP: f32 = 20.0;

const WHY_ONLY_DOWNLOAD: &str = if cfg!(target_os = "macos") {
    "To let it update itself, move Lily Launcher to the Applications folder in Finder and start it from there. If it \
     is there already, or you are not an administrator, use a folder named Applications in your home folder instead."
} else {
    "To let it update itself, move Lily Launcher to a folder of your own, not in Program Files or /usr, and start it \
     from there."
};

pub struct App {
    engine: Engine,
    art: Art,
    dialog: Option<Dialog>,
    /// Another copy of the launcher asks for this window through this file.
    exe: Option<PathBuf>,
}

impl App {
    pub fn new(ctx: &Context, engine: Engine, exe: Option<PathBuf>) -> Self {
        theme::apply(ctx);
        Self { engine, art: Art::new(ctx), dialog: None, exe }
    }

    fn header(&mut self, ui: &mut Ui, rect: Rect, view: &View) {
        let logo = Rect::from_center_size(pos2(rect.left() + 28.0, rect.center().y), vec2(60.0, 60.0));
        art::paint_cover(ui.painter(), &self.art.lily, logo, 0.0.into(), Color32::WHITE);
        let left = logo.right() + 14.0;
        let painter = ui.painter();
        let name = painter.text(pos2(left, rect.center().y + 1.0), Align2::LEFT_BOTTOM, NAME, serif(27.0), CREAM);
        let status =
            painter.text(pos2(left + 1.0, rect.center().y + 5.0), Align2::LEFT_TOP, status(view), body(14.5), SOFT);

        let button =
            |i: f32| Rect::from_center_size(pos2(rect.right() - 20.0 - 50.0 * i, rect.center().y), vec2(40.0, 40.0));
        if theme::icon_button(ui, Id::unique("settings"), button(0.0), Icon::Gear, "Settings").clicked() {
            self.dialog = Some(Dialog::Settings);
        }
        let refresh = button(1.0);
        if view.checking {
            ui.painter().rect_filled(refresh, 10.0, RAISED.gamma_multiply(0.55));
            ui.put(refresh.shrink(10.0), egui::Spinner::new().color(SOFT));
        } else if theme::icon_button(ui, Id::unique("refresh"), refresh, Icon::Refresh, "Check for new releases")
            .clicked()
        {
            self.engine.send(Command::Refresh);
        }
        let mut from = name.right().max(status.right());
        if let Some(online) = view.online {
            from = from.max(online_play(ui, pos2(status.right() + 22.0, status.center().y), online));
        }
        from += 24.0;
        self.launcher_update(ui, Rect::from_x_y_ranges(from..=refresh.left() - 14.0, rect.y_range()), &view.launcher);
    }

    /// The offer of a new launcher, at the right of its header.
    fn launcher_update(&mut self, ui: &mut Ui, rect: Rect, launcher: &LauncherView) {
        let mut details = None;
        let (text, label, sign) = if let Some(version) = &launcher.installed {
            (format!("{NAME} {version} is in place"), "Restart", Icon::Refresh)
        } else if let Some(job) = launcher.job {
            let percent = (job.done * 100).checked_div(job.total).unwrap_or(0);
            let text = if job.phase == Phase::Downloading { format!("{percent}%") } else { "Almost done".into() };
            (format!("Updating the launcher… {text}"), "", Icon::None)
        } else if let Some(error) = &launcher.error {
            details = Some(error.as_str());
            ("The launcher could not be updated".into(), "Download", Icon::None)
        } else if let Some(version) = &launcher.update {
            details = (!launcher.can_install).then_some(WHY_ONLY_DOWNLOAD);
            let label = if launcher.can_install { "Update" } else { "Download" };
            (format!("{NAME} {version} is out"), label, Icon::Update)
        } else {
            return;
        };
        let width = if label.is_empty() { 0.0 } else { 118.0 };
        let button = Rect::from_min_max(
            pos2(rect.right() - width, rect.center().y - 20.0),
            pos2(rect.right(), rect.center().y + 20.0),
        );
        let galley = ui.painter().layout_no_wrap(text, body(15.0), CREAM);
        if galley.size().x + 14.0 < button.left() - rect.left() {
            ui.painter().galley(
                button.left_center() - vec2(galley.size().x + 14.0, galley.size().y / 2.0),
                galley,
                CREAM,
            );
        }
        if label.is_empty() {
            return;
        }
        let mut response = theme::button(ui, Id::unique("launcher-update"), button, label, sign, LEAF, false);
        if let Some(details) = details {
            // Up to the button, which has them too, so that they never show twice.
            let area = ui.interact(rect.with_max_x(button.left()), Id::unique("launcher-details"), Sense::hover());
            area.on_hover_text(details);
            response = response.on_hover_text(details);
        }
        if !response.clicked() {
            return;
        }
        match label {
            "Update" => self.engine.send(Command::UpdateLauncher),
            "Restart" => {
                if let Some(exe) = &self.exe
                    && std::process::Command::new(exe).arg("--restarted").spawn().is_ok()
                {
                    ui.ctx().send_viewport_cmd(ViewportCommand::Close);
                }
            }
            _ => {
                let page = launcher.tag.as_ref().map_or(String::new(), |tag| format!("/tag/{tag}"));
                open_url(&format!("https://github.com/{OWNER}/{REPO}/releases{page}"));
            }
        }
    }

    fn library(&mut self, ui: &mut Ui, view: &View) {
        let (width, height) = (ui.available_width(), ui.clip_rect().height() - 28.0);
        let columns = match width {
            w if w >= 2100.0 => 4,
            w if w >= 800.0 => 3,
            w if w >= 520.0 => 2,
            _ => 1,
        };
        let card = (width - GAP * (columns - 1) as f32) / columns as f32;
        let count = view.games.len();
        let rows = count.div_ceil(columns);
        // The pictures give up a little of their height if that saves the scrolling.
        let fitting = (height + GAP) / rows as f32 - GAP - card::BODY;
        let size = vec2(card, fitting.clamp(card * 0.46, card * 9.0 / 16.0).round() + card::BODY);
        let step = size + vec2(GAP, GAP);
        let (area, _) = ui.allocate_exact_size(vec2(width, step.y * rows as f32 - GAP), Sense::hover());
        let place = |i: usize| {
            Rect::from_min_size(area.min + vec2((i % columns) as f32 * step.x, (i / columns) as f32 * step.y), size)
        };
        for (i, game) in view.games.iter().enumerate() {
            let rect = place(i);
            let mut ui = ui.new_child(UiBuilder::new().scope_id(Id::unique(("card", &game.game.id))).max_rect(rect));
            if let Some(dialog) = card::show(&mut ui, rect, game, &mut self.art, &self.engine) {
                self.dialog = Some(dialog);
            }
        }
        if rows * columns > count {
            self.room_for_more(ui, Rect::from_min_max(place(count).min, place(rows * columns - 1).max));
        }
    }

    /// The empty place at the end of the last row.
    fn room_for_more(&self, ui: &Ui, rect: Rect) {
        let painter = ui.painter();
        painter.rect(
            rect,
            16.0,
            DEEP.gamma_multiply(0.35),
            Stroke::new(1.5, LEAF.gamma_multiply(0.13)),
            StrokeKind::Inside,
        );
        let c = rect.center() - vec2(0.0, 26.0);
        let lily = Rect::from_center_size(c, vec2(96.0, 96.0));
        art::paint_cover(painter, &self.art.lily, lily, 0.0.into(), Color32::from_white_alpha(120));
        painter.text(c + vec2(0.0, 66.0), Align2::CENTER_CENTER, "More to come", serif(19.0), SOFT);
        painter.text(
            c + vec2(0.0, 91.0),
            Align2::CENTER_CENTER,
            "New games turn up here by themselves.",
            body(14.5),
            FAINT,
        );
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        // For "checked 5 min ago". Whatever else happens wakes the window by itself.
        ctx.request_repaint_after(Duration::from_secs(30));
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let view: Arc<View> = self.engine.view();
        let window = ui.max_rect();
        art::pond(ui.painter(), window);

        // On wide screens the cards stop growing, and keep their two rows in sight.
        let width = (window.width() - 56.0).min(1560.0);
        let column = Rect::from_center_size(window.center(), vec2(width, window.height()));
        let header = Rect::from_min_size(column.min, vec2(width, HEADER));
        self.header(ui, header, &view);

        let mut top = header.bottom();
        if let Some(notice) = &view.notice {
            let galley = ui.painter().layout(notice.clone(), body(15.0), CREAM, width - 50.0);
            let bar = Rect::from_min_size(pos2(column.left(), top), vec2(width, galley.size().y + 18.0));
            ui.painter().rect_filled(bar, 10.0, CORAL.gamma_multiply(0.16));
            ui.painter().circle_filled(bar.left_center() + vec2(18.0, 0.0), 4.0, CORAL);
            ui.painter().galley(bar.min + vec2(34.0, 9.0), galley, CREAM);
            top = bar.bottom() + 16.0;
        }
        // Wider than the cards, so that their glow and the scroll bar have room.
        let library = Rect::from_min_max(pos2(column.left(), top), pos2(column.right() + 24.0, window.bottom()));
        let mut child = ui.new_child(UiBuilder::new().max_rect(library));
        child.set_clip_rect(Rect::from_min_max(pos2(window.left(), top - 4.0), window.max));
        ScrollArea::vertical().auto_shrink(false).show(&mut child, |ui| {
            ui.set_clip_rect(Rect::from_min_max(pos2(window.left(), top - 4.0), window.max));
            ui.set_max_width(width);
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.add_space(4.0);
            self.library(ui, &view);
            ui.add_space(18.0);
        });

        if let Some(dialog) = self.dialog.take() {
            self.dialog = dialogs::show(ui.ctx(), dialog, &view, &self.engine);
        }
    }
}

/// Whether online play works, next to the status of the games. Returns where it ends.
fn online_play(ui: &Ui, at: Pos2, online: Online) -> f32 {
    let (text, color, details) = match online {
        Online::Checking => ("Checking online play", FAINT, "Asking the service for online play…"),
        Online::Available => ("Online play available", LEAF, "Hosting and joining friends by code works."),
        Online::Unavailable => (
            "Online play unavailable",
            CORAL,
            "Joining by code won’t work right now. The games still start, and playing alone or by direct address is \
             not affected.",
        ),
        Online::Offline => {
            ("You’re offline", CORAL, "Joining by code needs the internet. Installed games still start.")
        }
    };
    let galley = ui.painter().layout_no_wrap(text.into(), body(14.5), SOFT);
    let rect = Rect::from_min_size(at - vec2(0.0, galley.size().y / 2.0), galley.size() + vec2(13.0, 0.0));
    theme::dot(ui.painter(), pos2(at.x + 4.0, at.y), color, online == Online::Available);
    ui.painter().galley(rect.min + vec2(13.0, 0.0), galley, SOFT);
    let response = ui.interact(rect.expand(4.0), Id::unique("online"), Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
    response.on_hover_text(details);
    rect.right()
}

fn status(view: &View) -> String {
    if view.checking {
        return "Checking for new releases…".into();
    }
    let updates = view.games.iter().filter(|g| g.installed.is_some() && g.available.is_some()).count();
    let news = match updates {
        0 if view.games.iter().any(|g| g.installed.is_some()) => "Your games are up to date".into(),
        0 => format!("{} games", view.games.len()),
        1 => "1 update".into(),
        n => format!("{n} updates"),
    };
    match view.checked_at {
        Some(at) => format!("{news}  ·  checked {}", ago(now().saturating_sub(at))),
        None => news,
    }
}

fn ago(seconds: u64) -> String {
    match seconds {
        0..60 => "just now".into(),
        60..5400 => format!("{} min ago", seconds.div_ceil(60)),
        5400..129_600 => format!("{} hours ago", (seconds + 1800) / 3600),
        _ => format!("{} days ago", (seconds + 43_200) / 86_400),
    }
}

/// Only ever to pages of the games and the launcher.
fn open_url(url: &str) {
    debug_assert!(url.starts_with("https://github.com/"));
    let _ = open::that_detached(url);
}

/// 48.3 MB
fn megabytes(bytes: u64) -> String {
    let mb = bytes as f64 / 1e6;
    if mb < 100.0 { format!("{mb:.1} MB") } else { format!("{mb:.0} MB") }
}
