//! `listen <secs> <every ms> [scene id]`: prints the levels of what the computer plays, while an installed scene plays its own sounds.
use engine::{capture::Capture, scene::{Options, Scene}, sound::Output, world::Input};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let gpu = std::rc::Rc::new(engine::gfx::Gpu::new().unwrap());
    let (secs, every): (f32, u32) = (a[0].parse().unwrap(), a[1].parse().unwrap());
    let lib = formats::steam::Library::locate(std::path::Path::new("C:/Program Files (x86)/Steam"));
    let mut scene = a.get(2).map(|id| {
        let p = formats::project::Project::load(std::path::Path::new(id)).unwrap();
        Scene::load(&gpu, &p, &lib.assets().unwrap(), Options { size: [320, 180], ..Default::default() }).unwrap()
    });
    let out = scene.is_some().then(|| Output::new().unwrap());
    let (mut c, start, mut next) = (Capture::default(), std::time::Instant::now(), 0);
    while start.elapsed().as_secs_f32() < secs {
        let s = c.hear(1.0 / 30.0);
        if let Some(scene) = &mut scene {
            scene.step(1.0 / 30.0, Input { pointer: [0.5; 2], ..Default::default() }, s.clone());
            scene.play(out.as_deref(), 0.05);
            for p in scene.problems() { println!("{p}"); }
        }
        let ms = start.elapsed().as_millis() as u32;
        if ms >= next {
            next = ms + every;
            println!("{ms} {}", s.b64.as_flattened().iter().map(|v| format!("{v:.4}")).collect::<Vec<_>>().join(" "));
        }
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    if let Some(e) = c.error { println!("error: {e}"); }
}
