//! Time per frame on the processor and on the graphics card, and private memory (now, highest while loading): bench <width> <height> <frames> <id or folder>...
use engine::gfx::Gpu;
use engine::pass::Spectrum;
use engine::scene::{Options, Scene};
use formats::project::Project;
use std::time::Instant;
use windows::Win32::Foundation::FILETIME;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::Threading::{GetCurrentProcess, GetCurrentThread, GetProcessTimes, GetThreadTimes};

fn cpu(process: bool) -> f64 {
    let mut t = [FILETIME::default(); 4];
    let [a, b, c, d] = &mut t;
    unsafe { _ = if process { GetProcessTimes(GetCurrentProcess(), a, b, c, d) } else { GetThreadTimes(GetCurrentThread(), a, b, c, d) } };
    let ms = |f: FILETIME| ((f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64) as f64 / 10_000.0;
    ms(t[2]) + ms(t[3])
}

/// Private memory in MB: now and the highest so far.
fn memory() -> [usize; 2] {
    let mut m = PROCESS_MEMORY_COUNTERS::default();
    unsafe { _ = GetProcessMemoryInfo(GetCurrentProcess(), &mut m, size_of_val(&m) as u32) };
    [m.PagefileUsage, m.PeakPagefileUsage].map(|b| b >> 20)
}

fn query(gpu: &Gpu, kind: D3D11_QUERY) -> ID3D11Query {
    let mut q = None;
    unsafe { gpu.dev.CreateQuery(&D3D11_QUERY_DESC { Query: kind, MiscFlags: 0 }, Some(&mut q)) }.unwrap();
    q.unwrap()
}

fn main() -> formats::Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (w, h, n): (u32, u32, u32) = (a[0].parse().unwrap(), a[1].parse().unwrap(), a[2].parse().unwrap());
    let steam = std::path::Path::new("C:/Program Files (x86)/Steam");
    let assets = formats::steam::Library::locate(steam).assets().ok_or("no assets")?;
    for id in &a[3..] {
        let dir = std::path::PathBuf::from(id);
        let dir = if dir.is_dir() { dir } else { steam.join("steamapps/workshop/content/431960").join(id) };
        let gpu = Gpu::new()?;
        let cache = std::env::temp_dir().join("slab-test/shaders");
        let mut s = Scene::load(&gpu, &Project::load(&dir)?, &assets, Options { size: [w, h], cache: Some(cache), ..Default::default() })?;
        for _ in 0..60 {
            s.step(1.0 / 30.0, Default::default(), Spectrum::default());
            s.draw()?;
        }
        let (dis, t0, t1) = (query(&gpu, D3D11_QUERY_TIMESTAMP_DISJOINT), query(&gpu, D3D11_QUERY_TIMESTAMP), query(&gpu, D3D11_QUERY_TIMESTAMP));
        let get = |q: &ID3D11Query, p: *mut std::ffi::c_void, size| unsafe {
            use windows::core::Interface;
            while (gpu.ctx.vtable().GetData)(gpu.ctx.as_raw(), q.as_raw(), p, size, 0) != windows::Win32::Foundation::S_OK {
                std::thread::sleep(std::time::Duration::from_micros(200));
            }
        };
        let (c0, p0) = (cpu(false), cpu(true));
        let (mut step, mut draw, mut on_gpu, mut changed) = (0.0, 0.0, 0.0, 0);
        for _ in 0..n {
            unsafe {
                gpu.ctx.Begin(&dis);
                gpu.ctx.End(&t0);
            }
            let t = Instant::now();
            s.step(1.0 / 30.0, Default::default(), Spectrum::default());
            step += t.elapsed().as_secs_f64() * 1e3;
            let t = Instant::now();
            s.draw()?;
            unsafe { gpu.ctx.Flush() };
            draw += t.elapsed().as_secs_f64() * 1e3;
            changed += s.renderer.changed as u32;
            let (mut d, mut x, mut y) = (D3D11_QUERY_DATA_TIMESTAMP_DISJOINT::default(), 0u64, 0u64);
            unsafe {
                gpu.ctx.End(&t1);
                gpu.ctx.End(&dis);
                get(&dis, (&raw mut d).cast(), 16);
                get(&t0, (&raw mut x).cast(), 8);
                get(&t1, (&raw mut y).cast(), 8);
            }
            on_gpu += (y - x) as f64 / d.Frequency as f64 * 1e3;
        }
        let f = n as f64;
        println!(
            "{id:>12}  step {:.3} ms  draw {:.3} ms  thread {:.2} ms  process {:.2} ms  gpu {:.2} ms  changed {changed}/{n}  layers {}  memory {:?} MB",
            step / f,
            draw / f,
            (cpu(false) - c0) / f,
            (cpu(true) - p0) / f,
            on_gpu / f,
            s.world.borrow().order.len(),
            memory()
        );
    }
    Ok(())
}
