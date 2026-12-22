//! `compare <ours> <reference> [sheet folder] [ids...]`: scores renders against reference frames, worst first.
//! With a sheet folder it also writes side-by-side pictures (ours left, reference right).
use engine::gfx::{decode_image, encode_png};
use std::path::Path;

/// Mean colour of cells, which ignores the exact phase of small animations.
fn cells(w: usize, h: usize, px: &[u8], cols: usize, rows: usize) -> Vec<[f32; 3]> {
    let mut out = vec![[0.0; 3]; cols * rows];
    let mut n = vec![0.0; cols * rows];
    for y in 0..h {
        for x in 0..w {
            let c = (y * rows / h) * cols + x * cols / w;
            for k in 0..3 {
                out[c][k] += px[(y * w + x) * 4 + k] as f32;
            }
            n[c] += 1.0;
        }
    }
    out.iter_mut().zip(n).for_each(|(o, n): (&mut [f32; 3], f32)| o.iter_mut().for_each(|v| *v /= n.max(1.0)));
    out
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (ours, reference) = (Path::new(&a[0]), Path::new(&a[1]));
    let only = &a[3.min(a.len())..];
    let mut files: Vec<String> = std::fs::read_dir(ours).unwrap().flatten().filter_map(|e| e.file_name().to_str()?.strip_suffix(".png").map(str::to_owned)).collect();
    files.sort();
    files.retain(|f| only.is_empty() || only.contains(f));
    let next = std::sync::atomic::AtomicUsize::new(0);
    let results = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..12 {
            s.spawn(|| {
                while let Some(id) = files.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                    let load = |p: std::path::PathBuf| std::fs::read(p).ok().and_then(|b| decode_image(&b).ok());
                    let Some((w, h, px)) = load(ours.join(format!("{id}.png"))) else { continue };
                    let mine = cells(w as usize, h as usize, &px, 81, 47);
                    let mut best = (f32::MAX, 0.0, None);
                    for v in ["a", "b"] {
                        let Some((rw, rh, rpx)) = load(reference.join(format!("{id}.{v}.png"))) else { continue };
                        let theirs = cells(rw as usize, rh as usize, &rpx, 81, 47);
                        let d: Vec<f32> = mine.iter().zip(&theirs).map(|(a, b)| (0..3).map(|k| (a[k] - b[k]).abs()).sum::<f32>() / 3.0).collect();
                        let mean = d.iter().sum::<f32>() / d.len() as f32;
                        let off = d.iter().filter(|d| **d > 16.0).count() as f32 / d.len() as f32 * 100.0;
                        if mean < best.0 {
                            best = (mean, off, Some((rw, rh, rpx)));
                        }
                    }
                    if let (Some(dir), Some((rw, rh, rpx))) = (a.get(2).filter(|d| *d != "-"), &best.2) {
                        let (sw, sh) = (640usize, 375usize);
                        let mut sheet = vec![0u8; sw * 2 * sh * 4];
                        for (side, (iw, ih, p)) in [(w, h, &px), (*rw, *rh, rpx)].into_iter().enumerate() {
                            let c = cells(iw as usize, ih as usize, p, sw, sh);
                            for (i, c) in c.iter().enumerate() {
                                let at = (i / sw * sw * 2 + i % sw + side * sw) * 4;
                                sheet[at..at + 4].copy_from_slice(&[c[0] as u8, c[1] as u8, c[2] as u8, 255]);
                            }
                        }
                        let _ = std::fs::create_dir_all(dir);
                        std::fs::write(Path::new(dir).join(format!("{id}.png")), encode_png(sw as u32 * 2, sh as u32, &sheet).unwrap()).unwrap();
                    }
                    results.lock().unwrap().push((best.0, best.1, id.clone()));
                }
            });
        }
    });
    let mut r = results.into_inner().unwrap();
    r.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (m, off, id) in &r {
        println!("{id} diff {m:.1} off {off:.0}%");
    }
    let good = |l: f32| r.iter().filter(|x| x.0 <= l).count();
    println!("{} scenes: {} within 2, {} within 4, {} within 8", r.len(), good(2.0), good(4.0), good(8.0));
}
