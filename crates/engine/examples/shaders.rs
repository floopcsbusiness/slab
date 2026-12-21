//! Compiles every shader pair of every installed wallpaper with its default options.
use engine::shader::{Cache, Combos, Library};
use engine::gfx::Gpu;
use formats::{source::Source, steam};
use std::path::Path;

fn main() {
    let lib = steam::Library::locate(Path::new("C:/Program Files (x86)/Steam"));
    let shared = [lib.assets().unwrap()];
    let (projects, _) = formats::project::scan(&lib.wallpaper_roots());
    let gpu = Gpu::new().unwrap();
    let cache = Cache { dir: None };
    let (mut ok, mut bad) = (0, 0);
    let mut seen = std::collections::HashSet::new();
    let t = std::time::Instant::now();
    for p in &projects {
        let src = Source::open(&p.content, &shared).unwrap();
        for n in src.names().iter().filter_map(|n| n.strip_prefix("shaders/")?.strip_suffix(".frag")) {
            let (Some(v), Some(f)) = (src.read(&format!("shaders/{n}.vert")), src.read(&format!("shaders/{n}.frag"))) else { continue };
            if !seen.insert((v, f)) {
                continue;
            }
            let l = Library::default();
            let r = l.source(&src, n).and_then(|s| {
                let c = s.combos(&Combos::new(), &|_| None, &Combos::new());
                l.program(&gpu, &cache, &s, c)
            });
            match r {
                Ok(_) => ok += 1,
                Err(e) => {
                    bad += 1;
                    println!("{} {}", p.id, e.replace('\n', " ").chars().take(330).collect::<String>());
                }
            }
        }
    }
    println!("{ok} compiled, {bad} failed in {:?}", t.elapsed());
}
