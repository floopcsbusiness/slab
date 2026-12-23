//! Makes new wallpapers and adds things to them, in the format the original uses, so both programs can play them.
use engine::gfx::{Gpu, decode_gif, decode_photo, encode_png, shrink};
use engine::video::{From, Video};
use formats::Result;
use formats::json::{self, Value};
use formats::project::Kind;
use formats::source::safe_join;
use formats::tex;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Where the user's own wallpapers are kept.
pub fn place() -> PathBuf {
    crate::settings::home().join("wallpapers")
}

fn error(p: &Path) -> impl Fn(std::io::Error) -> String + '_ {
    move |e| format!("{}: {e}", p.display())
}

/// A name Windows allows for files and folders.
fn clean(s: &str) -> String {
    let s: String = s.chars().map(|c| if c.is_alphanumeric() || " -_".contains(c) { c } else { ' ' }).take(48).collect();
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    // Some words are devices.
    let reserved = ["con", "prn", "aux", "nul"].contains(&s.to_lowercase().as_str()) || s.len() == 4 && (s[..3].eq_ignore_ascii_case("com") || s[..3].eq_ignore_ascii_case("lpt"));
    if s.is_empty() || reserved { "wallpaper".into() } else { s }
}

pub fn stem(p: &Path) -> String {
    clean(&p.file_stem().unwrap_or_default().to_string_lossy())
}

/// Makes a folder that did not exist before.
fn fresh(title: &str) -> Result<PathBuf> {
    let (root, name) = (place(), clean(title));
    std::fs::create_dir_all(&root).map_err(error(&root))?;
    for n in 1..1000 {
        let dir = root.join(if n == 1 { name.clone() } else { format!("{name} {n}") });
        match std::fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(error(&dir)(e)),
        }
    }
    Err("too many wallpapers have this name".into())
}

/// Fills a new folder. It disappears again when something goes wrong.
fn new(title: &str, fill: impl FnOnce(&Path) -> Result<()>) -> Result<PathBuf> {
    let dir = fresh(title)?;
    match fill(&dir) {
        Ok(()) => Ok(dir),
        Err(e) => {
            let _ = std::fs::remove_dir_all(&dir);
            Err(e)
        }
    }
}

pub fn write_json(p: &Path, v: &Value) -> Result<()> {
    crate::settings::write(p, &serde_json::to_vec_pretty(v).map_err(|e| e.to_string())?)
}

fn project(dir: &Path, title: &str, kind: &str, file: &str) -> Result<()> {
    let scheme = json!({ "order": 0, "text": "ui_browse_properties_scheme_color", "type": "color", "value": "0 0 0" });
    let v = json!({ "title": title, "type": kind, "file": file, "preview": "preview.png", "description": "", "tags": [], "visibility": "private", "general": { "properties": { "schemecolor": scheme } } });
    write_json(&dir.join("project.json"), &v)
}

pub fn preview(dir: &Path, w: u32, h: u32, px: Vec<u8>) -> Result<()> {
    let (w, h, px) = shrink(w, h, px, 512);
    crate::settings::write(&dir.join("preview.png"), &encode_png(w, h, &px)?)
}

/// A picture as a texture file. Animations keep moving.
fn texture(bytes: &[u8]) -> Result<(Vec<u8>, [u32; 2])> {
    if bytes.starts_with(b"GIF8") {
        let frames = decode_gif(bytes, 16, 600).map_or(0, |g| g.2.len());
        if frames > 1 {
            // All frames wait in the graphics card, together at most about 380 MB.
            let most = (1e8 / frames as f64).sqrt().clamp(64.0, 4096.0) as u32;
            let (w, h, all) = decode_gif(bytes, most, 600)?;
            let files = all.iter().map(|f| encode_png(w, h, &f.0)).collect::<Result<Vec<_>>>()?;
            let times: Vec<f32> = all.iter().map(|f| f.1 as f32 / 1000.0).collect();
            return Ok((tex::wrap(&files, [w, h], &times), [w, h]));
        }
    }
    let p = decode_photo(bytes, |_| 1.0)?;
    let (w, h, px) = (p.w, p.h, p.rgba);
    let known = !p.turned && bytes.starts_with(&[0xFF, 0xD8]) || bytes.starts_with(b"\x89PNG");
    if known && w.max(h) <= 8192 {
        return Ok((tex::wrap(&[bytes.to_vec()], [w, h], &[]), [w, h]));
    }
    let (w, h, px) = shrink(w, h, px, 8192);
    Ok((tex::wrap(&[encode_png(w, h, &px)?], [w, h], &[]), [w, h]))
}

/// A name nothing in this folder has yet.
fn free(dir: &Path, name: &str, ending: &str) -> String {
    let taken = |n: &str| dir.join(format!("{n}.{ending}")).exists();
    std::iter::once(name.to_owned()).chain((2..).map(|i| format!("{name} {i}"))).find(|n| !taken(n)).unwrap_or_default()
}

/// Copies a picture into a wallpaper as a texture. Returns its name and size.
pub fn add_texture(dir: &Path, file: &Path) -> Result<(String, [u32; 2])> {
    let (t, size) = texture(&std::fs::read(file).map_err(error(file))?)?;
    let materials = dir.join("materials");
    let name = free(&materials, &stem(file), "tex");
    crate::settings::write(&materials.join(format!("{name}.tex")), &t)?;
    Ok((name, size))
}

/// Copies a picture into a wallpaper. Returns the file a layer refers to, and the size.
pub fn add_picture(dir: &Path, file: &Path) -> Result<(String, [u32; 2])> {
    let (name, size) = add_texture(dir, file)?;
    let materials = dir.join("materials");
    let pass = json!({ "blending": "translucent", "cullmode": "nocull", "depthtest": "disabled", "depthwrite": "disabled", "shader": "genericimage2", "textures": [name] });
    write_json(&materials.join(format!("{name}.json")), &json!({ "passes": [pass] }))?;
    write_json(&dir.join("models").join(format!("{name}.json")), &json!({ "autosize": true, "material": format!("materials/{name}.json") }))?;
    Ok((format!("models/{name}.json"), size))
}

/// Copies a sound into a wallpaper and returns what a layer calls it.
pub fn add_sound(dir: &Path, file: &Path) -> Result<String> {
    let ending = file.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    let sounds = dir.join("sounds");
    let name = format!("{}.{ending}", free(&sounds, &stem(file), &ending));
    std::fs::create_dir_all(&sounds).map_err(error(&sounds))?;
    std::fs::copy(file, sounds.join(&name)).map_err(error(file))?;
    Ok(format!("sounds/{name}"))
}

fn empty_scene([w, h]: [u32; 2]) -> Value {
    json!({
        "camera": { "center": "0 0 0", "eye": "0 0 1", "up": "0 1 0" },
        "general": {
            "ambientcolor": "0.3 0.3 0.3", "skylightcolor": "0.3 0.3 0.3", "clearcolor": "0 0 0", "clearenabled": true,
            "bloom": false, "bloomstrength": 2.0, "bloomthreshold": 0.65, "camerafade": true, "camerapreview": true,
            "cameraparallax": false, "cameraparallaxamount": 0.5, "cameraparallaxdelay": 0.1, "cameraparallaxmouseinfluence": 0.5,
            "camerashake": false, "camerashakeamplitude": 0.5, "camerashakeroughness": 1.0, "camerashakespeed": 3.0,
            "fov": 50.0, "nearz": 0.01, "farz": 10000.0, "zoom": 1.0, "hdr": false, "orthogonalprojection": { "width": w, "height": h }
        },
        "objects": [],
        "version": 1
    })
}

/// Adds a layer with everything a layer usually has, on top of the others. Returns its number.
pub fn add_layer(scene: &mut Value, name: &str, more: Value) -> i64 {
    let id = next_id(scene);
    let p = &scene["general"]["orthogonalprojection"];
    let half = |k: &str, d: f64| json::num(&p[k]).unwrap_or(d) / 2.0;
    let mut o = json!({
        "id": id, "name": name, "origin": format!("{:.3} {:.3} 0", half("width", 1920.0), half("height", 1080.0)), "angles": "0 0 0", "scale": "1 1 1",
        "visible": true, "parallaxDepth": "1 1", "locktransforms": false
    });
    for (k, v) in more.as_object().into_iter().flatten() {
        o[k] = v.clone();
    }
    if !scene["objects"].is_array() {
        scene["objects"] = json!([]);
    }
    scene["objects"].as_array_mut().into_iter().for_each(|a| a.push(o.clone()));
    id
}

pub fn picture_layer(model: &str, [w, h]: [u32; 2], scale: f64) -> Value {
    json!({ "image": model, "size": format!("{w} {h}"), "scale": format!("{scale:.5} {scale:.5} 1"), "alpha": 1.0, "brightness": 1.0, "color": "1 1 1", "colorBlendMode": 0, "copybackground": true, "solid": true })
}

/// One more than the highest number in use, also by effects.
pub fn next_id(v: &Value) -> i64 {
    fn most(v: &Value) -> i64 {
        match v {
            Value::Object(o) => o.iter().map(|(k, v)| if k == "id" { json::num(v).unwrap_or(0.0) as i64 } else { most(v) }).max().unwrap_or(0),
            Value::Array(a) => a.iter().map(most).max().unwrap_or(0),
            _ => 0,
        }
    }
    most(v) + 1
}

fn from_picture(file: &Path) -> Result<PathBuf> {
    let title = stem(file);
    new(&title, |dir| {
        let (model, size) = add_picture(dir, file)?;
        let mut scene = empty_scene(size);
        add_layer(&mut scene, &title, picture_layer(&model, size, 1.0));
        write_json(&dir.join("scene.json"), &scene)?;
        let p = decode_photo(&std::fs::read(file).map_err(error(file))?, |[w, h]| 512.0 / w.max(h) as f32)?;
        preview(dir, p.w, p.h, p.rgba)?;
        project(dir, &title, "scene", "scene.json")
    })
}

/// The first picture of a video.
fn first_frame(file: &Path) -> Result<(u32, u32, Vec<u8>)> {
    let gpu = Gpu::new()?;
    let v = Video::open(&gpu, From::File(file), false)?;
    v.play(true);
    let t = Instant::now();
    while !v.update(&gpu)? {
        if t.elapsed() > Duration::from_secs(8) {
            return Err("Windows cannot play this video".into());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let t = v.target().ok_or("the video has no picture")?;
    Ok((t.w, t.h, gpu.read(t)?))
}

fn from_film(file: &Path) -> Result<PathBuf> {
    let title = stem(file);
    // Also finds out whether it can be played at all, before gigabytes are copied.
    let (w, h, px) = first_frame(file)?;
    new(&title, |dir| {
        let name = format!("{title}.{}", file.extension().unwrap_or_default().to_string_lossy().to_lowercase());
        std::fs::copy(file, dir.join(&name)).map_err(error(file))?;
        preview(dir, w, h, px)?;
        project(dir, &title, "video", &name)
    })
}

fn files_in(dir: &Path, out: &mut Vec<PathBuf>, size: &mut u64) -> Result<()> {
    for e in std::fs::read_dir(dir).map_err(error(dir))?.flatten() {
        let (p, m) = (e.path(), e.metadata().map_err(|e| e.to_string())?);
        if m.is_dir() {
            files_in(&p, out, size)?;
        } else if m.is_file() {
            *size += m.len();
            out.push(p);
        }
        if out.len() > 3000 || *size > 1 << 30 {
            return Err("there is too much next to this page. Put it in a folder of its own first".into());
        }
    }
    Ok(())
}

fn copy_all(from: &Path, to: &Path, skip: impl Fn(&Path) -> bool) -> Result<()> {
    let (mut all, mut size) = (Vec::new(), 0);
    files_in(from, &mut all, &mut size)?;
    for p in all.iter().filter(|p| !skip(p)) {
        let t = to.join(p.strip_prefix(from).map_err(|e| e.to_string())?);
        t.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::copy(p, &t)).map_err(error(p))?;
    }
    Ok(())
}

/// A web page brings everything in its folder along.
fn from_page(file: &Path) -> Result<PathBuf> {
    let (home, name) = (file.parent().ok_or("no folder")?, file.file_name().unwrap_or_default().to_string_lossy().into_owned());
    let title = if stem(file).eq_ignore_ascii_case("index") { clean(&home.file_name().unwrap_or_default().to_string_lossy()) } else { stem(file) };
    if place().starts_with(home) {
        return Err("put the page in a folder of its own first".into());
    }
    new(&title, |dir| {
        copy_all(home, dir, |_| false)?;
        project(dir, &title, "web", &name)
    })
}

pub fn from_address(url: &str) -> Result<PathBuf> {
    let url = if url.contains("://") { url.to_owned() } else { format!("https://{url}") };
    let host = url.strip_prefix("https://").or(url.strip_prefix("http://")).and_then(|r| r.split(['/', '?', '#']).next()).filter(|h| h.contains('.') && !h.contains(char::is_whitespace));
    let host = host.ok_or("that is not a web address")?.to_owned();
    new(&host, |dir| project(dir, &host, "web", &url))
}

pub fn empty(size: [u32; 2]) -> Result<PathBuf> {
    new("New wallpaper", |dir| {
        write_json(&dir.join("scene.json"), &empty_scene(size))?;
        project(dir, "New wallpaper", "scene", "scene.json")
    })
}

pub fn is_picture(p: &Path) -> bool {
    p.extension().is_some_and(|e| ["png", "jpg", "jpeg", "gif", "bmp", "webp", "tif", "tiff"].contains(&e.to_string_lossy().to_lowercase().as_str()))
}

pub fn is_sound(p: &Path) -> bool {
    p.extension().is_some_and(|e| ["mp3", "ogg", "wav", "flac"].contains(&e.to_string_lossy().to_lowercase().as_str()))
}

/// Makes a wallpaper out of whatever this file is.
pub fn from_file(file: &Path) -> Result<PathBuf> {
    match Kind::of_file(&file.to_string_lossy()) {
        Some(Kind::Video) => from_film(file),
        Some(Kind::Web) => from_page(file),
        _ if is_picture(file) => from_picture(file),
        _ => Err("use a picture, a video or a web page".into()),
    }
}

/// Copies a wallpaper from somewhere else, so that the original stays as it is.
pub fn copy(from: &Path) -> Result<PathBuf> {
    let mut v = json::parse(&std::fs::read(from.join("project.json")).map_err(error(from))?)?;
    let title = v["title"].as_str().unwrap_or("wallpaper").to_owned();
    new(&title, |dir| {
        // The packed scene would hide the files that get edited.
        let loose = from.join("scene.json").is_file();
        copy_all(from, dir, |p| loose && p.extension().is_some_and(|e| e == "pkg"))?;
        v["title"] = format!("{title} (copy)").into();
        // It is not the one in the Workshop any more.
        v.as_object_mut().into_iter().for_each(|o| _ = o.remove("workshopid"));
        write_json(&dir.join("project.json"), &v)
    })
}

/// Layers the original brings along ready to use, like snow or a clock.
#[derive(Clone)]
pub struct Ready {
    pub title: String,
    folder: PathBuf,
    objects: Vec<Value>,
    needs: Vec<String>,
}

pub fn ready_made(assets: &Path, words: &dyn Fn(&str) -> String) -> Vec<Ready> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(assets.join("presets")).into_iter().flatten().flatten() {
        let Some(v) = std::fs::read(e.path().join("preset.json")).ok().and_then(|b| json::parse(&b).ok()) else { continue };
        let Some(name) = v["name"].as_str().filter(|_| v["tag"] == "scene2d") else { continue };
        let labels = &v["options"]["droplistOptions"];
        for (i, one) in v["variants"].as_array().into_iter().flatten().enumerate() {
            let list = |k: &str| one[k].as_array().cloned().unwrap_or_default();
            let variant = labels[i]["label"].as_str().map(|l| format!(": {}", words(l))).unwrap_or_default();
            out.push(Ready { title: format!("{}{variant}", words(name)), folder: e.path(), objects: list("objects"), needs: list("dependencies").iter().filter_map(|d| d.as_str().map(str::to_owned)).collect() });
        }
    }
    out.retain(|r| !r.objects.is_empty());
    out.sort_by(|a, b| a.title.cmp(&b.title));
    out
}

impl Ready {
    /// Adds its layers and copies the files they need. Returns the number of the last one.
    pub fn add(&self, dir: &Path, scene: &mut Value) -> Result<i64> {
        for n in &self.needs {
            if let (Some(a), Some(b)) = (safe_join(&self.folder, n).filter(|a| a.is_file()), safe_join(dir, n).filter(|b| !b.exists())) {
                b.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::copy(&a, &b)).map_err(error(&a))?;
            }
        }
        let mut last = 0;
        for o in &self.objects {
            let mut o = o.clone();
            // The place it had in its own little scene means nothing here.
            o.as_object_mut().into_iter().for_each(|m| ["origin", "id"].iter().for_each(|k| _ = m.shift_remove(*k)));
            let name = o["name"].as_str().unwrap_or(&self.title).to_owned();
            last = add_layer(scene, &name, o);
        }
        Ok(last)
    }
}

/// Effects that come with the original: name and file.
pub fn effects(assets: &Path, words: &dyn Fn(&str) -> String) -> Vec<(String, String)> {
    let mut out: Vec<_> = std::fs::read_dir(assets.join("effects"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let folder = e.file_name().to_string_lossy().into_owned();
            let v = json::parse(&std::fs::read(e.path().join("effect.json")).ok()?).ok()?;
            (!folder.starts_with('_')).then(|| (words(v["name"].as_str().unwrap_or(&folder)), format!("effects/{folder}/effect.json")))
        })
        .collect();
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_windows_allows() {
        assert_eq!(clean("a/b:c?  d"), "a b c d");
        assert_eq!(clean("CON"), "wallpaper");
        assert_eq!(clean("Com1"), "wallpaper");
        assert_eq!(clean("..\\.."), "wallpaper");
        assert_eq!(clean("夜 - 2"), "夜 - 2");
    }

    #[test]
    fn layers_get_new_numbers() {
        let mut s = empty_scene([200, 100]);
        let a = add_layer(&mut s, "a", picture_layer("models/a.json", [10, 10], 0.5));
        s["objects"][0]["effects"] = json!([{ "id": 40, "passes": [{ "id": 41 }] }]);
        let b = add_layer(&mut s, "b", json!({ "origin": "1 2 3" }));
        assert_eq!((a, b, s["objects"][0]["origin"].as_str(), s["objects"][1]["origin"].as_str()), (1, 42, Some("100.000 50.000 0"), Some("1 2 3")));
    }

    #[test]
    fn a_picture_becomes_a_texture() {
        let png = encode_png(3, 2, &[200; 24]).unwrap();
        let (t, size) = texture(&png).unwrap();
        assert_eq!((size, &tex::Tex::parse(&t).unwrap().images[0][0].bytes().unwrap()[..]), ([3, 2], &png[..]));
        assert!(texture(b"nothing").is_err());
    }
}
