//! `contact <ours> <reference> <out.png> ids...`: pairs (ours left, reference right), two pairs per row, in the order given.
use engine::gfx::{decode_image, encode_png};
fn small(path: &str, w: usize, h: usize) -> Option<Vec<[u8; 3]>> {
    let (iw, ih, px) = decode_image(&std::fs::read(path).ok()?).ok()?;
    let (iw, ih) = (iw as usize, ih as usize);
    Some((0..w * h).map(|i| {
        let (x0, x1) = (i % w * iw / w, (i % w + 1) * iw / w);
        let (y0, y1) = (i / w * ih / h, (i / w + 1) * ih / h);
        let mut c = [0u32; 3];
        for y in y0..y1 { for x in x0..x1 { for k in 0..3 { c[k] += px[(y * iw + x) * 4 + k] as u32; } } }
        c.map(|v| (v / ((x1 - x0) * (y1 - y0)).max(1) as u32) as u8)
    }).collect())
}
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (w, h) = (480usize, 281usize);
    let ids = &a[3..];
    let rows = ids.len().div_ceil(2);
    let sw = w * 4 + 8;
    let mut out = vec![255u8; sw * rows * (h + 6) * 4];
    std::thread::scope(|s| {
        let done: Vec<_> = ids.iter().map(|id| { let a = &a; s.spawn(move || [small(&format!("{}/{id}.png", a[0]), w, h), small(&format!("{}/{id}.a.png", a[1]), w, h)]) }).collect();
        for (i, d) in done.into_iter().enumerate() {
            for (side, p) in d.join().unwrap().into_iter().enumerate() {
                let Some(p) = p else { continue };
                let (x0, y0) = (i % 2 * (w * 2 + 8) + side * w, i / 2 * (h + 6));
                for (n, c) in p.iter().enumerate() {
                    let at = ((y0 + n / w) * sw + x0 + n % w) * 4;
                    out[at..at + 3].copy_from_slice(c);
                }
            }
        }
    });
    std::fs::write(&a[2], encode_png(sw as u32, (rows * (h + 6)) as u32, &out).unwrap()).unwrap();
}
