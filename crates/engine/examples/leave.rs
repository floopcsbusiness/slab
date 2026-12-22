//! Pictures of every transition: leave <old.png> <new.png> <out.png> [kind...]
use engine::gfx::{Gpu, encode_png};
use engine::look::Look;
use engine::stage::{Stage, TRANSITIONS};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R8G8B8A8_UNORM;

fn main() -> formats::Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let gpu = Gpu::new()?;
    let stage = Stage::new(&gpu, engine::shader::Cache { dir: None })?;
    let t0 = std::time::Instant::now();
    stage.warm()?;
    println!("compiled in {:?}", t0.elapsed());
    let load = |p: &str| gpu.load_image(&std::fs::read(p).map_err(|e| e.to_string())?);
    let (old, new) = (load(&a[0])?, load(&a[1])?);
    let kinds: Vec<usize> = if a.len() > 3 { a[3..].iter().map(|k| k.parse().unwrap()).collect() } else { (0..TRANSITIONS.len()).collect() };
    let (w, h, steps) = (256u32, 144u32, 5usize);
    let columns = 2;
    let rows = kinds.len().div_ceil(columns);
    let (tw, th) = (w as usize * steps * columns, h as usize * rows);
    let mut sheet = vec![0u8; tw * th * 4];
    for (n, k) in kinds.iter().enumerate() {
        for s in 0..steps {
            let t = gpu.target(w, h, DXGI_FORMAT_R8G8B8A8_UNORM, false)?;
            stage.show(&t, &new.srv, [0.0, 0.0, w as f32, h as f32], &Look::default());
            stage.leave(&t, &old.srv, *k, [0.0, 0.2, 0.4, 0.7, 1.0][s], 0.37);
            let px = gpu.read(&t)?;
            let (x, y) = ((n % columns * steps + s) * w as usize, n / columns * h as usize);
            for r in 0..h as usize {
                let to = ((y + r) * tw + x) * 4;
                sheet[to..to + w as usize * 4].copy_from_slice(&px[r * w as usize * 4..(r + 1) * w as usize * 4]);
            }
        }
    }
    std::fs::write(&a[2], encode_png(tw as u32, th as u32, &sheet)?).map_err(|e| e.to_string())
}
