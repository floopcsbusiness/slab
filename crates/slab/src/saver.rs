//! The screensaver: wallpapers over everything, until somebody touches the computer.
use crate::screens::{self, Screen};
use crate::settings::{self, Settings, Show};
use crate::wall::{News, Order, Setup, Spot, Wall};
use engine::window::Place;
use formats::Result;
use formats::project::Project;
use formats::steam::Library;
use std::path::Path;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::WindowsAndMessaging::{GetClientRect, GetCursorPos, IsWindow};

fn touched() -> (u32, POINT) {
    let mut i = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    let mut p = POINT::default();
    unsafe {
        let _ = GetLastInputInfo(&mut i);
        let _ = GetCursorPos(&mut p);
    }
    (i.dwTime, p)
}

/// `inside` is the little screen in the Windows settings.
pub fn run(inside: Option<HWND>) -> Result<()> {
    let s = Settings::load().unwrap_or_default();
    let library = s.steam().map(|p| Library::locate(&p)).unwrap_or_default();
    let mut screens = screens::list();
    if let Some(h) = inside {
        let mut r = RECT::default();
        let _ = unsafe { GetClientRect(h, &mut r) };
        screens = vec![Screen { rect: [0, 0, r.right, r.bottom], ..screens.into_iter().next().unwrap_or_default() }];
    }
    let (tell, news) = channel();
    let mut walls = Vec::new();
    for (i, (key, _, spots)) in crate::host::areas(s.layout, &screens).into_iter().enumerate() {
        let own = Show { wallpaper: s.screensaver.wallpaper.clone(), ..Default::default() };
        let show = if own.wallpaper.is_empty() { s.screens.get(&key).cloned().unwrap_or_default() } else { own };
        let Some((folder, ..)) = s.current(&show) else { continue };
        let Ok(project) = Project::load(Path::new(&folder)) else { continue };
        let setup = Setup {
            id: i as u64,
            project,
            assets: library.assets().unwrap_or_default(),
            place: inside.map_or(Place::Cover, Place::Inside),
            spots: if inside.is_some() { vec![Spot::whole(screens[0].rect)] } else { spots },
            user: s.wallpapers.get(&folder).cloned().unwrap_or_default(),
            fps: s.general.fps as f32,
            volume: if s.screensaver.sound && inside.is_none() && !s.general.muted { s.general.volume as f32 / 100.0 } else { 0.0 },
            media: false,
            screensaver: true,
            from: 0.0,
            cache: settings::cache(),
            storage: settings::home().join("storage"),
        };
        let tell = tell.clone();
        walls.push(Wall::start(setup, move |id, n| _ = tell.send((id, n))));
    }
    let (first, began) = (touched(), Instant::now());
    loop {
        while let Ok((id, n)) = news.try_recv() {
            match n {
                News::Ready { .. } => {
                    if let Some(w) = walls.iter().find(|w| w.id == id) {
                        w.tell(Order::Show { old: None, way: 0, seconds: 0.0 });
                    }
                }
                News::Failed(e) => {
                    crate::log(&format!("screensaver: {e}"));
                    walls.retain(|w| w.id != id);
                }
                _ => {}
            }
        }
        let done = match inside {
            Some(h) => !unsafe { IsWindow(Some(h)) }.as_bool(),
            None => {
                let (time, at) = touched();
                let moved = (at.x - first.1.x).abs().max((at.y - first.1.y).abs());
                // A desk that shakes a little should not end it, a key or a click should.
                moved > 10 || time != first.0 && moved == 0 && began.elapsed() > Duration::from_millis(500)
            }
        };
        if done || walls.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    drop(walls);
    Wall::wait(Duration::from_secs(1));
    Ok(())
}
