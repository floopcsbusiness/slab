//! A running scene: its data, its scripts and what draws it, kept in step.
use crate::gfx::Gpu;
use crate::pass::Spectrum;
use crate::render::Renderer;
use crate::script::Scripts;
use crate::sound::{Output, Sounds};
use crate::value::Val;
use crate::world::{Input, Storage, World};
use formats::Result;
use formats::json::{self, Map, Value};
use formats::project::Project;
use formats::source::Source;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// Settings every wallpaper has. Scripts find them among the user's properties.
pub const COMMON: &[u8] = br#"{"alignment":0,"alignmentfliph":false,"alignmentposition":50,"alignmentx":50,"alignmenty":50,"alignmentz":100,
"rate":100,"wcc_amt":100,"wcc_v":"","wec_brs":50,"wec_con":50,"wec_e":false,"wec_hue":50,"wec_sa":50}"#;

#[derive(Default)]
pub struct Options {
    pub size: [u32; 2],
    /// The user's choices, by property name.
    pub user: Map<String, Value>,
    /// Where compiled shaders are kept.
    pub cache: Option<PathBuf>,
    pub storage: Storage,
    pub screensaver: bool,
    /// Whether scripts get told about music.
    pub media: bool,
    /// The scene file with changes that are not saved yet.
    pub draft: Option<Vec<u8>>,
}

pub struct Scene {
    pub world: Rc<RefCell<World>>,
    pub renderer: Renderer,
    scripts: Option<Scripts>,
    files: Rc<Source>,
    sounds: Sounds,
    spectrum: Spectrum,
    media: bool,
}

impl Scene {
    pub fn load(gpu: &Rc<Gpu>, project: &Project, assets: &Path, options: Options) -> Result<Self> {
        let mut files = Source::open(&project.content, &[assets.to_owned()])?;
        if let Some(d) = options.draft {
            files = files.with_draft(&project.file, d);
        }
        let files = Rc::new(files);
        let mut list: Map<String, Value> = project.properties.clone();
        for (k, v) in json::parse(COMMON)?.as_object().into_iter().flatten() {
            list.entry(k.clone()).or_insert_with(|| serde_json::json!({ "type": "hidden", "value": v }));
        }
        for (k, v) in options.user {
            if let Some(p) = list.get_mut(&k).and_then(Value::as_object_mut) {
                p.insert("value".into(), v);
            }
        }
        list.sort_keys();
        // Headings in the list of options may carry a leftover value.
        let real = |v: &Value| !matches!(v["type"].as_str(), Some("text" | "group"));
        let user = list.iter().filter(|(_, v)| real(v)).filter_map(|(k, v)| Some((k.clone(), Val::from_json(&v["value"])?))).collect();
        let mut world = World::load(files.clone(), &project.file, user)?;
        world.screen = options.size.map(|v| v as f32);
        (world.storage, world.screensaver) = (options.storage, options.screensaver);
        world.transforms();
        let (hdr, depth) = (world.general.flag("hdr", false), world.objects.iter().any(|o| o.kind == crate::world::Kind::Model));
        let renderer = Renderer::new(gpu.clone(), files.clone(), options.cache, options.size[0], options.size[1], hdr, depth)?;
        let world = Rc::new(RefCell::new(world));
        let scripts = Scripts::new(&world, Value::Object(list), options.media).unwrap_or_else(|e| {
            world.borrow_mut().problems.push(e);
            None
        });
        let text = files.read(&project.file).unwrap_or_default();
        let media = [&b"mediaStatus"[..], b"mediaProp", b"mediaThumb", b"mediaPrev", b"mediaPlay", b"mediaTime"].iter().any(|w| text.windows(w.len()).any(|t| t == *w));
        Ok(Self { world, renderer, scripts, files, sounds: Sounds::default(), spectrum: Spectrum::default(), media })
    }

    /// Moves everything on by `dt` seconds. `spectrum` is only needed while `hears` says so.
    pub fn step(&mut self, dt: f32, input: Input, spectrum: Spectrum) {
        self.world.borrow_mut().advance(dt, input);
        self.spectrum = spectrum;
        if let Some(s) = &mut self.scripts {
            let levels = self.world.borrow().listens.then(|| self.spectrum.levels());
            s.frame(levels.as_deref());
        }
        self.world.borrow_mut().settle();
    }

    pub fn draw(&mut self) -> Result<()> {
        let world = self.world.borrow();
        self.renderer.draw(&world, self.spectrum.clone())?;
        world.forget_meshes();
        Ok(())
    }

    /// Whether anything in the last frame reacted to sound.
    pub fn hears(&self) -> bool {
        self.world.borrow().listens || self.renderer.hears()
    }

    /// Whether the scene shows or follows the music that is playing.
    pub fn wants_media(&self) -> bool {
        self.media
    }

    /// Whether the scene has sounds of its own.
    pub fn has_sounds(&self) -> bool {
        self.world.borrow().objects.iter().any(|o| o.kind == crate::world::Kind::Sound)
    }

    /// Keeps the wallpaper's own sounds going. Call this once per frame, also while muted.
    pub fn play(&mut self, output: Option<&Rc<Output>>, volume: f32) {
        self.sounds.step(&mut self.world.borrow_mut(), &self.files, output, volume);
    }

    /// Applies changed user properties, given as `{ name: value }`.
    pub fn set_user(&mut self, changes: &Map<String, Value>) {
        let values: Vec<_> = changes.iter().filter_map(|(k, v)| Some((k.clone(), Val::from_json(v)?))).collect();
        self.world.borrow_mut().set_user(&values);
        if let Some(s) = &mut self.scripts {
            s.set_user(changes);
        }
    }

    pub fn resize(&mut self, w: u32, h: u32) -> Result<()> {
        self.world.borrow_mut().screen = [w as f32, h as f32];
        self.renderer.resize(w, h)
    }

    /// Tells scripts about music; see `Scripts::media`.
    pub fn media(&mut self, event: &str, data: &Value) {
        if let Some(s) = &mut self.scripts {
            s.media(event, data);
        }
    }

    /// Everything that went wrong since the last call.
    pub fn problems(&mut self) -> Vec<String> {
        let mut out = std::mem::take(&mut self.world.borrow_mut().problems);
        out.append(&mut self.renderer.problems);
        out
    }
}
