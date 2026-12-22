//! `probe <png> x,y ...` prints pixels; `probe <png> box` prints the bounding box, size and centre of everything brighter than 40.
use engine::gfx::decode_image;
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (w, h, px) = decode_image(&std::fs::read(&a[0]).unwrap()).unwrap();
    let at = |x: u32, y: u32| { let i = ((y.min(h - 1) * w + x.min(w - 1)) * 4) as usize; [px[i], px[i + 1], px[i + 2]] };
    let mut out = String::new();
    for p in &a[1..] {
        if p == "box" {
            let (mut x0, mut y0, mut x1, mut y1, mut sx, mut sy, mut n) = (w, h, 0, 0, 0u64, 0u64, 0u64);
            for y in 0..h { for x in 0..w { if at(x, y).iter().any(|c| *c > 40) { x0 = x0.min(x); y0 = y0.min(y); x1 = x1.max(x); y1 = y1.max(y); sx += x as u64; sy += y as u64; n += 1; } } }
            if n == 0 { out += "empty "; continue }
            out += &format!("x {x0}..{x1} y {y0}..{y1} ({}x{}) mean {:.1},{:.1} n {n} ", x1 + 1 - x0, y1 + 1 - y0, sx as f64 / n as f64 + 0.5, sy as f64 / n as f64 + 0.5);
        } else if let Some((cw, ch)) = p.strip_prefix("grid:").and_then(|r| r.split_once(',')) {
            // One line per cell: weighted centre inside the cell, extent, brightest colour, lit pixels.
            let (cw, ch): (u32, u32) = (cw.parse().unwrap(), ch.parse().unwrap());
            for cy in 0..h / ch { for cx in 0..w / cw {
                let (mut sx, mut sy, mut n, mut x0, mut x1, mut y0, mut y1, mut c, mut lit) = (0.0, 0.0, 0.0, cw, 0, ch, 0, [0u8; 3], 0);
                for y in 0..ch { for x in 0..cw { let q = at(cx * cw + x, cy * ch + y); let v = *q.iter().max().unwrap(); if v > 8 { let f = v as f64; sx += (x as f64 + 0.5) * f; sy += (y as f64 + 0.5) * f; n += f; lit += 1; x0 = x0.min(x); x1 = x1.max(x); y0 = y0.min(y); y1 = y1.max(y); if v > *c.iter().max().unwrap() { c = q } } } }
                println!("{}", if lit == 0 { "-".into() } else { format!("{:.1} {:.1} {}x{} {},{},{} {lit}", sx / n, sy / n, x1 + 1 - x0, y1 + 1 - y0, c[0], c[1], c[2]) });
            } }
        } else if let Some(r) = p.strip_prefix("runs:") {
            // Runs of columns with ink in the red channel inside x0,y0,x1,y1, with soft edges as fractions.
            let v: Vec<u32> = r.split(',').map(|n| n.parse().unwrap()).collect();
            let (mut on, mut start) = (false, 0.0);
            for x in v[0]..=v[2] {
                let m = (v[1]..v[3]).map(|y| at(x, y)[0]).max().unwrap() as f32 / 255.0;
                let lit = m > 0.06 && x < v[2];
                if lit && !on { start = x as f32 + 1.0 - m; on = true }
                if !lit && on { let e = (v[1]..v[3]).map(|y| at(x - 1, y)[0]).max().unwrap() as f32 / 255.0; out += &format!("{:.2}-{:.2} ", start - v[0] as f32, x as f32 - 1.0 + e - v[0] as f32); on = false }
            }
        } else if p == "colors" {
            // Centre of every distinct solid colour whose channels are all multiples of 51.
            let mut m: std::collections::BTreeMap<[u8; 3], (f64, f64, f64)> = Default::default();
            for y in 0..h { for x in 0..w { let c = at(x, y).map(|v| v as f32 / 49.8); if c.iter().any(|v| *v > 0.5) && c.iter().all(|v| (v - v.round()).abs() < 0.06) { let c = c.map(|v| v.round() as u8 * 51); let e = m.entry(c).or_default(); e.0 += x as f64 + 0.5; e.1 += y as f64 + 0.5; e.2 += 1.0 } } }
            for (c, (x, y, n)) in m { println!("{} {:.2} {:.2} {n}", (c[0] / 51) as u32 * 36 + (c[1] / 51) as u32 * 6 + (c[2] / 51) as u32, x / n, y / n) }
        } else if let Some((cx, cy)) = p.strip_prefix("cloud:").and_then(|r| r.split_once(',')) {
            // Spread of lit pixels around a point.
            let (cx, cy): (f64, f64) = (cx.parse().unwrap(), cy.parse().unwrap());
            let mut v: Vec<(f64, f64, f64)> = Vec::new();
            for y in 0..h { for x in 0..w { if at(x, y).iter().any(|c| *c > 40) { let (a, b) = (x as f64 + 0.5 - cx, cy - y as f64 - 0.5); v.push((a.hypot(b), a, b)) } } }
            if v.is_empty() { out += "empty"; continue }
            v.sort_by(|a, b| a.0.total_cmp(&b.0));
            let n = v.len() as f64;
            let mean = |f: &dyn Fn(&(f64, f64, f64)) -> f64| v.iter().map(f).sum::<f64>() / n;
            let (mx, my) = (mean(&|q| q.1), mean(&|q| q.2));
            let (sx, sy) = (mean(&|q| (q.1 - mx).powi(2)).sqrt(), mean(&|q| (q.2 - my).powi(2)).sqrt());
            let q = |f: f64| v[(f * (n - 1.0)) as usize].0;
            let ext = |f: &dyn Fn(&(f64, f64, f64)) -> f64| (v.iter().map(f).fold(f64::MAX, f64::min), v.iter().map(f).fold(f64::MIN, f64::max));
            let (ex, ey) = (ext(&|q| q.1), ext(&|q| q.2));
            out += &format!("n {:5} mean {mx:6.1},{my:6.1} sd {sx:5.1},{sy:5.1} r10/50/90/max {:.0}/{:.0}/{:.0}/{:.0} x {:.0}..{:.0} y {:.0}..{:.0}", v.len(), q(0.1), q(0.5), q(0.9), q(1.0), ex.0, ex.1, ey.0, ey.1);
        } else if let Some((y0, y1)) = p.strip_prefix("r:").and_then(|r| r.split_once('-')) {
            // Mean and extent along x of a band of rows, weighted by brightness.
            let (mut s, mut n, mut lo, mut hi, mut top) = (0.0, 0.0, w, 0, 0);
            for y in y0.parse::<u32>().unwrap()..y1.parse().unwrap() { for x in 0..w { let v = *at(x, y).iter().max().unwrap(); if v > 8 { s += (x as f64 + 0.5) * v as f64; n += v as f64; lo = lo.min(x); hi = hi.max(x); top = top.max(v) } } }
            out += &if n > 0.0 { format!("[{:.1} {lo}..{hi} max {top}] ", s / n) } else { "[-] ".into() };
        } else {
            let (x, y) = p.split_once(',').unwrap();
            let c = at(x.parse().unwrap(), y.parse().unwrap());
            out += &if c[0] == c[1] && c[1] == c[2] { format!("{} ", c[0]) } else { format!("{:?} ", c) };
        }
    }
    println!("{out}");
}
