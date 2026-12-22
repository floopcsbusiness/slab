//! `render <out folder> <seconds> <shard>/<shards> [ids...]`: draws scenes offscreen for comparison.
use engine::{gfx::{Gpu, encode_png}, pass::Spectrum, render::Renderer, value::Val, world::{Input, World}};
use formats::{project::{Kind, Project}, source::Source};
use std::{collections::HashMap, path::{Path, PathBuf}, rc::Rc, time::Instant};

const STEAM: &str = "C:/Program Files (x86)/Steam/steamapps";

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (out, secs) = (PathBuf::from(&a[0]), a[1].parse::<f32>().unwrap());
    let (n, of) = a[2].split_once('/').map(|(n, o)| (n.parse::<usize>().unwrap(), o.parse::<usize>().unwrap())).unwrap();
    let mut ids: Vec<String> = a[3..].to_vec();
    let root = Path::new(STEAM).join("workshop/content/431960");
    if ids.is_empty() {
        ids = std::fs::read_dir(&root).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        ids.sort();
    }
    let _ = std::fs::create_dir_all(&out);
    let gpu = Gpu::new().unwrap();
    for id in ids.iter().enumerate().filter(|(i, _)| i % of == n).map(|x| x.1) {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| one(&gpu, &root.join(id), &out, secs)));
        match r {
            Ok(Ok(s)) if s.is_empty() => {}
            Ok(Ok(s)) => println!("{id} {s}"),
            Ok(Err(e)) => println!("{id} FAILED {e}"),
            Err(_) => println!("{id} PANIC"),
        }
    }
}

fn one(gpu: &Rc<Gpu>, dir: &Path, out: &Path, secs: f32) -> engine::Result<String> {
    let p = Project::load(dir)?;
    if p.kind != Kind::Scene {
        return Ok(String::new());
    }
    let assets = Path::new(STEAM).join("common/wallpaper_engine/assets");
    let files = Rc::new(Source::open(&p.content, &[assets])?);
    let user: HashMap<String, Val> = p.properties.iter().filter_map(|(k, v)| Some((k.clone(), Val::from_json(&v["value"])?))).collect();
    let t0 = Instant::now();
    let (w, h) = (1280, 720);
    let mut world = World::load(files.clone(), "scene.json", user)?;
    world.screen = [w as f32, h as f32];
    // FX=n keeps only the first n effects of every layer, to find the one that breaks.
    if let Some(n) = std::env::var("FX").ok().and_then(|v| v.parse::<usize>().ok()) {
        world.objects.iter_mut().for_each(|o| o.effects.truncate(n));
    }
    let hdr = world.general.flag("hdr", false);
    let mut r = Renderer::new(gpu.clone(), files, Some(std::env::temp_dir().join("slab-shaders")), w, h, hdr, false)?;
    let dt = 1.0 / 30.0;
    for _ in 0..(secs / dt) as usize {
        world.advance(dt, Input { pointer: [0.5; 2], down: false });
        world.puppets();
        world.transforms();
        r.draw(&world, Spectrum::default())?;
    }
    let px = r.read_frame()?;
    let name = dir.file_name().unwrap().to_string_lossy().into_owned();
    std::fs::write(out.join(format!("{name}.png")), encode_png(w, h, &px)?).map_err(|e| e.to_string())?;
    gpu.clear_pool();
    let ms = t0.elapsed().as_millis();
    Ok(if r.problems.is_empty() { format!("ok {ms}ms") } else { format!("ok {ms}ms | {}", r.problems.join(" | ")) })
}
