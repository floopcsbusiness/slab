//! What is only seen the first time, and when Wallpaper Engine runs at the same time.
use super::details::switch;
use super::kit::*;
use super::*;
use crate::original;

/// A line above the page that slides in and out, with its buttons from right to left.
pub fn notice(ui: &mut Ui, id: &'static str, there: bool, words: &str, buttons: impl FnOnce(&mut Ui)) {
    let t = follow(ui.ctx(), Id::unique(id), there as u8 as f32, 0.3, LIFT);
    if t <= 0.0 {
        return;
    }
    let frame = Frame::new().fill(pal().accent).inner_margin(Margin::symmetric(20, 0));
    Panel::top(id).exact_size((46.0 * t).max(1.0)).resizable(false).frame(frame).show_separator_line(false).show(ui, |ui| {
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            text(ui, words, 13.0, pal().on);
            ui.with_layout(egui::Layout::right_to_left(Align::Center), buttons);
        });
    });
}

impl App {
    /// A line above the page while both programs draw on the desktop.
    pub fn both(&mut self, ui: &mut Ui) {
        let there = original::runs() && !self.both_fine;
        if there {
            // Notices when it ends by itself.
            ui.ctx().request_repaint_after(Duration::from_secs(1));
        }
        notice(ui, "both", there, "Wallpaper Engine is running too. Both draw on the same desktop.", |ui| {
            if Push::icon(CLOSE).small().named(ui, "Leave both on").clicked() {
                self.both_fine = true;
            }
            if ui.add(Push::new("Close Wallpaper Engine").small()).clicked() {
                original::close();
            }
        });
    }

    pub fn welcome(&mut self, ctx: &Context) {
        if self.set.general.welcomed {
            return;
        }
        let (n, found) = (self.library.all.len(), self.set.steam().is_some());
        let mut done = false;
        let open = dialog(ctx, "welcome", 480.0, |ui| {
            text(ui, "Hello", 30.0, pal().ink);
            ui.add_space(6.0);
            let words = match (found, n) {
                (false, _) => "Steam was not found. Choose its folder in the settings to see your wallpapers.".into(),
                (_, 0) => "Looking for your wallpapers.".into(),
                _ => format!("{n} wallpapers are ready. What you had set in Wallpaper Engine came along: the wallpaper, its options, playlists, favorites and when to pause. Wallpaper Engine itself was not changed."),
            };
            text(ui, &words, 13.0, pal().soft);
            ui.add_space(14.0);
            let g = &mut self.set.general;
            switch(ui, &mut g.autostart, "Start together with Windows");
            switch(ui, &mut g.media, "Let wallpapers see which song is playing");
            switch(ui, &mut g.hide_icons, "Hide the desktop icons");
            ui.add_space(10.0);
            text(ui, "Closing this window keeps the wallpaper running. Quit from the icon next to the clock.", 12.0, pal().soft);
            ui.add_space(16.0);
            done = ui.add(Push::new("Show me").strong()).clicked();
        });
        if done || open.is_none() {
            self.set.general.welcomed = true;
        }
    }
}
