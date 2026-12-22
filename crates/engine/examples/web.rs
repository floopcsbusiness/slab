//! Opens web wallpapers in a window and saves a picture of each: web <out dir> <seconds> <id or folder>...
use engine::gfx::Gpu;
use engine::web::Web;
use engine::window::{Place, Window, pump};
use formats::project::Project;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::RECT;

fn main() -> formats::Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    unsafe { _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED) };
    let gpu = Gpu::new()?;
    let secs: f32 = a[1].parse().unwrap();
    for (n, id) in a[2..].iter().enumerate() {
        let dir = std::path::PathBuf::from(id);
        let dir = if dir.is_dir() { dir } else { std::path::Path::new("C:/Program Files (x86)/Steam/steamapps/workshop/content/431960").join(id) };
        let p = Project::load(&dir)?;
        let (x, y) = (60 + n as i32 * 30, 60 + n as i32 * 30);
        let w = Window::new(&gpu, Place::Framed, "slab web test", RECT { left: x, top: y, right: x + 1280, bottom: y + 720 })?;
        let layer = w.layer()?;
        let t0 = Instant::now();
        let web = Web::open(w.hwnd, &layer, [0, 0, w.size[0] as i32, w.size[1] as i32], &std::env::temp_dir().join("slab-web-test"), &p, &Default::default(), 30.0)?;
        w.commit()?;
        w.show(true);
        let mut greeted = None;
        let mut levels = vec![0.0f32; 128];
        while t0.elapsed().as_secs_f32() < secs {
            pump();
            web.step()?;
            if web.ready() && greeted.is_none() {
                greeted = Some(t0.elapsed());
            }
            if web.hears() {
                levels.iter_mut().enumerate().for_each(|(i, l)| *l = ((t0.elapsed().as_secs_f32() * 5.0 + i as f32 * 0.2).sin() * 0.5 + 0.5) * 0.6);
                web.audio(&levels);
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        let png = web.capture()?;
        std::fs::write(format!("{}/{}.png", a[0], p.id), &png).map_err(|e| e.to_string())?;
        println!("{} loaded after {greeted:?}, listens {}, media {}, picture {} KB", p.title, web.hears(), web.wants_media(), png.len() / 1024);
    }
    Ok(())
}
