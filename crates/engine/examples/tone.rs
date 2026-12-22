//! `tone <hz>[+<hz>...]:<level>[/<right level>]:<secs>...`: plays plain tones without gaps, to measure how sound is shown.
fn main() {
    unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
    let out = engine::sound::Output::new().unwrap();
    let (mut all, mut n) = (Vec::new(), 0u64);
    for a in std::env::args().skip(1).flat_map(|a| a.split(' ').map(str::to_owned).collect::<Vec<_>>()) {
        let v: Vec<&str> = a.split(':').collect();
        // `c<n>[,<at>...]` is a one-sample click every n samples, repeated at the given places after it.
        let click: Option<Vec<u64>> = v[0].strip_prefix('c').map(|c| c.split(',').map(|v| v.parse().unwrap()).collect());
        let hz: Vec<f64> = v[0].split('+').filter_map(|h| h.parse().ok()).collect();
        let level: Vec<f64> = v[1].split('/').map(|h| h.parse().unwrap()).collect();
        for _ in 0..(v[2].parse::<f64>().unwrap() * 48000.0) as usize {
            let s: f64 = match &click {
                Some(c) => (n % c[0] == 0 || c[1..].contains(&(n % c[0]))) as u8 as f64,
                None => hz.iter().map(|h| (n as f64 * h / 48000.0 * std::f64::consts::TAU).sin()).sum(),
            };
            all.extend([(s * level[0]) as f32, (s * level[level.len() - 1]) as f32]);
            n += 1;
        }
    }
    engine::sound::play(&out, all).unwrap();
}
