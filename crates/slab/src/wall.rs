//! One playing wallpaper. Each runs in a thread of its own, so a slow or broken one never holds up the rest.
use engine::capture::Capture;
use engine::gfx::{Gpu, Target};
use engine::look::Look;
use engine::pass::Spectrum;
use engine::scene::{Options, Scene};
use engine::shader::Cache;
use engine::stage::Stage;
use engine::video::{From, Video};
use engine::web::Web;
use engine::window::{Place, Surface, Window, pump};
use engine::world::{Input, Storage};
use formats::Result;
use formats::json::{self, Map, Value};
use formats::project::{Kind, Project};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HANDLE, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct3D11::ID3D11ShaderResourceView;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
use windows::Win32::UI::WindowsAndMessaging::*;

/// A rectangle on some screen, and the part of the picture it shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    /// Left, top, width, height on the desktop.
    pub rect: [i32; 4],
    /// Where `rect` lies on the canvas the wallpaper is placed on.
    pub origin: [i32; 2],
    pub canvas: [u32; 2],
}

impl Spot {
    pub fn whole(rect: [i32; 4]) -> Self {
        Self { rect, origin: [0, 0], canvas: [rect[2].max(1) as u32, rect[3].max(1) as u32] }
    }
}

/// Everything needed to start a wallpaper.
#[derive(Clone)]
pub struct Setup {
    pub id: u64,
    pub project: Project,
    /// The original's shared files.
    pub assets: PathBuf,
    pub place: Place,
    pub spots: Vec<Spot>,
    /// Changed properties, including those every wallpaper has.
    pub user: Map<String, Value>,
    pub fps: f32,
    /// 0..1 for all sound together with the user's own volume for this wallpaper.
    pub volume: f32,
    pub media: bool,
    pub screensaver: bool,
    /// Where a video starts, in seconds.
    pub from: f64,
    /// Folder for things that can be made again.
    pub cache: PathBuf,
    /// Folder for what scripts remember.
    pub storage: PathBuf,
}

// Windows of other programs may be used from any thread.
unsafe impl Send for Setup {}

pub struct Picture {
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
}

impl Picture {
    /// Cuts out what one screen shows of a picture that spans several.
    fn part(self, [x, y]: [u32; 2], [w, h]: [u32; 2]) -> Self {
        if (x, y, w, h) == (0, 0, self.w, self.h) || x + w > self.w || y + h > self.h {
            return self;
        }
        let row = |r: u32| ((r * self.w + x) * 4) as usize;
        let rgba = (y..y + h).flat_map(|r| &self.rgba[row(r)..row(r) + w as usize * 4]).copied().collect();
        Self { w, h, rgba }
    }
}

/// The last picture of a wallpaper, one per spot.
pub type Snapshot = Vec<Picture>;

#[derive(Clone, Debug, PartialEq)]
pub struct Music {
    /// The word in the middle of `mediaPropertiesChanged` and its relatives.
    pub event: &'static str,
    pub data: Value,
    pub cover: Option<Arc<Vec<u8>>>,
}

pub enum Order {
    /// Appears; `old` leaves in the given way over some seconds.
    Show { old: Option<Snapshot>, way: usize, seconds: f32 },
    Snapshot(Sender<Snapshot>),
    User(Map<String, Value>),
    Volume(f32),
    Fps(f32),
    /// Runs, or stands still; `hidden` says nobody can see it.
    Run { on: bool, hidden: bool },
    Music(Music),
    Quit,
}

#[derive(Debug)]
pub enum News {
    /// Loaded and ready to be shown. Says whether it wants to know about music.
    Ready { music: bool },
    Shown,
    /// Stood still for long and only kept its last picture. It has to be started anew to move again. `at` is where a video was.
    Asleep { at: f64 },
    Failed(String),
    /// Something went wrong without stopping the wallpaper.
    Problem(String),
    /// The user clicked something that opens a program, file or address they chose themselves.
    Open(String),
    /// Its window was closed.
    Closed,
}

pub struct Wall {
    pub id: u64,
    orders: Sender<Order>,
    thread: u32,
}

/// A wallpaper that stands still for longer gives its memory back.
const PATIENCE: Duration = Duration::from_secs(300);

/// How long a web page may load before it is shown as it is.
const LOADING: Duration = Duration::from_secs(8);

/// How often a still picture makes sure that the graphics driver has not lost it.
const CHECK: Duration = Duration::from_secs(5);

/// What a web page gets for its first picture.
/// shortcut: a guess, ask the page when it has drawn if some still start black
const PAINTING: Duration = Duration::from_millis(400);

/// How many wallpapers have not finished cleaning up.
static RUNNING: AtomicUsize = AtomicUsize::new(0);

impl Drop for Wall {
    fn drop(&mut self) {
        self.tell(Order::Quit);
    }
}

impl Wall {
    /// Waits for wallpapers that are ending, so scripts can store what they remember.
    pub fn wait(longest: Duration) {
        let until = Instant::now() + longest;
        while RUNNING.load(Ordering::Acquire) > 0 && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Starts loading. `report` is called from the wallpaper's thread.
    pub fn start(setup: Setup, report: impl Fn(u64, News) + Send + 'static) -> Self {
        let (orders, inbox) = channel();
        let (tell, thread) = channel();
        let id = setup.id;
        RUNNING.fetch_add(1, Ordering::AcqRel);
        std::thread::Builder::new()
            .name(format!("wallpaper {id}"))
            .stack_size(4 << 20)
            .spawn(move || {
                let mut m = MSG::default();
                // Creates the message queue, so nothing sent from now on gets lost.
                let _ = unsafe { PeekMessageW(&mut m, None, 0, 0, PM_NOREMOVE) };
                let _ = tell.send(unsafe { GetCurrentThreadId() });
                let run = std::panic::AssertUnwindSafe(|| play(&setup, &inbox, &|n| report(id, n)));
                match std::panic::catch_unwind(run) {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => report(id, News::Failed(e)),
                    Err(e) => {
                        let text = e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()));
                        report(id, News::Failed(format!("crashed: {}", text.unwrap_or_default())));
                    }
                }
                RUNNING.fetch_sub(1, Ordering::AcqRel);
            })
            .expect("start a thread");
        Self { id, orders, thread: thread.recv().unwrap_or(0) }
    }

    pub fn tell(&self, order: Order) {
        let _ = self.orders.send(order);
        let _ = unsafe { PostThreadMessageW(self.thread, WM_NULL, WPARAM(0), LPARAM(0)) };
    }
}

enum Content {
    Scene(Box<Scene>),
    Video(Box<Video>),
    /// One page per output.
    Web(Vec<Web>),
    /// A still picture. It is drawn once and then only when something about it changes.
    Still(Still),
    /// What is left after a long pause: the picture and its size. Of web pages, what each output shows.
    Asleep(Vec<ID3D11ShaderResourceView>, [f32; 2]),
}

/// A picture file, no larger in memory than the screen needs it.
struct Still {
    srv: ID3D11ShaderResourceView,
    own: [f32; 2],
    /// How large it is in memory compared to the file.
    scale: f32,
}

impl Still {
    /// `scale` gets the picture's size and says how much of that is needed.
    fn open(gpu: &Gpu, file: &Path, scale: impl FnOnce([f32; 2]) -> f32) -> Result<Self> {
        let bytes = std::fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
        let mut p = engine::gfx::decode_photo(&bytes, |own| scale(own.map(|v| v as f32)))?;
        // Black shows through where the picture is see-through.
        for c in p.rgba.as_chunks_mut::<4>().0.iter_mut().filter(|c| c[3] < 255) {
            (0..3).for_each(|i| c[i] = (c[i] as u32 * c[3] as u32 / 255) as u8);
        }
        let upright = p.own.map(|v| v as f32);
        Ok(Self { srv: gpu.rgba_mipped(p.w, p.h, &p.rgba)?, own: upright, scale: p.w as f32 / upright[0] })
    }
}

/// How much of a picture's own size the screens show, at most all of it.
fn needed(look: &Look, spots: &[Spot], own: [f32; 2]) -> f32 {
    let one = |s: &Spot| {
        let [_, _, w, h] = look.place(s.canvas.map(|v| v as f32), own);
        (w / own[0]).max(h / own[1])
    };
    spots.iter().map(one).fold(0.0, f32::max).min(1.0)
}

/// One window and what it shows.
struct Output {
    window: Window,
    /// Absent for web pages, which have a layer of their own.
    surface: Option<Surface>,
    /// Drawn over a web page while the previous wallpaper leaves.
    curtain: Option<Surface>,
    old: Option<ID3D11ShaderResourceView>,
    spot: Spot,
}

struct Leaving {
    way: usize,
    since: Instant,
    seconds: f32,
    seed: f32,
}

struct Stored {
    paths: [PathBuf; 2],
    saved: Instant,
}

impl Stored {
    /// Scripts keep things per wallpaper and screen, and per wallpaper.
    fn open(setup: &Setup) -> (Self, Storage) {
        let r = setup.spots.first().map_or([0; 4], |s| s.rect);
        let id = &setup.project.id;
        let paths = [setup.storage.join(format!("{id}@{}x{}.json", r[0], r[1])), setup.storage.join(format!("{id}.json"))];
        let load = |p: &PathBuf| -> BTreeMap<String, String> { std::fs::read(p).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default() };
        let places = [load(&paths[0]), load(&paths[1])];
        (Self { paths, saved: Instant::now() }, Storage { places, changed: false })
    }

    fn save(&mut self, s: &mut Storage, now: bool) {
        if !s.changed || !now && self.saved.elapsed() < Duration::from_secs(20) {
            return;
        }
        (s.changed, self.saved) = (false, Instant::now());
        for (p, v) in self.paths.iter().zip(&s.places) {
            if !v.is_empty() || p.exists() {
                let _ = crate::settings::write(p, &serde_json::to_vec(v).unwrap_or_default());
            }
        }
    }
}

struct Player<'a> {
    setup: &'a Setup,
    report: &'a dyn Fn(News),
    gpu: Rc<Gpu>,
    stage: Stage,
    content: Content,
    outputs: Vec<Output>,
    look: Look,
    user: Map<String, Value>,
    volume: f32,
    fps: f32,
    capture: Capture,
    sound: Option<Rc<engine::sound::Output>>,
    stored: Stored,
    leaving: Option<Leaving>,
    shown: bool,
    /// Redraw even if the content did not change.
    dirty: bool,
    swept: Instant,
    /// Since when a scene has looked the same.
    still: Instant,
    /// Mouse position and button at the last frame.
    mouse: (POINT, bool),
    /// Problems that were already reported.
    said: HashSet<String>,
}

fn play(setup: &Setup, inbox: &Receiver<Order>, report: &dyn Fn(News)) -> Result<()> {
    let (web, still) = (setup.project.kind == Kind::Web, setup.project.kind == Kind::Picture);
    let _ = unsafe { CoInitializeEx(None, if web { COINIT_APARTMENTTHREADED } else { COINIT_MULTITHREADED }) };
    let mut p = Player::load(setup, report)?;
    // The first picture is ready before the window appears.
    p.frame(0.0)?;
    p.await_pages()?;
    report(News::Ready { music: p.wants_music() });
    let timer = unsafe { CreateWaitableTimerExW(None, None, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS.0) }.map_err(|e| e.to_string())?;
    let (mut running, mut last, mut due) = (true, Instant::now(), Instant::now());
    // When to give up waiting for the pause to end.
    let mut bed = None;
    loop {
        // Before reading the orders: it also takes the message that announces them.
        if pump() {
            report(News::Closed);
        }
        for order in inbox.try_iter() {
            match order {
                Order::Quit => {
                    p.close();
                    return Ok(());
                }
                Order::Run { on, hidden } => {
                    if on && !running {
                        last = Instant::now();
                    }
                    if on != running && !still {
                        bed = Some(Instant::now() + PATIENCE).filter(|_| !on);
                    }
                    running = on;
                    p.hold(!on, hidden);
                }
                Order::Fps(f) => p.fps = f.max(1.0),
                order => p.obey(order)?,
            }
        }
        if p.outputs.iter().any(|o| !o.window.alive()) {
            return Err("the desktop took the wallpaper with it".into());
        }
        if still && p.gpu.lost() {
            return Err("the graphics driver restarted".into());
        }
        let active = running && !still || p.leaving.is_some() || !p.shown && web || p.dirty;
        if active {
            let now = Instant::now();
            if !p.rests(now - last) {
                // After a hiccup, carry on instead of jumping ahead.
                let dt = if running { (now - last).as_secs_f32().min(0.2) } else { 0.0 };
                last = now;
                p.frame(dt)?;
            }
            due += Duration::from_secs_f32(1.0 / p.pace());
            due = due.max(Instant::now());
        }
        if !active && bed.is_some_and(|b| b <= Instant::now()) {
            bed = None;
            match p.doze() {
                Ok(at) => report(News::Asleep { at }),
                Err(e) => report(News::Problem(format!("does not fall asleep: {e}"))),
            }
            // Orders may have come meanwhile.
            continue;
        }
        let next = if active { Some(due) } else if still { Some(Instant::now() + CHECK) } else { bed };
        let wait = next.map_or(Duration::MAX, |t| t.saturating_duration_since(Instant::now()));
        sleep(timer, wait);
    }
}

/// Waits for some time or until there is something to do.
fn sleep(timer: HANDLE, time: Duration) {
    unsafe {
        let handles = [timer];
        let n = if time == Duration::MAX {
            0
        } else {
            let ticks = -(time.as_nanos() as i64 / 100).max(1);
            let _ = SetWaitableTimer(timer, &ticks, 0, None, None, false);
            1
        };
        MsgWaitForMultipleObjectsEx(Some(&handles[..n]), INFINITE, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
    }
}

fn mouse() -> (POINT, bool) {
    let mut at = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut at);
        (at, GetAsyncKeyState(VK_LBUTTON.0 as i32) < 0)
    }
}

fn rectangle(r: [i32; 4]) -> RECT {
    RECT { left: r[0], top: r[1], right: r[0] + r[2], bottom: r[1] + r[3] }
}

/// The settings a wallpaper uses: what the user changed, or else its defaults.
pub fn look(project: &Project, user: &Map<String, Value>) -> Look {
    Look::read(|k| user.get(k).or_else(|| project.properties.get(k).map(|p| &p["value"])))
}

impl<'a> Player<'a> {
    fn load(setup: &'a Setup, report: &'a dyn Fn(News)) -> Result<Self> {
        let gpu = Gpu::new()?;
        let shaders = setup.cache.join("shaders");
        let _ = std::fs::create_dir_all(&shaders);
        let stage = Stage::new(&gpu, Cache { dir: Some(shaders.clone()) })?;
        let project = &setup.project;
        let is_web = project.kind == Kind::Web;
        let mut outputs = Vec::new();
        for (i, s) in setup.spots.iter().enumerate() {
            let title = if setup.place == Place::Framed { project.title.clone() } else { format!("SLAB wallpaper {}", i + 1) };
            let window = Window::new(&gpu, setup.place, &title, rectangle(s.rect))?;
            let surface = if is_web { None } else { Some(window.surface(&gpu, false)?) };
            outputs.push(Output { window, surface, curtain: None, old: None, spot: *s });
        }
        let first = outputs.first().ok_or("no screen to show this on")?;
        let look = look(project, &setup.user);
        let (stored, storage) = Stored::open(setup);
        let content = match project.kind {
            Kind::Scene => {
                let options = Options { size: first.spot.canvas, user: setup.user.clone(), cache: Some(shaders), storage, screensaver: setup.screensaver, media: setup.media, draft: None };
                Content::Scene(Box::new(Scene::load(&gpu, project, &setup.assets, options)?))
            }
            Kind::Video => {
                let file = project.entry().ok_or("the video file is missing")?;
                Content::Video(Box::new(Video::open(&gpu, From::File(&file), true)?))
            }
            Kind::Web => {
                let open = |o: &Output| {
                    let layer = o.window.layer()?;
                    let at = [-o.spot.origin[0], -o.spot.origin[1], o.spot.canvas[0] as i32, o.spot.canvas[1] as i32];
                    let w = Web::open(o.window.hwnd, &layer, at, &setup.cache.join("web"), project, &setup.user, setup.fps)?;
                    o.window.commit()?;
                    Ok(w)
                };
                Content::Web(outputs.iter().map(open).collect::<Result<_>>()?)
            }
            Kind::Picture => {
                let file = project.entry().ok_or("the picture is not there")?;
                Content::Still(Still::open(&gpu, &file, |own| needed(&look, &setup.spots, own))?)
            }
            Kind::Application => return Err("programs as wallpapers are not supported".into()),
        };
        let mut p = Self {
            setup,
            report,
            gpu,
            stage,
            content,
            outputs,
            look,
            user: setup.user.clone(),
            volume: setup.volume,
            fps: setup.fps.max(1.0),
            capture: Capture::default(),
            sound: None,
            stored,
            leaving: None,
            shown: false,
            dirty: true,
            swept: Instant::now(),
            still: Instant::now(),
            mouse: Default::default(),
            said: HashSet::new(),
        };
        p.fit()?;
        if let Content::Video(v) = &p.content {
            // Wait for the first picture, so the desktop never shows a black hole.
            v.set_volume(0.0);
            v.play(true);
            let t = Instant::now();
            while !v.update(&p.gpu)? {
                if t.elapsed() > Duration::from_secs(15) {
                    return Err("the video does not start".into());
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            if setup.from > 0.0 {
                v.seek(setup.from);
                while (v.seeking() || !v.update(&p.gpu)?) && t.elapsed() < Duration::from_secs(15) {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        }
        p.settle();
        Ok(p)
    }

    /// Waits until web pages have loaded, know their settings and had time to draw.
    fn await_pages(&mut self) -> Result<()> {
        let mut until = Instant::now() + LOADING;
        let mut loaded = false;
        while matches!(self.content, Content::Web(_)) && Instant::now() < until {
            pump();
            self.frame(0.0)?;
            if !loaded && matches!(&self.content, Content::Web(pages) if pages.iter().all(Web::ready)) {
                (loaded, until) = (true, Instant::now() + PAINTING);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    }

    fn number(&self, key: &str, default: f64) -> f32 {
        let v = self.user.get(key).or_else(|| self.setup.project.properties.get(key).map(|p| &p["value"]));
        v.and_then(json::num).unwrap_or(default) as f32
    }

    /// Passes speed and volume on.
    fn settle(&mut self) {
        let rate = (self.number("rate", 100.0) / 100.0).clamp(0.0, 4.0);
        let volume = (self.volume * self.number("volume", 100.0) / 100.0).clamp(0.0, 1.0);
        match &mut self.content {
            Content::Scene(s) => s.world.borrow_mut().pace = rate,
            Content::Video(v) => {
                v.set_rate(rate as f64);
                v.set_volume(volume as f64);
            }
            Content::Web(pages) => {
                for (i, w) in pages.iter().enumerate() {
                    w.set_look(&self.look);
                    // The same sound twice would only be louder.
                    w.set_volume(if i == 0 { volume } else { 0.0 });
                }
            }
            Content::Still(_) | Content::Asleep(..) => {}
        }
    }

    /// Draws scenes at the size they appear on screen, and has still pictures as large as that takes.
    fn fit(&mut self) -> Result<()> {
        if let Content::Scene(s) = &mut self.content {
            let own = s.world.borrow().ortho;
            let sizes = self.outputs.iter().map(|o| {
                let canvas = o.spot.canvas.map(|v| v as f32);
                own.map_or(o.spot.canvas, |own| self.look.canvas(canvas, own))
            });
            let [w, h] = sizes.max_by_key(|s| s[0] as u64 * s[1] as u64).unwrap_or([1, 1]);
            s.resize(w, h)?;
        }
        if let Content::Still(s) = &mut self.content
            && needed(&self.look, &self.setup.spots, s.own) > s.scale * 1.01
            && let Some(file) = self.setup.project.entry()
        {
            // All of it at once, because a slider may want more with every step.
            match Still::open(&self.gpu, &file, |_| 1.0) {
                // Nor again when it is as large as it can get.
                Ok(new) => *s = Still { scale: 1.0, ..new },
                Err(e) => (self.report)(News::Problem(e)),
            }
        }
        Ok(())
    }

    /// Where the finished picture goes on an output.
    fn placed(&self, o: &Output) -> [f32; 4] {
        let canvas = o.spot.canvas.map(|v| v as f32);
        let own = match &self.content {
            Content::Scene(s) => s.world.borrow().ortho.unwrap_or(canvas),
            Content::Video(v) => v.target().map_or(canvas, |t| [t.w as f32, t.h as f32]),
            Content::Web(_) => canvas,
            Content::Still(s) => s.own,
            Content::Asleep(_, own) => *own,
        };
        let [x, y, w, h] = self.look.place(canvas, own);
        [x - o.spot.origin[0] as f32, y - o.spot.origin[1] as f32, w, h].map(|v| v.round())
    }

    fn wants_music(&self) -> bool {
        self.setup.media
            && match &self.content {
                Content::Scene(s) => s.wants_media(),
                Content::Video(_) | Content::Still(_) | Content::Asleep(..) => false,
                Content::Web(pages) => pages.iter().any(Web::wants_media),
            }
    }

    fn pace(&self) -> f32 {
        match &self.content {
            _ if self.leaving.is_some() => self.fps.max(60.0),
            // Looks for new pictures twice as often as they come, so none is missed.
            Content::Video(v) => (v.fps().unwrap_or(30.0) * 2.0).clamp(24.0, 125.0),
            _ => self.fps,
        }
    }

    /// Whether a scene that has not changed for a while can go without the frame that is due.
    fn rests(&self, since: Duration) -> bool {
        matches!(&self.content, Content::Scene(s) if !(self.setup.project.audio && s.hears()))
            && self.shown
            && !self.dirty
            && self.leaving.is_none()
            && self.still.elapsed() > Duration::from_millis(500)
            && since < Duration::from_millis(100)
            && self.mouse == mouse()
    }

    /// What the mouse does, as seen by the picture.
    fn input(&mut self) -> Input {
        self.mouse = mouse();
        let (at, down) = self.mouse;
        let inside = |o: &&Output| {
            let r = o.spot.rect;
            (r[0]..r[0] + r[2]).contains(&at.x) && (r[1]..r[1] + r[3]).contains(&at.y)
        };
        let o = self.outputs.iter().find(inside);
        let near = o.or(self.outputs.first()).unwrap();
        let mut corner = POINT { x: near.spot.rect[0], y: near.spot.rect[1] };
        if self.setup.place != Place::Desktop {
            corner = POINT::default();
            let _ = unsafe { windows::Win32::Graphics::Gdi::ClientToScreen(near.window.hwnd, &mut corner) };
        }
        let [x, y, w, h] = self.placed(near);
        let mut u = [((at.x - corner.x) as f32 - x) / w.max(1.0), ((at.y - corner.y) as f32 - y) / h.max(1.0)];
        if self.look.flip {
            u[0] = 1.0 - u[0];
        }
        let covered = o.is_none() || unsafe {
            let h = GetAncestor(WindowFromPoint(at), GA_ROOT);
            let mut name = [0u16; 32];
            let n = GetClassNameW(h, &mut name) as usize;
            !matches!(String::from_utf16_lossy(&name[..n]).as_str(), "Progman" | "WorkerW" | "SlabWallpaper")
        };
        Input { pointer: u, down: down && !covered, covered }
    }

    /// Moves everything on by `dt` seconds and shows the result.
    fn frame(&mut self, dt: f32) -> Result<()> {
        let input = self.input();
        let spectrum = |c: &mut Capture, on: bool| if on { c.hear(dt) } else { Spectrum::default() };
        let hears = self.setup.project.audio;
        let changed = match &mut self.content {
            Content::Scene(s) => {
                let pace = s.world.borrow().pace;
                let on = hears && s.hears();
                s.step(dt * pace, input, spectrum(&mut self.capture, on));
                s.draw()?;
                let volume = if self.shown { self.volume * self.user.get("volume").and_then(json::num).unwrap_or(100.0) as f32 / 100.0 } else { 0.0 };
                if self.sound.is_none() && volume > 0.0 && s.has_sounds() {
                    self.sound = engine::sound::Output::new().map_err(|e| (self.report)(News::Problem(e))).ok();
                }
                if volume <= 0.0 {
                    self.sound = None;
                }
                s.play(self.sound.as_ref(), volume.clamp(0.0, 1.0));
                for text in s.problems() {
                    // Some wallpapers complain with every frame. Once is enough.
                    if self.said.len() < 40 && self.said.insert(text.clone()) {
                        (self.report)(News::Problem(text));
                    }
                }
                // Only what the user picked: a wallpaper's own suggestion could be any program.
                for name in std::mem::take(&mut s.world.borrow_mut().opens) {
                    if let Some(v) = self.user.get(&name).and_then(Value::as_str).filter(|v| !v.trim().is_empty()) {
                        (self.report)(News::Open(v.into()));
                    }
                }
                self.stored.save(&mut s.world.borrow_mut().storage, false);
                s.renderer.changed
            }
            Content::Video(v) => v.update(&self.gpu)?,
            Content::Still(_) | Content::Asleep(..) => false,
            Content::Web(pages) => {
                for w in pages.iter() {
                    w.step()?;
                    w.pointer(input);
                }
                if hears && pages.iter().any(Web::hears) {
                    let levels = self.capture.hear(dt).levels();
                    pages.iter().for_each(|w| w.audio(&levels));
                }
                if self.swept.elapsed() > Duration::from_secs(2) {
                    self.swept = Instant::now();
                    let volume = (self.volume * self.user.get("volume").and_then(json::num).unwrap_or(100.0) as f32 / 100.0).clamp(0.0, 1.0);
                    if volume > 0.0 && volume < 1.0 {
                        pages[0].set_volume(volume);
                    }
                }
                false
            }
        };
        let gone = self.leaving.as_ref().map(|l| (l.since.elapsed().as_secs_f32() / l.seconds.max(0.01)).min(1.0));
        if changed || self.dirty || gone.is_some() {
            (self.dirty, self.still) = (false, Instant::now());
            self.paint(gone)?;
        }
        if gone == Some(1.0) {
            self.leaving = None;
            for o in &mut self.outputs {
                o.old = None;
                if let Some(c) = o.curtain.take() {
                    o.window.remove(&c.visual);
                }
            }
            if matches!(self.content, Content::Still(_)) {
                self.gpu.trim();
            }
        }
        self.gpu.tick();
        Ok(())
    }

    fn picture(&self) -> Option<ID3D11ShaderResourceView> {
        match &self.content {
            Content::Scene(s) => Some(s.renderer.screen.main.srv.clone()),
            Content::Video(v) => v.target().map(|t| t.srv.clone()),
            Content::Web(_) => None,
            Content::Still(s) => Some(s.srv.clone()),
            Content::Asleep(all, _) => all.first().cloned(),
        }
    }

    fn paint(&mut self, gone: Option<f32>) -> Result<()> {
        let picture = self.picture();
        let rects: Vec<_> = self.outputs.iter().map(|o| self.placed(o)).collect();
        for (o, rect) in self.outputs.iter_mut().zip(rects) {
            if let (Some(s), Some(picture)) = (&mut o.surface, &picture) {
                let back = s.back()?;
                self.stage.show(back, picture, rect, &self.look);
                if let (Some(old), Some(t), Some(l)) = (&o.old, gone, &self.leaving) {
                    self.stage.leave(back, old, l.way, t, l.seed);
                }
                s.present(false)?;
            } else if let (Some(s), Some(old), Some(t), Some(l)) = (&mut o.curtain, &o.old, gone, &self.leaving) {
                let back = s.back()?;
                unsafe { self.gpu.ctx.ClearRenderTargetView(&back.rtv, &[0.0; 4]) };
                self.stage.leave(back, old, l.way, t, l.seed);
                s.present(false)?;
            }
        }
        Ok(())
    }

    fn obey(&mut self, order: Order) -> Result<()> {
        match order {
            Order::Show { old, way, seconds } => {
                if let Some(old) = old.filter(|o| !o.is_empty() && seconds > 0.0) {
                    self.stage.warm()?;
                    for (i, o) in self.outputs.iter_mut().enumerate() {
                        let p = &old[i.min(old.len() - 1)];
                        o.old = Some(self.gpu.rgba(p.w, p.h, &p.rgba)?);
                        if o.surface.is_none() {
                            o.curtain = Some(o.window.surface(&self.gpu, true)?);
                        }
                    }
                    let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.subsec_millis() as f32 / 1000.0);
                    self.leaving = Some(Leaving { way, since: Instant::now(), seconds, seed });
                    self.paint(Some(0.0))?;
                }
                for o in &self.outputs {
                    o.window.commit()?;
                    o.window.show(true);
                }
                self.shown = true;
                if let Some(l) = &mut self.leaving {
                    l.since = Instant::now();
                }
                self.settle();
                (self.report)(News::Shown);
            }
            Order::Snapshot(to) => {
                let _ = to.send(self.snapshot().unwrap_or_default());
            }
            Order::User(changes) => {
                self.user.extend(changes.clone());
                match &mut self.content {
                    Content::Scene(s) => s.set_user(&changes),
                    Content::Web(pages) => pages.iter().for_each(|w| w.set_user(&changes)),
                    Content::Video(_) | Content::Still(_) | Content::Asleep(..) => {}
                }
                self.look = look(&self.setup.project, &self.user);
                self.fit()?;
                self.settle();
                self.dirty = true;
            }
            Order::Volume(v) => {
                self.volume = v;
                self.settle();
            }
            Order::Music(m) => self.music(&m)?,
            Order::Run { .. } | Order::Fps(_) | Order::Quit => {}
        }
        Ok(())
    }

    fn music(&mut self, m: &Music) -> Result<()> {
        match &mut self.content {
            Content::Scene(s) => {
                if m.event == "Thumbnail" {
                    let cover = m.cover.as_ref().and_then(|b| self.gpu.load_image(b).ok()).map(Rc::new);
                    let media = &mut s.renderer.media;
                    media.previous_cover = std::mem::replace(&mut media.cover, cover);
                }
                s.media(&format!("media{}Changed", m.event), &m.data);
            }
            Content::Web(pages) => {
                let mut data = m.data.clone();
                if let Some(o) = data.as_object_mut() {
                    // Pages expect colours as `#rrggbb` and the cover as an address.
                    for v in o.values_mut() {
                        if let Some(c) = v.as_array().filter(|a| a.len() == 3) {
                            let hex: String = c.iter().map(|c| format!("{:02x}", (c.as_f64().unwrap_or(0.0) * 255.0).round() as u8)).collect();
                            *v = format!("#{hex}").into();
                        }
                    }
                    if let Some(c) = &m.cover {
                        o.insert("thumbnail".into(), format!("data:image/png;base64,{}", crate::settings::base64(c)).into());
                    }
                }
                pages.iter().for_each(|w| w.media(m.event, &data));
            }
            Content::Video(_) | Content::Still(_) | Content::Asleep(..) => {}
        }
        Ok(())
    }

    fn hold(&mut self, on: bool, hidden: bool) {
        match &mut self.content {
            Content::Scene(s) if on => {
                s.renderer.hold();
                s.play(None, 0.0);
                self.sound = None;
                self.stored.save(&mut s.world.borrow_mut().storage, true);
            }
            Content::Scene(_) => {}
            Content::Video(v) => v.play(!on),
            Content::Web(pages) => pages.iter().for_each(|w| w.pause(on, hidden)),
            Content::Still(_) | Content::Asleep(..) => {}
        }
        if on {
            // Stops listening to the computer's sound.
            self.capture = Capture::default();
        }
    }

    /// What is on the screen right now.
    fn snapshot(&mut self) -> Result<Snapshot> {
        if let Content::Web(pages) = &self.content {
            let part = |(w, o): (&Web, &Output)| {
                let (w, h, rgba) = engine::gfx::decode_image(&w.capture()?)?;
                Ok(Picture { w, h, rgba }.part(o.spot.origin.map(|v| v.max(0) as u32), o.window.size))
            };
            return pages.iter().zip(&self.outputs).map(part).collect();
        }
        let picture = self.picture().ok_or("nothing to see yet")?;
        let mut all = Vec::new();
        for (i, o) in self.outputs.iter().enumerate() {
            let [w, h] = o.window.size;
            let t: Target = self.gpu.target(w, h, DXGI_FORMAT_B8G8R8A8_UNORM, false)?;
            match &self.content {
                // These pictures were taken from the screen, so they are finished.
                Content::Asleep(all, _) if o.surface.is_none() => self.stage.show(&t, &all[i], [0.0, 0.0, w as f32, h as f32], &Look::default()),
                _ => self.stage.show(&t, &picture, self.placed(o), &self.look),
            }
            all.push(Picture { w, h, rgba: self.gpu.read(&t)? });
        }
        Ok(all)
    }

    /// Keeps only what is on the screen. The window goes on showing it. Returns where a video was.
    fn doze(&mut self) -> Result<f64> {
        self.close();
        let at = if let Content::Video(v) = &self.content { v.time() } else { 0.0 };
        let rest = if let Content::Web(pages) = &self.content {
            // Hidden pages draw nothing.
            pages.iter().for_each(|w| w.pause(true, false));
            let shots = self.snapshot()?;
            let mut all = Vec::new();
            for (o, s) in self.outputs.iter_mut().zip(&shots) {
                let picture = self.gpu.rgba(s.w, s.h, &s.rgba)?;
                let mut curtain = o.window.surface(&self.gpu, true)?;
                let [w, h] = o.window.size.map(|v| v as f32);
                self.stage.show(curtain.back()?, &picture, [0.0, 0.0, w, h], &Look::default());
                curtain.present(false)?;
                o.window.commit()?;
                o.curtain = Some(curtain);
                all.push(picture);
            }
            Content::Asleep(all, [1.0; 2])
        } else {
            let own = match &self.content {
                Content::Scene(s) => s.world.borrow().ortho.unwrap_or(self.outputs[0].spot.canvas.map(|v| v as f32)),
                Content::Video(v) => v.target().map(|t| [t.w as f32, t.h as f32]).ok_or("no picture")?,
                _ => return Ok(at),
            };
            Content::Asleep(vec![self.picture().ok_or("no picture")?], own)
        };
        self.content = rest;
        self.gpu.trim();
        Ok(at)
    }

    fn close(&mut self) {
        if let Content::Scene(s) = &mut self.content {
            self.stored.save(&mut s.world.borrow_mut().storage, true);
        }
    }
}

/// The folder a wallpaper lives in, given the folder itself or a file in it. A picture on its own stands for itself.
pub fn folder(path: &Path) -> PathBuf {
    let single = path.is_file() && Kind::of_file(&path.to_string_lossy()) == Some(Kind::Picture) && !path.with_file_name("project.json").is_file();
    if single || path.is_dir() { path.into() } else { path.parent().unwrap_or(path).into() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup(project: Project, dir: &Path, screen: [i32; 4]) -> Setup {
        Setup {
            id: 1,
            project,
            assets: dir.into(),
            place: Place::Framed,
            spots: vec![Spot::whole(screen)],
            user: Map::new(),
            fps: 30.0,
            volume: 0.0,
            media: false,
            screensaver: false,
            from: 0.0,
            cache: dir.join("cache"),
            storage: dir.join("storage"),
        }
    }

    #[test]
    fn a_picture_is_as_large_as_needed() {
        let dir = std::env::temp_dir().join(format!("slab-still-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("夜.png");
        std::fs::write(&file, engine::gfx::encode_png(400, 200, &[200, 100, 50, 255].repeat(400 * 200)).unwrap()).unwrap();
        assert_eq!((folder(&file), folder(&dir)), (file.clone(), dir.clone()));
        let setup = setup(Project::load(&file).unwrap(), &dir, [0, 0, 100, 100]);
        let mut p = Player::load(&setup, &|_| {}).unwrap();
        let scale = |p: &Player| if let Content::Still(s) = &p.content { s.scale } else { panic!() };
        assert_eq!(scale(&p), 0.5);
        p.frame(0.0).unwrap();
        let shown = p.snapshot().unwrap();
        let wrong = shown[0].rgba.as_chunks::<4>().0.iter().find(|c| c[0].abs_diff(200) > 2 || c[2].abs_diff(50) > 2);
        assert_eq!(wrong, None);
        // Its original size needs every pixel.
        p.obey(Order::User([("alignment".to_owned(), Value::from(3))].into_iter().collect())).unwrap();
        assert_eq!(scale(&p), 1.0);
        drop(p);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(needed(&Look::default(), &[Spot::whole([0, 0, 800, 800])], [400.0, 200.0]), 1.0);
    }

    #[test]
    fn sleep_keeps_the_picture() {
        let dir = std::env::temp_dir().join(format!("slab-sleep-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("project.json"), r#"{"type":"scene","file":"scene.json","title":"t"}"#).unwrap();
        std::fs::write(dir.join("scene.json"), r#"{"camera":{},"general":{"clearcolor":"0.2 0.6 1","orthogonalprojection":{"width":64,"height":36}},"objects":[]}"#).unwrap();
        let setup = setup(Project::load(&dir).unwrap(), &dir, [0, 0, 64, 36]);
        let mut p = Player::load(&setup, &|_| {}).unwrap();
        p.frame(0.0).unwrap();
        let before = p.snapshot().unwrap();
        p.doze().unwrap();
        assert!(matches!(p.content, Content::Asleep(..)));
        p.obey(Order::User(Map::new())).unwrap();
        p.frame(0.0).unwrap();
        let after = p.snapshot().unwrap();
        drop(p);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(before[0].rgba[0] != before[0].rgba[2], "shows its colour");
        assert!(before[0].rgba == after[0].rgba);
    }
}
