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
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::Storage::FileSystem::{
    FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE, FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification,
};
use windows::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForMultipleObjects, WaitForSingleObject};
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
    /// The folder in the user's folder of pictures it lies in, such as `Nature/Forest`. Empty for everything else.
    pub shelf: String,
    /// Tells whether a single picture is still the same: when it was changed, and its size.
    stamp: Option<(SystemTime, u64)>,
}

impl Entry {
    /// Whether it lies in this folder of pictures or further down.
    pub fn is_in(&self, shelf: &str) -> bool {
        self.shelf.strip_prefix(shelf).is_some_and(|r| r.is_empty() || r.starts_with('/'))
    }
}

/// Where wallpapers are looked for.
#[derive(Clone, Default)]
pub struct Places {
    pub steam: Option<PathBuf>,
    /// Further folders with wallpapers in them.
    pub more: Vec<PathBuf>,
    /// The folder with the user's pictures.
    pub pictures: PathBuf,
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
    places: Arc<Mutex<Places>>,
    again: Event,
}

#[derive(Clone, Copy)]
struct Event(HANDLE);
unsafe impl Send for Event {}

impl Library {
    pub fn new(ctx: &Context, places: Places) -> Self {
        let (tell, found) = channel();
        let places = Arc::new(Mutex::new(places));
        let again = Event(unsafe { CreateEventW(None, false, false, None) }.unwrap_or_default());
        let (p, ctx) = (places.clone(), ctx.clone());
        std::thread::spawn(move || work(&p, again, &tell, &ctx));
        Self { all: Vec::new(), bad: Vec::new(), sizes: HashMap::new(), ready: false, version: 0, gone: HashSet::new(), found, places, again }
    }

    /// Looks again, perhaps in other places.
    pub fn look(&self, places: Places) {
        if let Ok(mut p) = self.places.lock() {
            *p = places;
        }
        let _ = unsafe { SetEvent(self.again.0) };
    }

    /// Takes over what was found. Returns the pictures that are not what they were before.
    pub fn take(&mut self) -> Vec<PathBuf> {
        let mut changed = Vec::new();
        while let Ok(f) = self.found.try_recv() {
            self.version += 1;
            match f {
                Found::All(all, bad) => {
                    let old: HashMap<&str, _> = self.all.iter().map(|e| (e.key.as_str(), e.stamp)).collect();
                    changed.extend(all.iter().filter(|e| old.get(e.key.as_str()).is_some_and(|s| *s != e.stamp)).map(|e| e.p.dir.clone()));
                    self.gone.retain(|k| all.iter().any(|e| e.key == *k));
                    (self.all, self.bad, self.ready) = (all.into_iter().filter(|e| !self.gone.contains(&e.key)).map(Rc::new).collect(), bad, true);
                }
                Found::Sizes(s) => self.sizes = s,
            }
        }
        changed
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
    if let Some(m) = std::fs::metadata(dir).ok().filter(|m| m.is_file()) {
        return m.len();
    }
    let part = |e: std::fs::DirEntry| e.metadata().map_or(0, |m| if m.is_dir() { size(&e.path()) } else { m.len() });
    std::fs::read_dir(dir).into_iter().flatten().flatten().map(part).sum()
}

/// The folders between the folder of pictures and something in it.
fn shelf(root: &Path, p: &Path) -> String {
    let between = p.parent().and_then(|d| d.strip_prefix(root).ok()).unwrap_or(Path::new(""));
    between.iter().map(|c| c.to_string_lossy()).collect::<Vec<_>>().join("/")
}

/// How often to look whether a folder has come back.
const MISSING: u32 = 3000;

fn work(places: &Mutex<Places>, again: Event, tell: &Sender<Found>, ctx: &Context) {
    loop {
        let Ok(Places { steam, more, pictures }) = places.lock().map(|p| p.clone()) else { return };
        let library = steam.map(|s| steam::Library::locate(&s));
        let mut roots = library.as_ref().map(|l| l.wallpaper_roots()).unwrap_or_default();
        roots.extend(more);
        // Watching begins before reading, so that nothing is missed in between.
        let mut wait = vec![again.0];
        let changes = FILE_NOTIFY_CHANGE_DIR_NAME | FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_SIZE | FILE_NOTIFY_CHANGE_LAST_WRITE;
        let own = unsafe { FindFirstChangeNotificationW(&HSTRING::from(pictures.as_path()), true, changes) }.ok();
        wait.extend(own);
        wait.extend(roots.iter().filter_map(|r| unsafe { FindFirstChangeNotificationW(&HSTRING::from(r.as_path()), false, FILE_NOTIFY_CHANGE_DIR_NAME) }.ok()));
        wait.truncate(60);
        let updated = library.map(|l| l.updated()).unwrap_or_default();
        let (mut good, mut bad) = project::scan(&roots);
        // The folder of pictures may lie above or below one of the others.
        let known: HashSet<PathBuf> = good.iter().map(|p| p.dir.clone()).chain(bad.iter().map(|b| b.0.clone())).collect();
        let (more, worse) = project::scan_pictures(&pictures);
        good.extend(more.into_iter().filter(|p| !known.contains(&p.dir)));
        bad.extend(worse.into_iter().filter(|b| !known.contains(&b.0)));
        let entry = |p: Project| {
            let made = std::fs::metadata(&p.dir);
            let origin = if p.is_workshop() { Origin::Workshop } else if p.dir.parent().is_some_and(|d| d.ends_with("defaultprojects")) { Origin::Official } else { Origin::Own };
            let stamp = made.as_ref().ok().filter(|_| p.is_single()).and_then(|m| Some((m.modified().ok()?, m.len())));
            let created = seconds(made.and_then(|m| m.created()));
            let changed = || match stamp {
                // An old photo that has just been put here is new here.
                Some((t, _)) => seconds(Ok(t)).max(created),
                None => seconds(std::fs::metadata(p.dir.join("project.json")).and_then(|m| m.modified())),
            };
            Entry {
                key: crate::settings::key(&p.dir),
                origin,
                updated: updated.get(&p.id).copied().filter(|t| *t > 0).unwrap_or_else(changed),
                added: created,
                shelf: shelf(&pictures, &p.dir),
                stamp,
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
        let r = loop {
            let r = unsafe { WaitForMultipleObjects(&wait, false, if own.is_some() { INFINITE } else { MISSING }) };
            if r != WAIT_TIMEOUT || pictures.is_dir() {
                break r;
            }
        };
        if r != WAIT_OBJECT_0 && r != WAIT_TIMEOUT {
            // Several wallpapers often arrive together.
            std::thread::sleep(Duration::from_millis(1200));
            // Many or large files take a while. They show up in between, but not one by one.
            let until = Instant::now() + Duration::from_secs(5);
            while let Some(h) = own.filter(|_| Instant::now() < until) {
                let more = unsafe { FindNextChangeNotification(h).is_ok() && WaitForSingleObject(h, 0) == WAIT_OBJECT_0 };
                if !more && unsafe { WaitForSingleObject(h, 600) } != WAIT_OBJECT_0 {
                    break;
                }
                std::thread::sleep(Duration::from_millis(300));
            }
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
        let other = |j: &Job| !matches!(j, Job::Still(p) | Job::Film(p) if p == file);
        self.have.retain(|j, _| other(j));
        self.asked.retain(other);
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

pub fn load(job: &Job) -> Option<Frames> {
    let image = |(w, h, px): (u32, u32, Vec<u8>)| ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &px);
    let still = |b: &[u8]| {
        let p = engine::gfx::decode_photo(b, |[w, h]| LARGEST as f32 / w.max(h) as f32).ok()?;
        Some(vec![(image((p.w, p.h, p.rgba)), 0)])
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

    /// Pictures come, change and go while the window is open, also when their folder was not there at first.
    #[test]
    fn watches_the_pictures() {
        let root = std::env::temp_dir().join(format!("slab-watch-{}", std::process::id()));
        let mut l = Library::new(&Context::default(), Places { pictures: root.clone(), ..Default::default() });
        let mut until = |what: &str, good: &dyn Fn(&Library, &[PathBuf]) -> bool| {
            let (t, mut changed) = (Instant::now(), Vec::new());
            while { changed.extend(l.take()); !good(&l, &changed) } {
                assert!(t.elapsed() < Duration::from_secs(20), "{what}");
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        until("nothing yet", &|l, _| l.ready && l.all.is_empty());
        let (a, b) = (root.join("a.png"), root.join("Nature/Forest/b.jpg"));
        std::fs::create_dir_all(b.parent().unwrap()).unwrap();
        std::fs::write(&a, b"half").unwrap();
        std::fs::write(&b, b"x").unwrap();
        let find = |l: &Library, p: &Path| l.get(&crate::settings::key(p)).cloned();
        until("both there", &|l, _| find(l, &a).is_some_and(|e| e.shelf.is_empty()) && find(l, &b).is_some_and(|e| e.is_in("Nature") && e.is_in("Nature/Forest") && !e.is_in("Nat") && !e.is_in("Nature/Forest/b")));
        std::fs::write(&a, b"all of it").unwrap();
        until("changed", &|_, c| c == [a.clone()]);
        let c = root.join("c.png");
        std::fs::rename(&a, &c).unwrap();
        std::fs::remove_file(&b).unwrap();
        until("renamed and gone", &|l, _| l.all.len() == 1 && find(l, &c).is_some());
        std::fs::remove_dir_all(&root).unwrap();
        until("folder gone", &|l, _| l.all.is_empty());
    }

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
