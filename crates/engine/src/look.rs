//! Where a finished picture goes on a screen, and how its colours are adjusted.
use formats::json::{self, Value};

/// The numbers the original stores for each way to place a picture.
pub const COVER: u32 = 0;
pub const FIT: u32 = 1;
pub const STRETCH: u32 = 2;
pub const POSITION: u32 = 3;
pub const FREE: u32 = 4;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub mode: u32,
    /// Which end shows when a picture is too big, in percent.
    pub position: f32,
    /// Place of the picture for `POSITION` and `FREE`, in percent.
    pub at: [f32; 2],
    pub zoom: f32,
    pub flip: bool,
    /// Contrast, brightness, saturation (1 changes nothing) and hue in turns.
    pub tint: [f32; 4],
}

impl Default for Look {
    fn default() -> Self {
        Self { mode: COVER, position: 50.0, at: [50.0; 2], zoom: 100.0, flip: false, tint: NEUTRAL }
    }
}

pub const NEUTRAL: [f32; 4] = [1.0, 1.0, 1.0, 0.0];

impl Look {
    /// Reads the settings every wallpaper has, by the names the original uses.
    pub fn read<'a>(get: impl Fn(&str) -> Option<&'a Value>) -> Self {
        let num = |k: &str, d: f32| get(k).and_then(json::num).map_or(d, |v| v as f32);
        let on = |k: &str| get(k).and_then(json::boolean).unwrap_or(false);
        let part = |k: &str| num(k, 50.0).clamp(0.0, 100.0);
        let gain = |k: &str| (part(k) / 50.0).sqrt();
        Self {
            mode: num("alignment", 0.0) as u32,
            position: part("alignmentposition"),
            at: [part("alignmentx"), part("alignmenty")],
            zoom: num("alignmentz", 100.0).clamp(0.0, 190.0),
            flip: on("alignmentfliph"),
            tint: if on("wec_e") { [gain("wec_con"), (part("wec_brs") / 50.0).powi(2), gain("wec_sa"), part("wec_hue") / 100.0 - 0.5] } else { NEUTRAL },
        }
    }

    /// Left, top, width and height of a picture in a window.
    pub fn place(&self, window: [f32; 2], picture: [f32; 2]) -> [f32; 4] {
        let fill = [0, 1].map(|i| window[i] / picture[i].max(1.0));
        let scale = match self.mode {
            FIT => fill[0].min(fill[1]),
            STRETCH => return [0.0, 0.0, window[0], window[1]],
            POSITION => 1.0,
            FREE => (2.0 - self.zoom / 100.0).powi(-4),
            _ => fill[0].max(fill[1]),
        };
        let size = picture.map(|v| v * scale);
        let free = [0, 1].map(|i| window[i] - size[i]);
        let at = match self.mode {
            POSITION => [0, 1].map(|i| free[i] * self.at[i] / 100.0),
            FREE => [0, 1].map(|i| free[i] / 2.0 + (self.at[i] - 50.0) / 50.0 * (window[i] + size[i]) / 2.0),
            _ => [free[0] * (1.0 - self.position / 100.0), free[1] * self.position / 100.0],
        };
        [at[0], at[1], size[0], size[1]]
    }

    /// The size to draw a scene at so that it is sharp once placed.
    pub fn canvas(&self, window: [f32; 2], picture: [f32; 2]) -> [u32; 2] {
        // Stretching happens to the finished picture.
        let look = if self.mode == STRETCH { Self::default() } else { *self };
        let [_, _, w, h] = look.place(window, picture);
        let most = window[0].max(window[1]).max(1.0) * 2.0;
        let shrink = (most / w.max(h)).min(1.0);
        [w, h].map(|v| ((v * shrink).round() as u32).max(1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Numbers measured in the original with a 1280x720 scene.
    #[test]
    fn places_like_the_original() {
        let at = |mode, position, x, y, zoom, window| {
            let l = Look { mode, position, at: [x, y], zoom, ..Default::default() };
            l.place(window, [1280.0, 720.0]).map(|v| v.round() as i32)
        };
        let tall = [1000.0, 700.0];
        assert_eq!(at(COVER, 50.0, 0.0, 0.0, 100.0, tall), [-122, 0, 1244, 700]);
        assert_eq!(at(COVER, 0.0, 0.0, 0.0, 100.0, tall), [-244, 0, 1244, 700]);
        assert_eq!(at(COVER, 100.0, 0.0, 0.0, 100.0, [1280.0, 500.0]), [0, -220, 1280, 720]);
        assert_eq!(at(FIT, 0.0, 0.0, 0.0, 100.0, tall), [0, 0, 1000, 563]);
        assert_eq!(at(STRETCH, 0.0, 0.0, 0.0, 100.0, tall), [0, 0, 1000, 700]);
        assert_eq!(at(POSITION, 0.0, 100.0, 0.0, 75.0, [640.0, 360.0]), [-640, 0, 1280, 720]);
        assert_eq!(at(FREE, 0.0, 50.0, 50.0, 75.0, tall), [238, 203, 524, 295]);
        assert_eq!(at(FREE, 0.0, 100.0, 50.0, 100.0, tall), [1000, -10, 1280, 720]);
    }

    #[test]
    fn reads_the_original_names() {
        let v: Value = json::parse(br#"{"alignment":4,"alignmentz":105,"alignmentx":70,"wec_e":true,"wec_brs":75,"wec_hue":25}"#).unwrap();
        let l = Look::read(|k| v.get(k));
        assert_eq!((l.mode, l.at, l.zoom, l.flip), (FREE, [70.0, 50.0], 105.0, false));
        assert_eq!(l.tint, [1.0, 2.25, 1.0, -0.25]);
        assert_eq!(l.canvas([1000.0, 500.0], [1000.0, 500.0]), [1228, 614]);
        assert_eq!(Look { mode: STRETCH, ..l }.canvas([1000.0, 700.0], [1280.0, 720.0]), [1244, 700]);
    }
}
