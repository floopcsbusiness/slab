//! Web wallpapers, shown by the WebView2 browser that comes with Windows.
use crate::gfx::dx;
use crate::look::{Look, NEUTRAL};
use crate::world::Input;
use formats::Result;
use formats::json::{Map, Value};
use formats::project::Project;
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::path::{Component, Path, PathBuf, Prefix};
use std::rc::Rc;
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::*;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::DirectComposition::IDCompositionVisual;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree, STREAM_SEEK_END, STREAM_SEEK_SET};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::core::{HSTRING, Interface, PWSTR};

/// What the page tells us.
#[derive(Default)]
struct State {
    ready: Cell<bool>,
    hears: Cell<bool>,
    media: Cell<bool>,
    dead: Cell<bool>,
    /// Folders and files the page may read from disk.
    open: RefCell<Vec<PathBuf>>,
    /// The user's folders, by property.
    folders: RefCell<Map<String, Value>>,
    luck: Cell<u64>,
}

pub struct Web {
    controller: ICoreWebView2Controller3,
    composition: ICoreWebView2CompositionController,
    view: ICoreWebView2_8,
    env: ICoreWebView2Environment8,
    state: Rc<State>,
    greeted: Cell<bool>,
    properties: Map<String, Value>,
    general: Value,
    input: Cell<Input>,
    size: Cell<[i32; 2]>,
    volume: Cell<f32>,
    paused: Cell<bool>,
}

fn take(p: PWSTR) -> String {
    let s = unsafe { p.to_string() }.unwrap_or_default();
    unsafe { CoTaskMemFree(Some(p.0 as _)) };
    s
}

/// A file the way pages expect it after `file:///`.
fn page_path(p: &str) -> String {
    let mut s = String::new();
    for b in p.trim_start_matches(r"\\?\").replace('\\', "/").bytes() {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'/' | b':' | b'.' | b'-' | b'_' | b'~' | b'!' | b'(' | b')' | b',' | b'@' | b'&' | b'=' | b'+' => s.push(b as char),
            _ => s += &format!("%{b:02X}"),
        }
    }
    s
}

/// The file on this computer that an address points to.
fn local_file(uri: &str) -> Option<PathBuf> {
    let path = uri.strip_prefix("file:///")?.split(['?', '#']).next()?;
    let mut bytes = Vec::new();
    let mut rest = path.as_bytes();
    while let [b, tail @ ..] = rest {
        rest = tail;
        match (*b, tail) {
            (b'%', [h, l, more @ ..]) => {
                bytes.push(u8::from_str_radix(std::str::from_utf8(&[*h, *l]).ok()?, 16).ok()?);
                rest = more;
            }
            _ => bytes.push(*b),
        }
    }
    let p = PathBuf::from(String::from_utf8(bytes).ok()?);
    // Only ordinary drives: a server could learn the user's password hash, devices could hang.
    let disk = matches!(p.components().next(), Some(Component::Prefix(x)) if matches!(x.kind(), Prefix::Disk(_)));
    disk.then(|| p.canonicalize().ok()).flatten()
}

impl Web {
    /// Opens the page at a place (left, top, width, height) in the window. `data` is where the browser keeps its files; the caller has to pump
    /// messages from then on.
    pub fn open(window: HWND, onto: &IDCompositionVisual, at: [i32; 4], data: &Path, project: &Project, user: &Map<String, Value>, fps: f32) -> Result<Self> {
        let state = Rc::new(State::default());
        state.luck.set(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64 | 1));
        let mut address = project.file.clone();
        if !address.starts_with("https://") && !address.starts_with("http://") {
            let file = project.entry().ok_or("the page of this wallpaper is missing")?;
            address = format!("file:///{}", page_path(&file.to_string_lossy()));
            state.open.borrow_mut().extend(project.content.canonicalize());
        }
        let (send, wait) = std::sync::mpsc::channel();
        let options = CoreWebView2EnvironmentOptions::default();
        unsafe {
            // File access is narrowed down again in `prepare`.
            options.set_additional_browser_arguments("--autoplay-policy=no-user-gesture-required --allow-file-access-from-files".into());
        };
        let options: ICoreWebView2EnvironmentOptions = options.into();
        let done = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |e, env| {
            let _ = send.send(e.map(|_| env));
            Ok(())
        }));
        let missing = "web wallpapers need the WebView2 runtime from Microsoft";
        unsafe { CreateCoreWebView2EnvironmentWithOptions(None, &HSTRING::from(data), &options, &done) }.map_err(|e| format!("{missing}: {e}"))?;
        let env = wait_with_pump(wait).map_err(|e| e.to_string())?.map_err(|e| format!("{missing}: {e}"))?.ok_or(missing)?;
        let env: ICoreWebView2Environment8 = dx!("browser", env.cast())?;
        let (send, wait) = std::sync::mpsc::channel();
        let done = CreateCoreWebView2CompositionControllerCompletedHandler::create(Box::new(move |e, c| {
            let _ = send.send(e.map(|_| c));
            Ok(())
        }));
        dx!("browser", unsafe { env.CreateCoreWebView2CompositionController(window, &done) })?;
        let composition = dx!("browser", wait_with_pump(wait).map_err(|e| e.to_string())?)?.ok_or("no browser window")?;
        let controller: ICoreWebView2Controller3 = dx!("browser", composition.cast())?;
        let view: ICoreWebView2_8 = dx!("browser", unsafe { controller.CoreWebView2() }.and_then(|v| v.cast()))?;
        let web = Self {
            controller,
            composition,
            view,
            env,
            state,
            greeted: Cell::new(false),
            properties: project.properties.clone(),
            general: json!({ "fps": fps.round() }),
            input: Cell::default(),
            size: Cell::default(),
            volume: Cell::new(1.0),
            paused: Cell::new(false),
        };
        dx!("browser", web.prepare(onto))?;
        web.place(at);
        web.set_user(user);
        web.post(&json!({ "fps": fps }));
        dx!("browser", unsafe { web.view.Navigate(&HSTRING::from(address)) })?;
        Ok(web)
    }

    fn prepare(&self, onto: &IDCompositionVisual) -> windows::core::Result<()> {
        let (c, v) = (&self.controller, &self.view);
        let mut token = 0;
        unsafe {
            self.composition.SetRootVisualTarget(onto)?;
            c.SetBoundsMode(COREWEBVIEW2_BOUNDS_MODE_USE_RAW_PIXELS)?;
            c.SetShouldDetectMonitorScaleChanges(false)?;
            c.SetRasterizationScale(1.0)?;
            c.SetDefaultBackgroundColor(COREWEBVIEW2_COLOR { A: 255, R: 0, G: 0, B: 0 })?;
            c.SetIsVisible(true)?;
            let s: ICoreWebView2Settings3 = v.Settings()?.cast()?;
            s.SetAreDefaultContextMenusEnabled(false)?;
            s.SetAreDevToolsEnabled(false)?;
            s.SetIsStatusBarEnabled(false)?;
            s.SetAreDefaultScriptDialogsEnabled(false)?;
            s.SetIsZoomControlEnabled(false)?;
            s.SetAreHostObjectsAllowed(false)?;
            s.SetIsBuiltInErrorPageEnabled(false)?;
            s.SetAreBrowserAcceleratorKeysEnabled(false)?;

            // Pages come from strangers, so they only get to read their own folder and what the user picked for them.
            v.AddWebResourceRequestedFilter(&HSTRING::from("file://*"), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)?;
            let (state, env) = (self.state.clone(), self.env.clone());
            let f = WebResourceRequestedEventHandler::create(Box::new(move |_, a| {
                let Some(a) = a else { return Ok(()) };
                let mut uri = PWSTR::null();
                a.Request()?.Uri(&mut uri)?;
                let file = local_file(&take(uri));
                if !file.is_some_and(|f| state.open.borrow().iter().any(|o| f.starts_with(o))) {
                    a.SetResponse(&env.CreateWebResourceResponse(None, 403, &HSTRING::from("Blocked"), &HSTRING::new())?)?;
                }
                Ok(())
            }));
            v.add_WebResourceRequested(&f, &mut token)?;
            let f = NewWindowRequestedEventHandler::create(Box::new(|_, a| a.map_or(Ok(()), |a| a.SetHandled(true))));
            v.add_NewWindowRequested(&f, &mut token)?;
            let f = PermissionRequestedEventHandler::create(Box::new(|_, a| a.map_or(Ok(()), |a| a.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY))));
            v.add_PermissionRequested(&f, &mut token)?;
            let f = DownloadStartingEventHandler::create(Box::new(|_, a| a.map_or(Ok(()), |a| a.SetCancel(true))));
            v.add_DownloadStarting(&f, &mut token)?;
            let state = self.state.clone();
            let f = ProcessFailedEventHandler::create(Box::new(move |_, a| {
                let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
                if let Some(a) = a {
                    a.ProcessFailedKind(&mut kind)?;
                }
                if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED || kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED {
                    state.dead.set(true);
                }
                Ok(())
            }));
            v.add_ProcessFailed(&f, &mut token)?;
            let (state, view) = (self.state.clone(), v.clone());
            let f = WebMessageReceivedEventHandler::create(Box::new(move |_, a| {
                let Some(a) = a else { return Ok(()) };
                let mut text = PWSTR::null();
                a.WebMessageAsJson(&mut text)?;
                let Ok(m) = formats::json::parse(take(text).as_bytes()) else { return Ok(()) };
                if m["ready"] == true {
                    state.ready.set(true);
                }
                if let Some(on) = m["hears"].as_bool() {
                    state.hears.set(on);
                }
                if m["media"] == true {
                    state.media.set(true);
                }
                if let Some(name) = m["pick"].as_str() {
                    let folder = state.folders.borrow().get(name).and_then(Value::as_str).map(PathBuf::from);
                    let files = folder.map(|f| files(&f)).unwrap_or_default();
                    // Xorshift; good enough to pick a picture.
                    let mut n = state.luck.get();
                    n ^= n << 13;
                    n ^= n >> 7;
                    n ^= n << 17;
                    state.luck.set(n);
                    let file = files.get(n as usize % files.len().max(1)).cloned().unwrap_or_default();
                    view.PostWebMessageAsJson(&HSTRING::from(json!({ "picked": [name, file] }).to_string()))?;
                }
                Ok(())
            }));
            v.add_WebMessageReceived(&f, &mut token)?;
            let (send, wait) = std::sync::mpsc::channel();
            let done = AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(move |_, _| {
                let _ = send.send(());
                Ok(())
            }));
            v.AddScriptToExecuteOnDocumentCreated(&HSTRING::from(include_str!("web.js")), &done)?;
            let _ = wait_with_pump(wait);
        }
        Ok(())
    }

    fn post(&self, m: &Value) {
        let _ = unsafe { self.view.PostWebMessageAsJson(&HSTRING::from(m.to_string())) };
    }

    /// Call this every frame. The page only listens once it has loaded.
    pub fn step(&self) -> Result<()> {
        if self.state.dead.get() {
            return Err("the web page crashed".into());
        }
        if self.state.ready.get() && !self.greeted.replace(true) {
            let general = json!({ "general": self.general, "fps": self.general["fps"] });
            self.post(&general);
            self.post(&self.describe(&self.properties));
            self.post(&json!({ "hello": true }));
        }
        Ok(())
    }

    pub fn ready(&self) -> bool {
        self.greeted.get()
    }

    /// Properties the way pages expect them.
    fn describe(&self, list: &Map<String, Value>) -> Value {
        let (mut user, mut lists) = (Map::new(), Map::new());
        for (k, p) in list {
            let mut p = p.clone();
            match p["type"].as_str() {
                Some("file") => {
                    if let Some(f) = p["value"].as_str().filter(|f| !f.is_empty()) {
                        self.state.open.borrow_mut().extend(Path::new(f).canonicalize());
                        p["value"] = page_path(f).into();
                    }
                }
                Some("directory") => {
                    if let Some(f) = p["value"].as_str().filter(|f| !f.is_empty()).map(str::to_owned) {
                        self.state.open.borrow_mut().extend(Path::new(&f).canonicalize());
                        self.state.folders.borrow_mut().insert(k.clone(), f.clone().into());
                        if p["mode"] == "fetchall" {
                            lists.insert(k.clone(), files(Path::new(&f)).into());
                        }
                    }
                }
                _ => {}
            }
            user.insert(k.clone(), p);
        }
        json!({ "user": user, "folders": lists })
    }

    /// Applies changed user properties, given as `{ name: value }`.
    pub fn set_user(&self, changes: &Map<String, Value>) {
        let mut list = Map::new();
        for (k, v) in changes {
            if let Some(p) = self.properties.get(k) {
                let mut p = p.clone();
                p["value"] = v.clone();
                list.insert(k.clone(), p);
            }
        }
        if !list.is_empty() {
            self.post(&self.describe(&list));
        }
    }

    pub fn set_look(&self, look: &Look) {
        let [contrast, brightness, saturation, hue] = look.tint;
        let mut f = String::new();
        if look.tint != NEUTRAL {
            f = format!("contrast({contrast}) saturate({saturation}) hue-rotate({hue}turn) brightness({brightness})");
        }
        self.post(&json!({ "filter": f }));
        let mirror = if look.flip { "scaleX(-1)" } else { "" };
        let _ = unsafe { self.view.ExecuteScript(&HSTRING::from(format!("document.documentElement.style.transform = '{mirror}'")), None) };
    }

    pub fn hears(&self) -> bool {
        self.state.hears.get()
    }

    /// Whether the page wants to know about music.
    pub fn wants_media(&self) -> bool {
        self.state.media.get()
    }

    pub fn audio(&self, levels: &[f32]) {
        self.post(&json!({ "audio": levels }));
    }

    /// `event` is the word in the middle of `wallpaperRegisterMedia...Listener`.
    pub fn media(&self, event: &str, data: &Value) {
        self.post(&json!({ "media": [event, data] }));
    }

    pub fn pointer(&self, now: Input) {
        let (before, size) = (self.input.replace(now), self.size.get());
        if now.covered && !(before.down && !now.down) {
            return;
        }
        let at = POINT { x: (now.pointer[0] * size[0] as f32) as i32, y: (now.pointer[1] * size[1] as f32) as i32 };
        let keys = if now.down { COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS_LEFT_BUTTON } else { COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS_NONE };
        let send = |kind| _ = unsafe { self.composition.SendMouseInput(kind, keys, 0, at) };
        if now.pointer != before.pointer {
            send(COREWEBVIEW2_MOUSE_EVENT_KIND_MOVE);
        }
        if now.down != before.down {
            send(if now.down { COREWEBVIEW2_MOUSE_EVENT_KIND_LEFT_BUTTON_DOWN } else { COREWEBVIEW2_MOUSE_EVENT_KIND_LEFT_BUTTON_UP });
        }
    }

    fn place(&self, [x, y, w, h]: [i32; 4]) {
        self.size.set([w, h]);
        let _ = unsafe { self.controller.SetBounds(RECT { left: x, top: y, right: x + w, bottom: y + h }) };
    }

    /// Stops the page. With `hidden` it also disappears and gives back memory.
    pub fn pause(&self, on: bool, hidden: bool) {
        if self.paused.replace(on) != on {
            self.post(&json!({ "pause": on }));
        }
        unsafe {
            let _ = self.controller.SetIsVisible(!(on && hidden));
            if on && hidden {
                let _ = self.view.TrySuspend(&TrySuspendCompletedHandler::create(Box::new(|_, _| Ok(()))));
            } else {
                let _ = self.view.Resume();
            }
        }
    }

    /// Sounds start whenever the page likes, so repeat this now and then.
    pub fn set_volume(&self, volume: f32) {
        let before = self.volume.replace(volume);
        let _ = unsafe { self.view.SetIsMuted(volume <= 0.0) };
        if volume > 0.0 && (volume < 1.0 || before != volume) {
            let _ = self.sessions(volume);
        }
    }

    /// Turns down everything the browser's processes play.
    fn sessions(&self, volume: f32) -> windows::core::Result<()> {
        unsafe {
            let list = self.env.GetProcessInfos()?;
            let (mut n, mut ids) = (0, Vec::new());
            list.Count(&mut n)?;
            for i in 0..n {
                let mut id = 0;
                list.GetValueAtIndex(i)?.ProcessId(&mut id)?;
                ids.push(id as u32);
            }
            let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let manager: IAudioSessionManager2 = devices.GetDefaultAudioEndpoint(eRender, eMultimedia)?.Activate(CLSCTX_ALL, None)?;
            let list = manager.GetSessionEnumerator()?;
            for i in 0..list.GetCount()? {
                let s: IAudioSessionControl2 = list.GetSession(i)?.cast()?;
                if ids.contains(&s.GetProcessId()?) {
                    s.cast::<ISimpleAudioVolume>()?.SetMasterVolume(volume, std::ptr::null())?;
                }
            }
        }
        Ok(())
    }

    /// The page as a PNG file. Takes a moment.
    pub fn capture(&self) -> Result<Vec<u8>> {
        let stream = unsafe { SHCreateMemStream(None) }.ok_or("out of memory")?;
        let (send, wait) = std::sync::mpsc::channel();
        let done = CapturePreviewCompletedHandler::create(Box::new(move |e| {
            let _ = send.send(e);
            Ok(())
        }));
        dx!("page picture", unsafe { self.view.CapturePreview(COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG, &stream, &done) })?;
        dx!("page picture", wait_with_pump(wait).map_err(|e| e.to_string())?)?;
        unsafe {
            let mut n = 0;
            dx!("page picture", stream.Seek(0, STREAM_SEEK_END, Some(&mut n)))?;
            dx!("page picture", stream.Seek(0, STREAM_SEEK_SET, None))?;
            let mut b = vec![0u8; n as usize];
            let mut got = 0;
            dx!("page picture", stream.Read(b.as_mut_ptr().cast(), n as u32, Some(&mut got)).ok())?;
            b.truncate(got as usize);
            Ok(b)
        }
    }
}

impl Drop for Web {
    fn drop(&mut self) {
        let _ = unsafe { self.controller.Close() };
    }
}

/// Files in a folder, the way pages expect them.
fn files(folder: &Path) -> Vec<String> {
    let all = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path());
    all.filter(|p| p.is_file()).take(10_000).map(|p| page_path(&p.to_string_lossy())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        assert_eq!(page_path(r"C:\Bilder\a b#1%.png"), "C:/Bilder/a%20b%231%25.png");
        let here = std::env::current_dir().unwrap().join("Cargo.toml");
        let there = format!("file:///{}?v=1", page_path(&here.to_string_lossy()));
        assert_eq!(local_file(&there), here.canonicalize().ok());
        for bad in ["file://server/share/x", "file:////server/share/x", "file:///%5C%5Cserver/share", "file:///C:/no/such", "https://example.com/"] {
            assert_eq!(local_file(bad), None, "{bad}");
        }
    }
}
