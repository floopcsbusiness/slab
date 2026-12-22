//! `crop <out.png> <zoom> <x,y,w,h> <in.png>...`: cuts the same part out of pictures and stacks them, enlarged.
use engine::gfx::{decode_image, encode_png};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let z: u32 = a[1].parse().unwrap();
    let r: Vec<u32> = a[2].split(',').map(|n| n.parse().unwrap()).collect();
    let mut out = Vec::new();
    for f in &a[3..] {
        let (w, h, px) = decode_image(&std::fs::read(f).unwrap()).unwrap();
        for y in 0..r[3] * z {
            for x in 0..r[2] * z {
                let i = (((r[1] + y / z).min(h - 1) * w + (r[0] + x / z).min(w - 1)) * 4) as usize;
                out.extend([px[i], px[i + 1], px[i + 2], 255]);
            }
        }
        out.extend(std::iter::repeat_n([255u8, 0, 255, 255], (r[2] * z * 2) as usize).flatten());
    }
    std::fs::write(&a[0], encode_png(r[2] * z, (r[3] * z + 2) * (a.len() as u32 - 3), &out).unwrap()).unwrap();
}
