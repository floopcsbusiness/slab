//! `shift <ours> <reference> ids...`: best pixel offset between two pictures, per region, to find scale and position errors.
use engine::gfx::decode_image;
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    std::thread::scope(|s| for id in &a[2..] { let a = &a; s.spawn(move || {
        let g = |p: String| { let (w, h, px) = decode_image(&std::fs::read(p).unwrap()).unwrap(); (w as i32, h as i32, px.chunks(4).map(|p| (p[0] as i32 * 3 + p[1] as i32 * 6 + p[2] as i32) / 10).collect::<Vec<_>>()) };
        let (w, h, m) = g(format!("{}/{id}.png", a[0]));
        let (rw, rh, r) = g(format!("{}/{id}.a.png", a[1]));
        let mut line = format!("{id} {w}x{h} vs {rw}x{rh}:");
        for (name, x0, y0) in [("left", 30, 250), ("right", w - 330, 250), ("top", 500, 30), ("bottom", 500, h - 230), ("mid", 500, 280)] {
            let mut best = (i64::MAX, 0, 0);
            for dy in -24..=24i32 { for dx in -24..=24i32 {
                let mut e = 0i64;
                for y in (y0..y0 + 200).step_by(3) { for x in (x0..x0 + 300).step_by(3) {
                    let (rx, ry) = (x + dx, y + dy);
                    if rx >= 0 && ry >= 0 && rx < rw && ry < rh { e += (m[(y * w + x) as usize] - r[(ry * rw + rx) as usize]).abs() as i64 } else { e += 60 }
                } }
                if e < best.0 { best = (e, dx, dy) }
            } }
            line += &format!(" {name}({},{} err {:.1})", best.1, best.2, best.0 as f32 / 6700.0);
        }
        println!("{line}");
    }); });
}
