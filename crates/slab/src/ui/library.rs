//! The wallpapers on this computer and their preview pictures. Everything is read in the background.
use super::web;
use super::kit::{EASE, appear};
use egui::{Color32, ColorImage, Context, Id, Painter, Rect, TextureHandle, TextureOptions, pos2, vec2};
use formats::project::{self, Project};
use formats::steam;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, UNIX_EPOCH};
use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
use windows::Win32::Storage::FileSystem::{FILE_NOTIFY_CHANGE_DIR_NAME, FindCloseChangeNotification, FindFirstChangeNotificationW};
use windows::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForMultipleObjects};
use windows::core::HSTRING;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Workshop,
    Own,
    Official,
}

pub struct Entry {
    /// Its folder, as the settings write it.
    pub key: String,
    pub p: Project,
    pub origin: Origin,
    /// Seconds since 1970.
    pub updated: i64,
    pub added: i64,
    /// Title, tags and number in small letters, to search in.
    pub words: String,
}

enum Found {
    All(Vec<Entry>, Vec<(PathBuf, String)>),
    Sizes(HashMap<String, u64>),
}

pub struct Library {
    pub all: Vec<Rc<Entry>>,
    pub bad: Vec<(PathBuf, String)>,
    pub sizes: HashMap<String, u64>,
    pub ready: bool,
    /// Counts up with every change.
    pub version: u64,
    /// Not shown any more, although Steam has not deleted their folders yet.
    gone: HashSet<String>,
    found: Receiver<Found>,
    /// Steam's folder and further folders to look in.
    places: Arc<Mutex<(Option<PathBuf>, Vec<PathBuf>)>>,
    again: Event,
}

#[derive(Clone, Copy)]
struct Event(HANDLE);
unsafe impl Send for Event {}

impl Library {
    pub fn new(ctx: &Context, steam: Option<PathBuf>, more: Vec<PathBuf>) -> Self {
        let (tell, found) = channel();
        let places = Arc::new(Mutex::new((steam, more)));
        let again = Event(unsafe { CreateEventW(None, false, false, None) }.unwrap_or_default());
        let (p, ctx) = (places.clone(), ctx.clone());
        std::thread::spawn(move || work(&p, again, &tell, &ctx));
        Self { all: Vec::new(), bad: Vec::new(), sizes: HashMap::new(), ready: false, version: 0, gone: HashSet::new(), found, places, again }
    }

    /// Looks again, perhaps in other places.
    pub fn look(&self, steam: Option<PathBuf>, more: Vec<PathBuf>) {
        if let Ok(mut p) = self.places.lock() {
            *p = (steam, more);
        }
        let _ = unsafe { SetEvent(self.again.0) };
    }

    pub fn take(&mut self) {
        while let Ok(f) = self.found.try_recv() {
            self.version += 1;
            match f {
                Found::All(all, bad) => {
                    self.gone.retain(|k| all.iter().any(|e| e.key == *k));
                    (self.all, self.bad, self.ready) = (all.into_iter().filter(|e| !self.gone.contains(&e.key)).map(Rc::new).collect(), bad, true);
                }
                Found::Sizes(s) => self.sizes = s,
            }
        }
    }

    pub fn get(&self, key: &str) -> Option<&Rc<Entry>> {
        self.all.iter().find(|e| e.key == key)
    }

    /// What was subscribed to under this number.
    pub fn from_workshop(&self, id: u64) -> Option<&Rc<Entry>> {
        self.all.iter().find(|e| e.origin == Origin::Workshop && e.p.id.parse() == Ok(id))
    }

    pub fn hide(&mut self, key: &str) {
        self.gone.insert(key.to_owned());
        self.all.retain(|e| e.key != key);
        self.version += 1;
    }

    pub fn show_again(&mut self) {
        self.gone.clear();
    }
}

fn seconds(t: std::io::Result<std::time::SystemTime>) -> i64 {
    t.ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64)
}

fn size(dir: &Path) -> u64 {
    let part = |e: std::fs::DirEntry| e.metadata().map_or(0, |m| if m.is_dir() { size(&e.path()) } else { m.len() });
    std::fs::read_dir(dir).into_iter().flatten().flatten().map(part).sum()
}

fn work(places: &Mutex<(Option<PathBuf>, Vec<PathBuf>)>, again: Event, tell: &Sender<Found>, ctx: &Context) {
    loop {
        let Ok((steam, more)) = places.lock().map(|p| p.clone()) else { return };
        let library = steam.map(|s| steam::Library::locate(&s));
        let mut roots = library.as_ref().map(|l| l.wallpaper_roots()).unwrap_or_default();
        roots.extend(more);
        // Watching begins before reading, so that nothing is missed in between.
        let mut wait = vec![again.0];
        wait.extend(roots.iter().filter_map(|r| unsafe { FindFirstChangeNotificationW(&HSTRING::from(r.as_path()), false, FILE_NOTIFY_CHANGE_DIR_NAME) }.ok()));
        wait.truncate(60);
        let updated = library.map(|l| l.updated()).unwrap_or_default();
        let (good, bad) = project::scan(&roots);
        let entry = |p: Project| {
            let made = std::fs::metadata(&p.dir);
            let origin = if p.is_workshop() { Origin::Workshop } else if p.dir.parent().is_some_and(|d| d.ends_with("defaultprojects")) { Origin::Official } else { Origin::Own };
            let changed = || seconds(std::fs::metadata(p.dir.join("project.json")).and_then(|m| m.modified()));
            Entry {
                key: crate::settings::key(&p.dir),
                origin,
                updated: updated.get(&p.id).copied().filter(|t| *t > 0).unwrap_or_else(changed),
                added: seconds(made.and_then(|m| m.created())),
                words: format!("{} {} {}", p.title, p.tags.join(" "), p.id).to_lowercase(),
                p,
            }
        };
        let all: Vec<Entry> = good.into_iter().map(entry).collect();
        let dirs: Vec<(String, PathBuf)> = all.iter().map(|e| (e.key.clone(), e.p.dir.clone())).collect();
        if tell.send(Found::All(all, bad)).is_err() {
            return;
        }
        ctx.request_repaint();
        let _ = tell.send(Found::Sizes(dirs.into_iter().map(|(k, d)| (k, size(&d))).collect()));
        ctx.request_repaint();
        let r = unsafe { WaitForMultipleObjects(&wait, false, INFINITE) };
        if r != WAIT_OBJECT_0 {
            // Several wallpapers often arrive together.
            std::thread::sleep(Duration::from_millis(1200));
        }
        wait[1..].iter().for_each(|h| _ = unsafe { FindCloseChangeNotification(*h) });
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Job {
    Still(PathBuf),
    /// Every picture of an animation.
    Film(PathBuf),
    /// A picture on the internet, and every picture of an animation there.
    Web(String),
    WebFilm(String),
}

impl Job {
    fn is_film(&self) -> bool {
        matches!(self, Self::Film(_) | Self::WebFilm(_))
    }
}

type Frames = Vec<(ColorImage, u32)>;
type Queue = Arc<(Mutex<Vec<Job>>, Condvar)>;

/// Preview pictures. The ones looked at last are kept.
pub struct Pictures {
    queue: Queue,
    done: Receiver<(Job, Option<Frames>)>,
    asked: HashSet<Job>,
    /// Frames with the seconds each stays, and when it was last used.
    have: HashMap<Job, (Vec<(TextureHandle, f32)>, u64)>,
    now: u64,
}

const KEEP: usize = 160;
const LARGEST: u32 = 288;

impl Pictures {
    pub fn new(ctx: &Context) -> Self {
        let (tell, done) = channel();
        let queue: Queue = Default::default();
        for _ in 0..6 {
            let (q, tell, ctx) = (queue.clone(), tell.clone(), ctx.clone());
            std::thread::spawn(move || {
                loop {
                    let Ok(mut jobs) = q.0.lock() else { return };
                    let job = loop {
                        // The newest first, because that is what is on the screen now.
                        match jobs.pop() {
                            Some(j) => break j,
                            None => match q.1.wait(jobs) {
                                Ok(j) => jobs = j,
                                Err(_) => return,
                            },
                        }
                    };
                    drop(jobs);
                    let frames = load(&job);
                    if tell.send((job, frames)).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                }
            });
        }
        Self { queue, done, asked: HashSet::new(), have: HashMap::new(), now: 0 }
    }

    pub fn take(&mut self, ctx: &Context) {
        self.now += 1;
        while let Ok((job, frames)) = self.done.try_recv() {
            self.asked.remove(&job);
            let up = |(i, ms): (ColorImage, u32)| (ctx.load_texture("picture", i, TextureOptions::LINEAR), ms as f32 / 1000.0);
            let made = frames.unwrap_or_default().into_iter().map(up).collect();
            self.have.insert(job, (made, self.now));
        }
        // Animations are large, so only those on the screen are kept. There can be two, under the pointer and in the details.
        let now = self.now;
        self.have.retain(|j, (_, t)| !j.is_film() || *t + 2 >= now);
        if self.have.len() > KEEP + 20 {
            let mut old: Vec<(u64, Job)> = self.have.iter().map(|(j, (_, t))| (*t, j.clone())).collect();
            old.sort_by_key(|o| o.0);
            // Never what was shown just now.
            old.iter().take(self.have.len() - KEEP).filter(|o| o.0 + 2 < self.now).for_each(|(_, j)| _ = self.have.remove(j));
        }
    }

    /// Reads a file again the next time, because it changed.
    pub fn forget(&mut self, file: &Path) {
        self.have.retain(|j, _| !matches!(j, Job::Still(p) | Job::Film(p) if p == file));
    }

    /// The picture, or `None` while it is loading. A picture that cannot be read has no frames.
    pub fn get(&mut self, job: Job) -> Option<&[(TextureHandle, f32)]> {
        let now = self.now;
        if !self.have.contains_key(&job) {
            if self.asked.insert(job.clone()) {
                if let Ok(mut q) = self.queue.0.lock() {
                    // What was scrolled past long ago is not needed any more.
                    if q.len() > 80 {
                        q.drain(..40).for_each(|j| _ = self.asked.remove(&j));
                    }
                    q.push(job);
                }
                self.queue.1.notify_one();
            }
            return None;
        }
        let h = self.have.get_mut(&job)?;
        h.1 = now;
        Some(&h.0)
    }
}

impl Pictures {
    /// Draws a picture so that it fills `rect`, or an animation of it once that is there.
    pub fn show(&mut self, ctx: &Context, paint: &Painter, id: Id, rect: Rect, still: Job, film: Option<Job>) {
        let tex = match film.and_then(|f| self.get(f)).filter(|f| f.len() > 1) {
            Some(f) => {
                let now = ctx.time();
                let start = ctx.data_mut(|d| *d.get_temp_mut_or(id.with("film"), now));
                let (i, left) = frame(f.iter().map(|f| f.1), now - start);
                // Nothing changes before the next frame is due.
                ctx.request_repaint_after(Duration::from_secs_f32(left.max(0.001)));
                Some(f[i].0.clone())
            }
            None => self.get(still).and_then(|f| f.first()).map(|f| f.0.clone()),
        };
        let Some(tex) = tex else { return };
        filled(paint, rect, &tex, appear(ctx, id.with("picture"), 0.0, 0.25, EASE));
    }
}

/// Draws a texture so that it fills `rect` without being stretched.
fn filled(p: &Painter, rect: Rect, tex: &TextureHandle, opacity: f32) {
    let s = tex.resolution_vec2();
    let k = (rect.width() / s.x).max(rect.height() / s.y);
    let part = vec2(rect.width() / k / s.x, rect.height() / k / s.y);
    let (part, color) = (Rect::from_center_size(pos2(0.5, 0.5), part), Color32::WHITE.gamma_multiply(opacity));
    let round = super::look::corner(rect);
    if round > 0.0 {
        // Frames around it are not put on whole pixels either while they grow.
        p.add(egui::epaint::RectShape::filled(rect, round, color).with_texture(tex.id(), part).with_round_to_pixels(false));
    } else {
        p.image(tex.id(), rect, part, color);
    }
}

fn load(job: &Job) -> Option<Frames> {
    let image = |(w, h, px): (u32, u32, Vec<u8>)| ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &px);
    let still = |b: &[u8]| {
        let (w, h, px) = engine::gfx::decode_image(b).ok()?;
        Some(vec![(image(engine::gfx::shrink(w, h, px, LARGEST)), 0)])
    };
    let film = |b: &[u8]| {
        let (w, h, frames) = engine::gfx::decode_gif(b, LARGEST, 120).ok()?;
        Some(frames.into_iter().map(|(px, ms)| (image((w, h, px)), ms)).collect())
    };
    match job {
        Job::Still(p) => still(&std::fs::read(p).ok()?),
        Job::Film(p) => film(&std::fs::read(p).ok()?),
        Job::Web(url) => still(&web::get(url, 8 << 20, web::first_picture).ok()?),
        Job::WebFilm(url) => {
            let b = web::get(url, 16 << 20, |_| None).ok()?;
            if b.starts_with(b"GIF8") { film(&b) } else { still(&b) }
        }
    }
}

/// Which frame of an animation is on after `t` seconds, and how many seconds it still stays. Gets how long each frame stays.
fn frame(all: impl Iterator<Item = f32> + Clone, t: f64) -> (usize, f32) {
    let whole: f32 = all.clone().sum();
    if whole <= 0.0 {
        return (0, 1.0);
    }
    let mut left = (t % whole as f64) as f32;
    for (i, f) in all.enumerate() {
        if left < f {
            return (i, f - left);
        }
        left -= f;
    }
    (0, 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames() {
        let all = [0.1, 0.25, 0.1].into_iter();
        for (t, want, stays) in [(0.0, 0, 0.1), (0.05, 0, 0.05), (0.2, 1, 0.15), (0.4, 2, 0.05), (0.5, 0, 0.05), (45.2, 1, 0.15)] {
            let (i, left) = frame(all.clone(), t);
            assert!(i == want && (left - stays).abs() < 1e-3, "{t}: {i} {left}");
        }
        assert_eq!(frame([0.0, 0.0].into_iter(), 3.0), (0, 1.0));
    }

    /// The film in the details and the one under the pointer must not push each other out.
    #[test]
    fn two_films() {
        let mut p = Pictures::new(&Context::default());
        let film = |n: &str| Job::Film(n.into());
        for n in ["a", "b", "c"] {
            p.have.insert(film(n), (Vec::new(), p.now));
        }
        for _ in 0..5 {
            p.take(&Context::default());
            assert!(p.get(film("a")).is_some() && p.get(film("b")).is_some());
        }
        assert!(!p.have.contains_key(&film("c")));
    }
}
