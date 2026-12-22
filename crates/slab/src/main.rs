mod settings;
mod wall;

use std::sync::mpsc::channel;
use std::time::{Duration, Instant};
use wall::*;

fn main() {
    let _ = unsafe { windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    // Proof of concept: slab <desktop|framed> <seconds each> <transition> <folder>...
    let a: Vec<String> = std::env::args().skip(1).collect();
    let steam = std::path::Path::new("C:/Program Files (x86)/Steam");
    let library = formats::steam::Library::locate(steam);
    let (w, h) = unsafe {
        use windows::Win32::UI::WindowsAndMessaging::*;
        (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN))
    };
    let desktop = a[0] == "desktop";
    let (send, news) = channel();
    let mut walls: Vec<Wall> = Vec::new();
    for (i, f) in a[3..].iter().enumerate() {
        let dir = if f.contains('/') || f.contains('\\') { f.into() } else { steam.join("steamapps/workshop/content/431960").join(f) };
        let rect = if desktop { [0, 0, w, h] } else { [100, 100, 1280, 720] };
        let setup = Setup {
            id: i as u64,
            project: formats::project::Project::load(&dir).unwrap(),
            assets: library.assets().unwrap(),
            place: if desktop { engine::window::Place::Desktop } else { engine::window::Place::Framed },
            spots: vec![Spot::whole(rect)],
            user: Default::default(),
            fps: 30.0,
            volume: 0.0,
            media: false,
            screensaver: false,
            cache: std::env::temp_dir().join("slab-test"),
            storage: std::env::temp_dir().join("slab-test/storage"),
        };
        let t0 = Instant::now();
        let send = send.clone();
        let wall = Wall::start(setup, move |id, n| _ = send.send((id, n)));
        let mut until = None;
        while until.is_none_or(|u| Instant::now() < u) {
            match news.recv_timeout(Duration::from_millis(100)) {
                Ok((id, News::Ready { .. })) if id == wall.id => {
                    println!("{f}: ready after {:?}", t0.elapsed());
                    let old = walls.last().and_then(|w| {
                        let (send, picture) = channel();
                        w.tell(Order::Snapshot(send));
                        picture.recv_timeout(Duration::from_secs(2)).ok()
                    });
                    println!("snapshot after {:?}", t0.elapsed());
                    wall.tell(Order::Show { old, way: a[2].parse().unwrap(), seconds: 1.5 });
                }
                Ok((id, News::Shown)) if id == wall.id => {
                    println!("shown after {:?}", t0.elapsed());
                    if let Some(w) = walls.pop() {
                        w.tell(Order::Quit);
                    }
                    until = Some(Instant::now() + Duration::from_secs_f32(a[1].parse().unwrap()));
                }
                Ok((id, n)) => {
                    println!("{id}: {n:?}");
                    if matches!(n, News::Failed(_)) {
                        until = Some(Instant::now());
                    }
                }
                Err(_) => {}
            }
        }
        walls.push(wall);
    }
}
