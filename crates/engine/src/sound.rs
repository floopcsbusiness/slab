//! Plays the sounds of a scene. Songs are decoded a little ahead of time, straight from disk.
use crate::world::{Kind, World};
use formats::Result;
use formats::pkg::Stream;
use formats::source::Source;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use symphonia::core::codecs::audio::AudioDecoder;
use symphonia::core::errors::Error;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatReader, TrackType};
use symphonia::core::io::{MediaSource, MediaSourceStream};
use windows::Win32::Media::Audio::XAudio2::*;
use windows::Win32::Media::Audio::{AudioCategory_Media, WAVEFORMATEX};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::core::{HRESULT, PCWSTR, s, w};

/// Seconds of sound handed over at a time, and how many such pieces wait in line.
const PIECE: f32 = 0.2;
const AHEAD: usize = 4;

/// The way to the speakers. Windows moves it along when the default device changes.
pub struct Output {
    engine: IXAudio2,
    master: IXAudio2MasteringVoice,
}

impl Output {
    pub fn new() -> Result<Rc<Self>> {
        type Create = unsafe extern "system" fn(*mut Option<IXAudio2>, u32, u32) -> HRESULT;
        let e = |e: windows::core::Error| format!("cannot play sound: {}", e.message());
        unsafe {
            let dll = LoadLibraryExW(w!("xaudio2_9.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).map_err(e)?;
            let make = GetProcAddress(dll, s!("XAudio2Create")).ok_or("cannot play sound: XAudio2Create is missing")?;
            let make: Create = std::mem::transmute(make);
            let (mut engine, mut master) = (None, None);
            make(&mut engine, 0, XAUDIO2_DEFAULT_PROCESSOR).ok().map_err(e)?;
            let engine = engine.ok_or("cannot play sound")?;
            engine.CreateMasteringVoice(&mut master, XAUDIO2_DEFAULT_CHANNELS, XAUDIO2_DEFAULT_SAMPLERATE, 0, PCWSTR::null(), None, AudioCategory_Media).map_err(e)?;
            Ok(Rc::new(Self { engine, master: master.ok_or("cannot play sound")? }))
        }
    }

    /// A line for stereo sound.
    fn line(self: &Rc<Self>, rate: u32) -> Result<Line> {
        let f = WAVEFORMATEX { wFormatTag: 3, nChannels: 2, nSamplesPerSec: rate, nAvgBytesPerSec: rate * 8, nBlockAlign: 8, wBitsPerSample: 32, cbSize: 0 };
        let mut v = None;
        let made = unsafe { self.engine.CreateSourceVoice(&mut v, &f, 0, 2.0, None, None, None) };
        made.map_err(|e| format!("cannot play sound: {}", e.message()))?;
        Ok(Line { voice: v.ok_or("cannot play sound")?, waiting: VecDeque::new(), rate, _output: self.clone() })
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        unsafe {
            self.engine.StopEngine();
            self.master.DestroyVoice();
        }
    }
}

struct Line {
    voice: IXAudio2SourceVoice,
    /// What the system is still reading from; the oldest comes first.
    waiting: VecDeque<Vec<f32>>,
    rate: u32,
    /// Windows does not check whether a voice still has its engine, so the engine has to outlive it.
    _output: Rc<Output>,
}

impl Line {
    fn add(&mut self, piece: Vec<f32>) {
        let bytes = size_of_val(&piece[..]);
        let b = XAUDIO2_BUFFER { AudioBytes: bytes as u32, pAudioData: piece.as_ptr().cast(), ..Default::default() };
        // The samples stay alive in `waiting` until the system reports them as played.
        if bytes > 0 && unsafe { self.voice.SubmitSourceBuffer(&b, None) }.is_ok() {
            self.waiting.push_back(piece);
        }
    }

    /// Pieces not played yet.
    fn left(&mut self) -> usize {
        let mut s = XAUDIO2_VOICE_STATE::default();
        unsafe { self.voice.GetState(&mut s, XAUDIO2_VOICE_NOSAMPLESPLAYED) };
        while self.waiting.len() > s.BuffersQueued as usize {
            self.waiting.pop_front();
        }
        self.waiting.len()
    }

    fn run(&self, on: bool) {
        let _ = unsafe { if on { self.voice.Start(0, XAUDIO2_COMMIT_NOW) } else { self.voice.Stop(0, XAUDIO2_COMMIT_NOW) } };
    }
}

impl Drop for Line {
    fn drop(&mut self) {
        // This waits until the system no longer reads the samples.
        unsafe { self.voice.DestroyVoice() };
    }
}

struct Media(Stream);

impl std::io::Read for Media {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.0.read(buf)
    }
}

impl std::io::Seek for Media {
    fn seek(&mut self, to: std::io::SeekFrom) -> std::io::Result<u64> {
        self.0.seek(to)
    }
}

impl MediaSource for Media {
    fn is_seekable(&self) -> bool {
        true
    }
    fn byte_len(&self) -> Option<u64> {
        Some(self.0.len())
    }
}

struct Track {
    reader: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    id: u32,
    rate: u32,
    scratch: Vec<f32>,
}

impl Track {
    fn open(files: &Source, name: &str) -> Result<Self> {
        let e = |e: Error| format!("{name}: {e}");
        let s = files.stream(name).ok_or_else(|| format!("missing file {name}"))?;
        let mut hint = Hint::new();
        if let Some((_, ext)) = name.rsplit_once('.') {
            hint.with_extension(ext);
        }
        let s = MediaSourceStream::new(Box::new(Media(s)), Default::default());
        let reader = symphonia::default::get_probe().probe(&hint, s, Default::default(), Default::default()).map_err(e)?;
        let track = reader.default_track(TrackType::Audio).ok_or_else(|| format!("{name}: no sound in it"))?;
        let codec = track.codec_params.as_ref().and_then(|c| c.audio()).ok_or_else(|| format!("{name}: unknown format"))?;
        let decoder = symphonia::default::get_codecs().make_audio_decoder(codec, &Default::default()).map_err(e)?;
        let rate = codec.sample_rate.unwrap_or(44100).clamp(XAUDIO2_MIN_SAMPLE_RATE, XAUDIO2_MAX_SAMPLE_RATE);
        Ok(Self { id: track.id, reader, decoder, rate, scratch: Vec::new() })
    }

    /// The next piece in stereo. Shorter than usual at the end, then empty.
    fn piece(&mut self) -> Vec<f32> {
        let want = (self.rate as f32 * PIECE) as usize * 2;
        let mut out = Vec::with_capacity(want + 8192);
        let mut bad = 0;
        while out.len() < want && bad < 100 {
            let Ok(Some(packet)) = self.reader.next_packet() else { break };
            if packet.track_id != self.id {
                continue;
            }
            // Damaged packets are skipped, like other players do.
            let Ok(sound) = self.decoder.decode(&packet) else {
                bad += 1;
                continue;
            };
            let channels = sound.num_planes().max(1);
            self.scratch.resize(sound.samples_interleaved(), 0.0);
            sound.copy_to_slice_interleaved(&mut self.scratch);
            out.extend(self.scratch.chunks_exact(channels).flat_map(|f| [f[0], f[1.min(channels - 1)]]));
        }
        out
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Loop,
    Random,
    Single,
}

/// One sound layer.
struct Voice {
    generation: u32,
    names: Vec<String>,
    mode: Mode,
    pause: [f32; 2],
    line: Option<Line>,
    track: Option<Track>,
    /// The next file in the list, and the seconds to wait before it starts.
    next: usize,
    wait: f32,
    on: bool,
    done: bool,
    plays: u32,
    jumps: u32,
}

#[derive(Default)]
pub struct Sounds {
    voices: HashMap<usize, Voice>,
}

impl Sounds {
    /// Keeps all sounds going. Without an output everything stays silent but scripts still see it as playing.
    pub fn step(&mut self, world: &mut World, files: &Source, output: Option<&Rc<Output>>, volume: f32) {
        let dt = world.dt;
        let mut problems = Vec::new();
        self.voices.retain(|i, v| world.objects.get(*i).is_some_and(|o| o.alive && o.generation == v.generation));
        for (i, o) in world.objects.iter().enumerate().filter(|(_, o)| o.kind == Kind::Sound && o.alive) {
            let v = self.voices.entry(i).or_insert_with(|| Voice {
                generation: o.generation,
                names: o.json["sound"].as_array().into_iter().flatten().filter_map(|s| Some(s.as_str()?.to_owned())).collect(),
                mode: match o.json["playbackmode"].as_str() {
                    Some("single") => Mode::Single,
                    Some("random") => Mode::Random,
                    _ => Mode::Loop,
                },
                pause: [o.props.num("mintime", 0.0), o.props.num("maxtime", 0.0)],
                line: None,
                track: None,
                next: 0,
                wait: 0.0,
                on: false,
                done: false,
                plays: o.play.plays,
                jumps: o.play.jumps,
            });
            if v.jumps != o.play.jumps || v.done && v.plays != o.play.plays {
                // Stopped, or started again after the end.
                (v.line, v.track, v.next, v.wait, v.done, v.on) = (None, None, 0, 0.0, false, false);
            }
            (v.plays, v.jumps) = (o.play.plays, o.play.jumps);
            let gain = (o.props.num("volume", 1.0) * volume).clamp(0.0, 4.0);
            // Nobody hears a muted sound, so it waits instead of being decoded for nothing.
            let on = o.play.playing && !v.done && gain > 0.0 && output.is_some() && !v.names.is_empty();
            if on && let Err(e) = v.feed(files, output.unwrap(), dt) {
                problems.push(format!("{}: {e}", o.name));
                v.done = true;
            }
            if output.is_none() {
                // Continues with a new line once there is an output again.
                (v.line, v.on) = (None, false);
            }
            if let Some(l) = &v.line {
                if on {
                    let _ = unsafe { l.voice.SetVolume(gain, XAUDIO2_COMMIT_NOW) };
                }
                if on != v.on {
                    l.run(on);
                    v.on = on;
                }
            }
            if v.done && o.play.active.replace(false) {
                o.play.ends.set(o.play.ends.get() + 1);
            }
        }
        for p in problems {
            world.log(p);
        }
    }
}

impl Voice {
    fn feed(&mut self, files: &Source, output: &Rc<Output>, dt: f32) -> Result<()> {
        if self.wait > 0.0 {
            self.wait -= dt;
            return Ok(());
        }
        let mut fails = 0;
        loop {
            let left = self.line.as_mut().map_or(0, Line::left);
            if left >= AHEAD {
                return Ok(());
            }
            let Some(t) = &mut self.track else {
                match Track::open(files, &self.names[self.next % self.names.len()]) {
                    Ok(t) => {
                        // A line has one speed, and it can only change once everything before it was played.
                        if self.line.as_ref().is_some_and(|l| l.rate != t.rate) {
                            if left > 0 {
                                return Ok(());
                            }
                            self.line = None;
                        }
                        if self.line.is_none() {
                            self.line = Some(output.line(t.rate)?);
                            self.on = false;
                        }
                        self.track = Some(t);
                    }
                    Err(e) if fails + 1 >= self.names.len() => return Err(e),
                    Err(_) => {
                        fails += 1;
                        self.next += 1;
                    }
                }
                continue;
            };
            if self.line.is_none() {
                // The output went away while the wallpaper stood still; go on where the file was.
                self.line = Some(output.line(t.rate)?);
                self.on = false;
            }
            let piece = t.piece();
            if !piece.is_empty() {
                self.line.as_mut().unwrap().add(piece);
                continue;
            }
            // The file is through. What comes next must not cut off what is still being played.
            match self.mode {
                Mode::Loop => {
                    self.track = None;
                    self.next = (self.next + 1) % self.names.len();
                }
                _ if left > 0 => return Ok(()),
                Mode::Single => {
                    self.done = true;
                    return Ok(());
                }
                Mode::Random => {
                    self.track = None;
                    self.next = fastrand(self.names.len());
                    self.wait = self.pause[0] + (self.pause[1] - self.pause[0]).max(0.0) * fastrand(1000) as f32 / 1000.0;
                    return Ok(());
                }
            }
        }
    }
}

/// Random enough to pick a song.
fn fastrand(below: usize) -> usize {
    use std::hash::{BuildHasher, Hasher};
    std::collections::hash_map::RandomState::new().build_hasher().finish() as usize % below.max(1)
}

/// Plays stereo samples at 48 kHz and waits for the end. Only measurements need this.
pub fn play(out: &Rc<Output>, samples: Vec<f32>) -> Result<()> {
    let secs = samples.len() as f32 / 96000.0;
    let mut l = out.line(48000)?;
    l.add(samples);
    l.run(true);
    std::thread::sleep(std::time::Duration::from_secs_f32(secs + 0.05));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A second of 8 kHz mono sound that starts loud and ends quiet.
    fn wav() -> Vec<u8> {
        let data: Vec<u8> = (0..8000).flat_map(|i| (if i < 4000 { 16000i16 } else { 1000 }).to_le_bytes()).collect();
        let mut f = b"RIFF".to_vec();
        f.extend((36 + data.len() as u32).to_le_bytes());
        f.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
        f.extend(8000u32.to_le_bytes());
        f.extend(16000u32.to_le_bytes());
        f.extend(b"\x02\0\x10\0data");
        f.extend((data.len() as u32).to_le_bytes());
        f.extend(data);
        f
    }

    #[test]
    fn decodes_in_pieces_and_ends() {
        let dir = std::env::temp_dir().join(format!("slab-sound-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.wav"), wav()).unwrap();
        let files = Source::open(&dir, &[]).unwrap();
        let mut t = Track::open(&files, "a.wav").unwrap();
        assert_eq!(t.rate, 8000);
        let mut all = Vec::new();
        loop {
            let p = t.piece();
            if p.is_empty() {
                break;
            }
            assert!(p.len() >= 3200 || all.len() + p.len() == 16000);
            all.extend(p);
        }
        assert_eq!(all.len(), 16000, "one second in stereo");
        assert!((all[0] - 16000.0 / 32768.0).abs() < 1e-3 && all[0] == all[1] && all[15999] < 0.04);
        assert!(Track::open(&files, "missing.mp3").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
