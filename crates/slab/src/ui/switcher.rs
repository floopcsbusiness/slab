//! The small window that a hotkey brings up to change the wallpaper quickly.
use super::kit::*;
use super::*;

pub const SIZE: [f32; 2] = [1000.0, 640.0];

#[derive(Default)]
pub struct State {
    /// What was searched for when the choice was made.
    searched: String,
    /// The list has been there once, so the first choice was brought into view.
    seen: bool,
    /// Set when the window should go away.
    pub close: bool,
}

/// Where an arrow key leads in a list shown in rows. Stays inside the list.
fn step(at: Option<usize>, count: usize, columns: usize, key: Key) -> Option<usize> {
    let last = count.checked_sub(1)?;
    let Some(at) = at else { return Some(0) };
    Some(match key {
        Key::ArrowLeft => at.saturating_sub(1),
        Key::ArrowRight => at + 1,
        Key::ArrowUp => at.checked_sub(columns).unwrap_or(at),
        // The last row may be shorter, but it can always be reached.
        Key::ArrowDown if at / columns < last / columns => at + columns,
        _ => at,
    }
    .min(last))
}

impl App {
    pub fn switcher_page(&mut self, ui: &mut Ui) {
        let p = pal();
        let ctx = ui.ctx().clone();
        // While a menu or question is open, the keys belong to it.
        let busy = Popup::is_any_open(&ctx) || self.question.is_some();
        let mut go = None;
        if !busy {
            if ctx.input(|i| i.key_pressed(Key::Escape)) {
                self.switcher.close = true;
            }
            // A button that was reached with Tab keeps its own keys.
            if ctx.text_edit_focused() || ctx.memory(|m| m.focused().is_none()) {
                let key = |k| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, k));
                go = [Key::ArrowLeft, Key::ArrowRight, Key::ArrowUp, Key::ArrowDown].into_iter().find(|k| key(*k));
                if key(Key::Enter) && let Some(e) = self.pick.as_ref().and_then(|k| self.library.get(k)).cloned() {
                    self.use_card(&e);
                }
            }
        }
        let r = CentralPanel::no_frame().show(ui, |ui| {
            Frame::new().inner_margin(Margin { left: 20, right: 12, top: 18, bottom: 12 }).show(ui, |ui| {
                self.refresh_list();
                let at = |a: &Self| a.installed.found.iter().position(|e| Some(&e.key) == a.pick.as_ref());
                let mut view = None;
                if let Some(k) = go {
                    view = step(at(self), self.installed.found.len(), self.installed.columns.max(1), k);
                } else if self.switcher.searched != self.installed.search {
                    // Enter takes the best match right away.
                    self.switcher.searched = self.installed.search.clone();
                    view = step(None, self.installed.found.len(), 1, Key::Enter);
                } else if !self.switcher.seen && self.library.ready {
                    self.switcher.seen = true;
                    view = at(self);
                }
                if let Some(i) = view {
                    self.pick = Some(self.installed.found[i].key.clone());
                }
                self.toolbar(ui);
                ui.add_space(6.0);
                let grid = vec2(ui.available_width(), ui.available_height() - 26.0);
                ui.allocate_ui(grid, |ui| self.grid(ui, view));
                ui.add_space(6.0);
                text(ui, "Arrows choose, Enter shows it, Esc closes", 12.0, p.soft);
            });
        });
        // Windows rounds the window in the Minimal style, and draws the line that fits.
        if look() != look::Look::Minimal {
            ui.painter().rect_stroke(r.response.rect, 0.0, look::edge(), StrokeKind::Inside);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrows() {
        // Seven cards in rows of three: 0 1 2 / 3 4 5 / 6
        for (at, key, want) in [
            (None, Key::ArrowDown, Some(0)),
            (Some(0), Key::ArrowLeft, Some(0)),
            (Some(2), Key::ArrowRight, Some(3)),
            (Some(6), Key::ArrowRight, Some(6)),
            (Some(1), Key::ArrowUp, Some(1)),
            (Some(4), Key::ArrowUp, Some(1)),
            (Some(1), Key::ArrowDown, Some(4)),
            (Some(5), Key::ArrowDown, Some(6)),
            (Some(6), Key::ArrowDown, Some(6)),
        ] {
            assert_eq!(step(at, 7, 3, key), want, "{at:?} {key:?}");
        }
        assert_eq!(step(None, 0, 3, Key::ArrowDown), None);
        assert_eq!(step(Some(4), 0, 3, Key::ArrowDown), None);
    }
}
