//! What opens on top of the library.

use eframe::egui::{Context, Frame, Id, Label, Margin, Modal, Rect, RichText, ScrollArea, Sense, Ui, vec2};
use launcher::{
    NAME, OWNER, REPO, VERSION,
    engine::{Command, Engine, GameView, View},
};

use super::{
    open_url,
    theme::{self, CARD, CORAL, CREAM, DEEP, FAINT, Icon, PINK, RAISED, SOFT, body, bold, serif},
};

pub enum Dialog {
    Settings,
    Notes(String),
    Uninstall(String),
    Error(String),
}

/// Shows a dialog, and returns it if it stays open.
pub fn show(ctx: &Context, dialog: Dialog, view: &View, engine: &Engine) -> Option<Dialog> {
    let game = match &dialog {
        Dialog::Settings => None,
        Dialog::Notes(id) | Dialog::Uninstall(id) | Dialog::Error(id) => {
            Some(view.games.iter().find(|g| g.game.id == *id)?)
        }
    };
    let frame = Frame::NONE.fill(CARD).corner_radius(18).inner_margin(Margin::same(26)).shadow(theme::shadow(40, 0.5));
    let frame = frame.stroke((1.0, CREAM.gamma_multiply(0.14)));
    let response =
        Modal::new(Id::unique("dialog")).frame(frame).backdrop_color(DEEP.gamma_multiply(0.72)).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 120.0).min(520.0));
            ui.spacing_mut().item_spacing.y = 10.0;
            match (&dialog, game) {
                (Dialog::Notes(_), Some(game)) => notes(ui, game),
                (Dialog::Uninstall(id), Some(game)) => uninstall(ui, id, game, engine),
                (Dialog::Error(id), Some(game)) => error(ui, id, game, engine),
                _ => settings(ui, view, engine),
            }
        });
    (!response.should_close() && !response.inner).then_some(dialog)
}

fn title(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).font(serif(24.0)));
    ui.add_space(2.0);
}

/// A row of buttons at the right, the main one last. Returns the one that was clicked.
fn row(ui: &mut Ui, buttons: &[(&str, eframe::egui::Color32)]) -> Option<usize> {
    ui.add_space(8.0);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::hover());
    let mut right = rect.right();
    let mut clicked = None;
    for (i, (text, color)) in buttons.iter().enumerate().rev() {
        let width = ui.painter().layout_no_wrap((*text).into(), bold(15.5), CREAM).size().x + 44.0;
        let place = Rect::from_min_size(eframe::egui::pos2(right - width, rect.top()), vec2(width, 42.0));
        if theme::button(ui, Id::unique(("dialog", *text)), place, text, Icon::None, *color, *color == RAISED).clicked()
        {
            clicked = Some(i);
        }
        right -= width + 10.0;
    }
    clicked
}

fn notes(ui: &mut Ui, game: &GameView) -> bool {
    title(ui, &format!("What’s new in {}", game.game.title));
    let height = (ui.ctx().content_rect().height() - 260.0).clamp(120.0, 460.0);
    ScrollArea::vertical().max_height(height).auto_shrink([false, true]).show(ui, |ui| {
        ui.set_max_width(ui.available_width() - 14.0);
        for (i, note) in game.notes.iter().enumerate() {
            if i > 0 {
                ui.add_space(14.0);
            }
            ui.horizontal(|ui| {
                ui.label(RichText::new(&note.version).font(bold(17.0)).color(PINK));
                ui.label(RichText::new(&note.date).font(body(14.0)).color(FAINT));
            });
            let text = if note.text.is_empty() { "No notes for this release." } else { &note.text };
            text.lines().for_each(|line| note_line(ui, line));
        }
    });
    match row(ui, &[("On GitHub", RAISED), ("Close", CREAM)]) {
        Some(0) => {
            open_url(&format!("{}/releases", game.game.url()));
            false
        }
        clicked => clicked.is_some(),
    }
}

/// A line of a note. What wraps in a list stays right of the bullet.
fn note_line(ui: &mut Ui, line: &str) {
    let text = line.trim_start();
    if text.is_empty() {
        return;
    }
    let indent = (line.len() - text.len()).min(12) as f32 * 7.0;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.add_space(indent);
        let text = if let Some(item) = text.strip_prefix("•  ") {
            ui.label(RichText::new("•").color(PINK));
            ui.add_space(9.0);
            item
        } else {
            text
        };
        ui.add(Label::new(RichText::new(text).color(SOFT)).wrap());
    });
}

fn uninstall(ui: &mut Ui, id: &str, game: &GameView, engine: &Engine) -> bool {
    title(ui, &format!("Uninstall {}?", game.game.title));
    ui.label("This deletes the game’s files from this computer.");
    ui.label(RichText::new("Your saved games and settings stay: the game keeps them in a folder of its own, and finds them again if you come back.").color(SOFT));
    let clicked = row(ui, &[("Keep it", RAISED), ("Uninstall", CORAL)]);
    if clicked == Some(1) {
        engine.send(Command::Uninstall(id.into()));
    }
    clicked.is_some()
}

fn error(ui: &mut Ui, id: &str, game: &GameView, engine: &Engine) -> bool {
    let Some(error) = &game.error else { return true };
    let (short, details) = error.split_once('\n').unwrap_or((error, ""));
    title(ui, &game.game.title);
    ui.label(RichText::new(short).font(bold(16.0)).color(CORAL));
    ScrollArea::vertical().max_height(280.0).auto_shrink([false, true]).show(ui, |ui| {
        ui.add(Label::new(RichText::new(details).color(SOFT)).selectable(true));
    });
    let retry = game.installed.is_none() && game.available.is_some();
    let buttons: &[_] = if retry { &[("Close", RAISED), ("Try again", CREAM)] } else { &[("Close", CREAM)] };
    let clicked = row(ui, buttons);
    match clicked {
        Some(1) => engine.send(Command::Install(id.into())),
        Some(_) => engine.send(Command::DismissError(id.into())),
        None => {}
    }
    clicked.is_some()
}

fn settings(ui: &mut Ui, view: &View, engine: &Engine) -> bool {
    title(ui, "Settings");
    let auto = view.settings.auto_update;
    if theme::switch(
        ui,
        auto,
        "Update games automatically",
        "Installed games get new releases by themselves, but never while you play them.",
    ) {
        engine.send(Command::SetAutoUpdate(!auto));
    }
    ui.add_space(6.0);
    ui.label(RichText::new(format!("{NAME} {VERSION}")).font(body(14.0)).color(FAINT));
    match row(ui, &[("GitHub page", RAISED), ("Done", CREAM)]) {
        Some(0) => {
            open_url(&format!("https://github.com/{OWNER}/{REPO}"));
            false
        }
        clicked => clicked.is_some(),
    }
}
