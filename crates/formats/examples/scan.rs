//! Parses every texture of every installed scene and reports failures.
use formats::{source::Source, steam::Library, tex::Tex};
use std::{collections::BTreeMap, path::Path, sync::Mutex};

fn main() {
    let lib = Library::locate(Path::new("C:/Program Files (x86)/Steam"));
    let (projects, bad) = formats::project::scan(&lib.wallpaper_roots());
    println!("{} wallpapers, {} unreadable: {bad:?}", projects.len(), bad.len());
    let stats: Mutex<BTreeMap<String, usize>> = Default::default();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let shared = [lib.assets().unwrap()];
    std::thread::scope(|s| {
        for _ in 0..8 {
            s.spawn(|| {
                while let Some(p) = projects.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                    let src = match Source::open(&p.content, &shared) {
                        Ok(s) => s,
                        Err(e) => return println!("{} {e}", p.id),
                    };
                    for n in src.names().iter().filter(|n| n.ends_with(".tex")) {
                        let b = src.read(n).unwrap();
                        let key = match Tex::parse(&b) {
                            Ok(t) => {
                                let m = &t.images[0][0];
                                match m.bytes() {
                                    Ok(b) if t.encoded || t.video => format!("encoded={} video={} head={:?}", t.encoded, t.video, String::from_utf8_lossy(&b[..4.min(b.len())])),
                                    Ok(b) if b.len() == t.format.size(m.width, m.height) => format!("ok {:?} frames={} flags={:x}", t.format, !t.frames.is_empty(), t.flags),
                                    Ok(b) => format!("SIZE {} {n} {:?} {}x{} {}", p.id, t.format, m.width, m.height, b.len()),
                                    Err(e) => format!("FAIL {} {n} {e}", p.id),
                                }
                            }
                            Err(e) => format!("FAIL {} {n} {e}", p.id),
                        };
                        *stats.lock().unwrap().entry(key).or_default() += 1;
                    }
                }
            });
        }
    });
    for (k, n) in stats.into_inner().unwrap() {
        println!("{n:5} {k}");
    }
}
