//! Listens to what the computer plays and splits it into frequency bands.
use crate::pass::Spectrum;
use std::f32::consts::PI;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};

/// Odd on purpose: at this rate each analysis step covers the same frequencies as in the original.
const RATE: u32 = 47040;
/// Length of the frequency analysis, and how many samples of it are sound; the rest stays empty.
const SIZE: usize = 2048;
const HEARD: usize = 1365;
/// Bands that share one volume control.
const GROUP: usize = 8;
/// Assumed loudness after a silence, loudness lost per second, and what still counts as sound.
const START: f32 = 0.2;
const FALL: f32 = 0.1;
const FLOOR: f32 = 0.0002;

struct Ear {
    client: IAudioClient,
    reader: IAudioCaptureClient,
    device: String,
}

fn default_device() -> windows::core::Result<(IMMDevice, String)> {
    unsafe {
        let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let d = all.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let id = d.GetId()?;
        let name = id.to_string().unwrap_or_default();
        CoTaskMemFree(Some(id.0.cast()));
        Ok((d, name))
    }
}

impl Ear {
    fn open() -> windows::core::Result<Self> {
        unsafe {
            let (d, device) = default_device()?;
            let client: IAudioClient = d.Activate(CLSCTX_ALL, None)?;
            let f = WAVEFORMATEX { wFormatTag: 3, nChannels: 2, nSamplesPerSec: RATE, nAvgBytesPerSec: RATE * 8, nBlockAlign: 8, wBitsPerSample: 32, cbSize: 0 };
            let flags = AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
            client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 2_000_000, 0, &f, None)?;
            let reader = client.GetService()?;
            client.Start()?;
            Ok(Self { client, reader, device })
        }
    }

    /// Hands over everything heard since the last call.
    fn read(&self, each: &mut dyn FnMut([f32; 2])) -> windows::core::Result<()> {
        unsafe {
            while self.reader.GetNextPacketSize()? > 0 {
                let (mut data, mut n, mut flags) = (std::ptr::null_mut(), 0, 0);
                self.reader.GetBuffer(&mut data, &mut n, &mut flags, None, None)?;
                let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null();
                for i in 0..n as usize {
                    each(if silent { [0.0; 2] } else { data.cast::<[f32; 2]>().add(i).read_unaligned() });
                }
                self.reader.ReleaseBuffer(n)?;
            }
        }
        Ok(())
    }
}

impl Drop for Ear {
    fn drop(&mut self) {
        let _ = unsafe { self.client.Stop() };
    }
}

pub struct Capture {
    ear: Option<Ear>,
    /// Seconds until the device is looked at again.
    check: f32,
    ring: Vec<[f32; 2]>,
    at: usize,
    /// Seconds since anything was heard.
    quiet: f32,
    /// How loud each group of bands was lately, and what its levels are divided by, which follows a little later.
    peaks: [f32; 64 / GROUP],
    gains: [f32; 64 / GROUP],
    pub error: Option<String>,
}

impl Default for Capture {
    fn default() -> Self {
        Self { ear: None, check: 0.0, ring: vec![[0.0; 2]; HEARD], at: 0, quiet: f32::MAX, peaks: [0.0; 8], gains: [0.0; 8], error: None }
    }
}

impl Capture {
    /// Reads new sound and returns how loud each frequency band is, adjusted to the overall volume. Call this once per frame.
    pub fn hear(&mut self, dt: f32) -> Spectrum {
        self.listen(dt);
        // The system sends nothing at all while nothing plays.
        let levels = (self.quiet < 0.05).then(|| self.bands());
        self.adjust(levels, dt)
    }

    fn listen(&mut self, dt: f32) {
        self.check -= dt;
        if self.check <= 0.0 {
            // Follows the user to another device, and comes back when one was unplugged.
            self.check = 2.0;
            let same = default_device().is_ok_and(|(_, id)| self.ear.as_ref().is_some_and(|e| e.device == id));
            if !same {
                self.ear = Ear::open().map_err(|e| self.error = Some(e.message())).ok();
            }
        }
        self.quiet += dt;
        let (ring, at, quiet) = (&mut self.ring, &mut self.at, &mut self.quiet);
        let read = self.ear.as_ref().map(|e| {
            e.read(&mut |s| {
                // Anything a 16 bit recording could not hold is silence.
                if s[0].abs().max(s[1].abs()) > 0.5 / 32768.0 {
                    *quiet = 0.0;
                }
                ring[*at] = s;
                *at = (*at + 1) % HEARD;
            })
        });
        if let Some(Err(_)) = read {
            (self.ear, self.check) = (None, 0.5);
        }
    }

    /// The strongest frequency of each band, left and right.
    fn bands(&self) -> [[f32; 64]; 2] {
        // Both sides go through one transform, as the real and the imaginary part.
        let (mut re, mut im) = (vec![0.0; SIZE], vec![0.0; SIZE]);
        for i in 0..HEARD {
            [re[i], im[i]] = self.ring[(self.at + i) % HEARD];
        }
        fft(&mut re, &mut im);
        let mut out = [[0.0f32; 64]; 2];
        let mut j = 0;
        for band in 0..64 {
            // Low bands are one step wide, high ones many.
            let end = ((636.0 * ((band + 1) as f32 / 64.0).powf(3.98) + 0.5) as usize).max(j + 1);
            for j in j..end {
                let (k, m) = (j + 1, SIZE - j - 1);
                let weight = 18.1 * (0.00064 + 0.32175 * (PI * j as f32 / 1280.0).sin().powi(2)).sqrt() / HEARD as f32;
                let (l, r) = ([re[k] + re[m], im[k] - im[m]], [im[k] + im[m], re[m] - re[k]]);
                out[0][band] = out[0][band].max(l[0].hypot(l[1]) * weight);
                out[1][band] = out[1][band].max(r[0].hypot(r[1]) * weight);
            }
            j = end;
        }
        out
    }

    /// Divides by how loud it was lately, so quiet music moves a wallpaper as much as loud music does.
    fn adjust(&mut self, levels: Option<[[f32; 64]; 2]>, dt: f32) -> Spectrum {
        let mut s = Spectrum::default();
        let Some(levels) = levels else {
            self.peaks = self.peaks.map(|p| (p - FALL * dt).max(0.0));
            self.gains = [0.0; 8];
            return s;
        };
        for (g, p) in self.peaks.iter_mut().enumerate() {
            let now = levels.iter().flat_map(|l| &l[g * GROUP..][..GROUP]).fold(FLOOR, |a, b| a.max(*b));
            *p = (if *p > 0.0 { *p - FALL * dt } else { START }).max(now);
        }
        let top = self.peaks.iter().fold(0.0f32, |a, b| a.max(*b));
        for (gain, p) in self.gains.iter_mut().zip(&self.peaks) {
            *gain += (p.max(top / 3.0) - *gain) * (20.0 * dt).min(1.0);
        }
        for side in 0..2 {
            for b in 0..64 {
                let v = (levels[side][b] / self.gains[b / GROUP]).min(1.5);
                s.b64[side][b] = v;
                s.b32[side][b / 2] = s.b32[side][b / 2].max(v);
                s.b16[side][b / 4] = s.b16[side][b / 4].max(v);
            }
        }
        s
    }
}

/// Splits sound into its frequencies, in place. The length has to be a power of two.
fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let bits = n.trailing_zeros();
    for i in 0..n {
        let j = i.reverse_bits() >> (usize::BITS - bits);
        if j > i {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let (step, half) = (-2.0 * PI / len as f32, len / 2);
        for k in 0..half {
            let (s, c) = (step * k as f32).sin_cos();
            for a in (k..n).step_by(len) {
                let b = a + half;
                let (x, y) = (re[b] * c - im[b] * s, re[b] * s + im[b] * c);
                (re[b], im[b]) = (re[a] - x, im[a] - y);
                (re[a], im[a]) = (re[a] + x, im[a] + y);
            }
        }
        len *= 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Plays a tone into the ears, louder on the left.
    fn tone(hz: f32, level: f32) -> Capture {
        let mut c = Capture::default();
        for (i, s) in c.ring.iter_mut().enumerate() {
            let v = (i as f32 * hz / RATE as f32 * 2.0 * PI).sin() * level;
            *s = [v, v / 4.0];
        }
        c
    }

    #[test]
    fn a_tone_lands_in_its_band() {
        for (hz, band) in [(47.0, 1), (235.0, 9), (1000.0, 32), (4711.0, 48), (12000.0, 60)] {
            let l = tone(hz, 0.5).bands();
            let best = (0..64).max_by(|a, b| l[0][*a].total_cmp(&l[0][*b])).unwrap();
            assert_eq!(best, band, "{hz} Hz");
            assert!((l[0][band] / l[1][band] - 4.0).abs() < 0.01);
        }
        assert!((tone(1000.0, 0.5).bands()[0][32] - 0.5).abs() < 0.08);
    }

    #[test]
    fn volume_is_evened_out() {
        let mut c = tone(1000.0, 0.02);
        let l = c.bands();
        let first = c.adjust(Some(l), 1.0 / 30.0).b64[0][32];
        assert!(first > 0.1 && first < 0.2, "{first}");
        let s = (0..90).map(|_| c.adjust(Some(l), 1.0 / 30.0)).last().unwrap();
        // The original shows 1, 0.41 and 0.14 for this tone.
        assert!((s.b64[0][32] - 1.0).abs() < 0.01 && (s.b64[1][32] - 0.25).abs() < 0.01);
        assert!((s.b64[0][31] - 0.41).abs() < 0.1 && (s.b64[0][33] - 0.14).abs() < 0.03, "{} {}", s.b64[0][31], s.b64[0][33]);
        assert_eq!((s.b32[0][16], s.b16[0][8]), (s.b64[0][32], s.b64[0][32]));
        assert_eq!(c.adjust(None, 0.1).b64[0][32], 0.0);
    }
}
