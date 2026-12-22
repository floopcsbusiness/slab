//! `diff <ours> <reference> <cell w>,<cell h> [out.png]`: per cell, how many pixels differ by more than 40 and by how much the lit area differs.
use engine::gfx::{decode_image, encode_png};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let load = |p: &str| decode_image(&std::fs::read(p).unwrap()).unwrap();
    let ((w, h, x), (_, _, y)) = (load(&a[0]), load(&a[1]));
    let (cw, ch) = a[2].split_once(',').map(|(a, b)| (a.parse::<u32>().unwrap(), b.parse::<u32>().unwrap())).unwrap();
    let d = |i: usize| (0..3).map(|c| x[i + c].abs_diff(y[i + c])).max().unwrap();
    let mut out = vec![];
    for cy in 0..h / ch {
        for cx in 0..w / cw {
            let ext = |p: &[u8]| {
                let mut b = [w, h, 0, 0];
                for q in 0..ch { for r in 0..cw { let i = (((cy * ch + q) * w + cx * cw + r) * 4) as usize; if p[i..i + 3].iter().any(|v| *v > 40) { b = [b[0].min(r), b[1].min(q), b[2].max(r), b[3].max(q)] } } }
                b
            };
            let n = (0..ch * cw).filter(|k| d((((cy * ch + k / cw) * w + cx * cw + k % cw) * 4) as usize) > 40).count();
            out.push(format!("{n:4}{}", if ext(&x) == ext(&y) { String::new() } else { format!(" {:?} vs {:?}", ext(&x), ext(&y)) }));
        }
        println!("{}", out.drain(..).collect::<Vec<_>>().join(" | "));
    }
    if let Some(o) = a.get(3) {
        let px: Vec<u8> = (0..(w * h) as usize).flat_map(|i| [d(i * 4), x[i * 4].max(x[i * 4 + 1]).max(x[i * 4 + 2]) / 3, y[i * 4].max(y[i * 4 + 1]).max(y[i * 4 + 2]) / 3, 255]).collect();
        std::fs::write(o, encode_png(w, h, &px).unwrap()).unwrap();
    }
}
