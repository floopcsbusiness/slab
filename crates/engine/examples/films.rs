//! `films <out folder> <seconds> <shard>/<shards>`: plays every installed video, counts its frames and keeps a picture.
use engine::{gfx::{Gpu, encode_png, shrink}, video::{From, Video}};
use formats::project::{Kind, Project};
use std::{path::Path, time::{Duration, Instant}};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (out, secs) = (Path::new(&a[0]), a[1].parse::<f32>().unwrap());
    let (n, of) = a[2].split_once('/').map(|(n, o)| (n.parse::<usize>().unwrap(), o.parse::<usize>().unwrap())).unwrap();
    std::fs::create_dir_all(out).unwrap();
    let root = Path::new("C:/Program Files (x86)/Steam/steamapps/workshop/content/431960");
    let mut all: Vec<_> = std::fs::read_dir(root).unwrap().flatten().filter_map(|e| Project::load(&e.path()).ok()).filter(|p| p.kind == Kind::Video).collect();
    all.sort_by_key(|p| p.dir.clone());
    let gpu = Gpu::new().unwrap();
    for p in all.iter().enumerate().filter(|(i, _)| i % of == n).map(|x| x.1) {
        let id = p.dir.file_name().unwrap().to_string_lossy().into_owned();
        let play = || -> engine::Result<String> {
            let v = Video::open(&gpu, From::File(&p.content.join(&p.file)), false)?;
            v.play(true);
            let start = Instant::now();
            let (mut first, mut count) = (None, 0);
            while start.elapsed() < Duration::from_secs(8) && first.is_none_or(|f: Instant| f.elapsed().as_secs_f32() < secs) {
                if v.update(&gpu)? {
                    first = first.or(Some(Instant::now()));
                    count += 1;
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            let Some(first) = first else { return Err("no picture within 8 seconds".into()) };
            let t = v.target().ok_or("no target")?;
            let (w, h, px) = shrink(t.w, t.h, gpu.read(t)?, 480);
            std::fs::write(out.join(format!("{id}.png")), encode_png(w, h, &px)?).map_err(|e| e.to_string())?;
            Ok(format!("{}x{} first after {} ms, {:.0} frames a second", t.w, t.h, (first - start).as_millis(), count as f32 / secs))
        };
        println!("{id} {}", play().unwrap_or_else(|e| format!("FAILED {e} ({})", p.file)));
    }
}
