//! Uses the window by itself and saves pictures of it, for testing. Not part of the finished program.
use egui::*;
use engine::gfx::{Gpu, Target, encode_png};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::time::Duration;

thread_local! {
    /// Name and place of everything a screen reader would see.
    static SEEN: RefCell<Vec<(String, Rect)>> = const { RefCell::new(Vec::new()) };
}

pub fn see(u: &accesskit::TreeUpdate) {
    let name = |n: &accesskit::Node| n.label().or(n.value()).map(str::to_owned);
    let all = u.nodes.iter().filter_map(|(_, n)| Some((name(n)?, n.bounds()?)));
    SEEN.set(all.map(|(s, b)| (s, Rect::from_min_max(pos2(b.x0 as f32, b.y0 as f32), pos2(b.x1 as f32, b.y1 as f32)))).collect());
}

pub struct Drive {
    steps: VecDeque<String>,
    time: f64,
    left: f64,
    at: Pos2,
    shot: Option<String>,
    size: [f32; 2],
    folder: std::path::PathBuf,
}

#[derive(Debug)]
struct Dropped(std::path::PathBuf);

impl DroppedFile for Dropped {
    fn path(&self) -> &std::path::Path {
        &self.0
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}

const STEP: f64 = 1.0 / 60.0;

impl Drive {
    /// Steps come from the file in `SLAB_DRIVE`, one per line.
    pub fn new() -> Option<Self> {
        let f = std::path::PathBuf::from(std::env::var_os("SLAB_DRIVE")?);
        let mut steps: VecDeque<String> = std::fs::read_to_string(&f).ok()?.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_owned).collect();
        let size = steps.front().and_then(|s| s.strip_prefix("size ")).map(|s| s.split(' ').filter_map(|n| n.parse().ok()).collect::<Vec<f32>>());
        if size.is_some() {
            steps.pop_front();
        }
        let size = size.and_then(|s| s.try_into().ok()).unwrap_or([1360.0, 860.0]);
        Some(Self { steps, time: 0.0, left: 0.0, at: pos2(-10.0, -10.0), shot: None, size, folder: f.parent()?.into() })
    }

    /// Out of sight, so nobody is disturbed.
    pub fn window(&self, a: egui_winit::winit::window::WindowAttributes) -> egui_winit::winit::window::WindowAttributes {
        use egui_winit::winit::dpi::{PhysicalPosition, PhysicalSize};
        a.with_active(false).with_maximized(false).with_position(PhysicalPosition::new(-9000, 200)).with_inner_size(PhysicalSize::new(self.size[0], self.size[1]))
    }

    fn find(&self, name: &str) -> Option<Rect> {
        SEEN.with_borrow(|s| {
            let (name, nth) = name.rsplit_once('#').and_then(|(n, i)| Some((n, i.parse::<usize>().ok()?))).unwrap_or((name, 0));
            let exact: Vec<_> = s.iter().filter(|x| x.0.eq_ignore_ascii_case(name)).collect();
            let some: Vec<_> = s.iter().filter(|x| x.0.to_lowercase().contains(&name.to_lowercase())).collect();
            exact.get(nth).or(some.get(nth)).map(|x| x.1)
        })
    }

    /// Adds what a person would do now. Returns false at the end.
    pub fn step(&mut self, raw: &mut RawInput) -> bool {
        raw.events.retain(|e| !matches!(e, Event::PointerMoved(_) | Event::PointerGone | Event::PointerButton { .. } | Event::MouseWheel { .. }));
        self.time += STEP;
        raw.time = Some(self.time);
        raw.predicted_dt = STEP as f32;
        raw.focused = true;
        raw.events.push(Event::PointerMoved(self.at));
        if self.left > 0.0 {
            self.left -= STEP;
            return true;
        }
        let Some(s) = self.steps.pop_front() else { return false };
        let (what, rest) = s.split_once(' ').unwrap_or((&s, ""));
        let button = |at, button, pressed| Event::PointerButton { pos: at, button, pressed, modifiers: Modifiers::NONE };
        match what {
            "wait" => self.left = rest.parse().unwrap_or(1.0),
            "real" => {
                // Lets things that load in the background catch up.
                std::thread::sleep(Duration::from_millis(30));
                let n: f64 = rest.parse().unwrap_or(1.0);
                if n > 0.03 {
                    self.steps.push_front(format!("real {}", n - 0.03));
                }
            }
            "over" | "click" | "press" | "right" => {
                let at = match rest.strip_prefix('@') {
                    Some(c) => c.split(',').filter_map(|n| n.parse::<f32>().ok()).collect::<Vec<_>>().try_into().ok().map(|[x, y]: [f32; 2]| pos2(x, y)),
                    None => self.find(rest).map(|r| r.center()),
                };
                match at {
                    Some(at) => self.at = at,
                    None => println!("there is no {rest:?}"),
                }
                let b = if what == "right" { "2" } else { "1" };
                match what {
                    "over" => {}
                    "press" => self.steps.push_front(format!("down {b}")),
                    _ => {
                        self.steps.push_front(format!("up {b}"));
                        self.steps.push_front("wait 0.05".into());
                        self.steps.push_front(format!("down {b}"));
                    }
                }
                self.left = 0.02;
            }
            "down" | "up" => {
                let b = if rest == "2" { PointerButton::Secondary } else { PointerButton::Primary };
                raw.events.push(button(self.at, b, what == "down"));
            }
            "move" => {
                let v: Vec<f32> = rest.split(',').filter_map(|n| n.parse().ok()).collect();
                if let [x, y] = v[..] {
                    self.at += vec2(x, y);
                }
            }
            "scroll" => raw.events.push(Event::MouseWheel { unit: MouseWheelUnit::Point, delta: vec2(0.0, rest.parse().unwrap_or(0.0)), phase: TouchPhase::Move, modifiers: Modifiers::NONE, source: MouseWheelSource::Wheel }),
            "key" => {
                let mut m = Modifiers::NONE;
                let mut key = None;
                for k in rest.split('+') {
                    match k {
                        "Ctrl" => (m.ctrl, m.command) = (true, true),
                        "Alt" => m.alt = true,
                        "Shift" => m.shift = true,
                        _ => key = Key::from_name(k),
                    }
                }
                if let Some(key) = key {
                    for pressed in [true, false] {
                        raw.events.push(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: m });
                    }
                }
            }
            "type" => raw.events.push(Event::Text(rest.into())),
            "drop" => raw.dropped_files.push(std::sync::Arc::new(Dropped(rest.into()))),
            "zoom" => raw.viewports.values_mut().for_each(|v| v.native_pixels_per_point = rest.parse().ok()),
            "shot" => self.shot = Some(rest.into()),
            "names" => SEEN.with_borrow(|s| println!("{}", s.iter().map(|x| x.0.as_str()).collect::<Vec<_>>().join(" | "))),
            _ => println!("unknown step {s:?}"),
        }
        true
    }

    pub fn drawn(&mut self, gpu: &Gpu, picture: &Target, ctx: &Context) {
        ctx.enable_accesskit();
        let Some(name) = self.shot.take() else { return };
        let done = gpu.read(picture).and_then(|px| encode_png(picture.w, picture.h, &px)).and_then(|p| std::fs::write(self.folder.join(format!("{name}.png")), p).map_err(|e| e.to_string()));
        if let Err(e) = done {
            println!("picture {name}: {e}");
        }
    }
}
