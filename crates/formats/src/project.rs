use crate::json::{self, Map, Value};
use crate::source::safe_join;
use crate::{Result, steam};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Scene,
    Video,
    Web,
    /// A still picture: a file of its own, without a folder and a `project.json`.
    Picture,
    Application,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Scene => "SCENE",
            Self::Video => "VIDEO",
            Self::Web => "WEB",
            Self::Picture => "PICTURE",
            Self::Application => "APP",
        }
    }

    /// Guesses the type from the file a wallpaper starts with.
    pub fn of_file(name: &str) -> Option<Self> {
        match name.rsplit_once('.')?.1.to_lowercase().as_str() {
            "json" | "pkg" => Some(Self::Scene),
            "mp4" | "webm" | "mkv" | "mov" | "avi" | "wmv" | "m4v" => Some(Self::Video),
            "html" | "htm" => Some(Self::Web),
            "png" | "jpg" | "jpeg" => Some(Self::Picture),
            _ => None,
        }
    }
}

/// A wallpaper folder, described by its `project.json`, or a single picture.
#[derive(Clone, Debug)]
pub struct Project {
    /// Folder name; the Workshop id for subscribed wallpapers.
    pub id: String,
    /// Its folder. For a single picture the file itself.
    pub dir: PathBuf,
    /// Folder that holds the files to play. Differs from `dir` only for presets.
    pub content: PathBuf,
    pub kind: Kind,
    pub preset: bool,
    pub title: String,
    pub description: String,
    pub file: String,
    pub preview: Option<PathBuf>,
    pub tags: Vec<String>,
    pub rating: String,
    /// `general.properties`, with preset values already applied.
    pub properties: Map<String, Value>,
    pub audio: bool,
}

impl Project {
    pub fn load(dir: &Path) -> Result<Self> {
        if Kind::of_file(&dir.to_string_lossy()) == Some(Kind::Picture) && !dir.is_dir() {
            return if dir.is_file() { Ok(Self::picture(dir)) } else { Err("the picture is not there".into()) };
        }
        let v = read(dir)?;
        let id = dir.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let text = |k: &str| v[k].as_str().unwrap_or_default().trim().to_owned();
        let kind = v["type"].as_str().map(str::to_lowercase);
        let dependency = v.get("dependency").map(|d| d.as_str().map(str::to_owned).unwrap_or(d.to_string()));
        let (base, content, preset) = match (&kind, dependency) {
            (None, Some(d)) => {
                let content = dir.parent().and_then(|p| safe_join(p, &d)).ok_or("bad preset dependency")?;
                (read(&content).map_err(|_| format!("needs wallpaper {d}, which is not installed"))?, content, true)
            }
            _ => (v.clone(), dir.to_path_buf(), false),
        };
        let kind = match base["type"].as_str().map(str::to_lowercase).as_deref() {
            Some("scene") => Kind::Scene,
            Some("video") => Kind::Video,
            Some("web") => Kind::Web,
            Some("application") => Kind::Application,
            // Projects saved by older editors may leave the type out.
            None => Kind::of_file(base["file"].as_str().unwrap_or_default()).ok_or("not a wallpaper")?,
            other => return Err(format!("unknown wallpaper type {other:?}")),
        };
        let mut properties = base["general"]["properties"].as_object().cloned().unwrap_or_default();
        if let (true, Some(p)) = (preset, v["preset"].as_object()) {
            for (k, val) in p {
                match properties.get_mut(k).and_then(Value::as_object_mut) {
                    Some(o) => _ = o.insert("value".into(), val.clone()),
                    None => _ = properties.insert(k.clone(), serde_json::json!({ "value": val, "type": "hidden" })),
                }
            }
        }
        Ok(Self {
            title: Some(text("title")).filter(|t| !t.is_empty()).unwrap_or(id.clone()),
            description: text("description"),
            file: base["file"].as_str().unwrap_or_default().to_owned(),
            preview: v["preview"].as_str().and_then(|p| safe_join(dir, p)).filter(|p| p.is_file()),
            tags: v["tags"].as_array().into_iter().flatten().filter_map(|t| t.as_str().map(str::to_owned)).collect(),
            rating: Some(text("contentrating")).filter(|r| !r.is_empty()).unwrap_or("Everyone".into()),
            audio: json::boolean(&base["general"]["supportsaudioprocessing"]).unwrap_or(false),
            id,
            dir: dir.into(),
            content,
            kind,
            preset,
            properties,
        })
    }

    /// A picture file as a wallpaper.
    fn picture(file: &Path) -> Self {
        let name = |s: Option<&std::ffi::OsStr>| s.unwrap_or_default().to_string_lossy().into_owned();
        Self {
            id: name(file.file_name()),
            dir: file.into(),
            content: file.parent().unwrap_or(file).into(),
            kind: Kind::Picture,
            preset: false,
            title: name(file.file_stem()),
            description: String::new(),
            file: name(file.file_name()),
            preview: Some(file.into()),
            tags: Vec::new(),
            rating: "Everyone".into(),
            properties: Map::new(),
            audio: false,
        }
    }

    /// Whether this is only a file, without a folder of its own.
    pub fn is_single(&self) -> bool {
        self.kind == Kind::Picture && self.preview.as_ref() == Some(&self.dir)
    }

    /// The file to play, for video and web wallpapers and pictures.
    pub fn entry(&self) -> Option<PathBuf> {
        if self.is_single() {
            return Some(self.dir.clone()).filter(|p| p.is_file());
        }
        safe_join(&self.content, &self.file).filter(|p| p.is_file())
    }

    pub fn is_workshop(&self) -> bool {
        self.dir.parent().is_some_and(|p| p.ends_with(steam::WE_APP))
    }
}

fn read(dir: &Path) -> Result<Value> {
    let p = dir.join("project.json");
    json::parse(&std::fs::read(&p).map_err(|e| format!("{}: {e}", p.display()))?)
}

/// Every wallpaper below `roots`, plus the folders that could not be read and why.
pub fn scan(roots: &[PathBuf]) -> (Vec<Project>, Vec<(PathBuf, String)>) {
    let (mut ok, mut bad) = (Vec::new(), Vec::new());
    for root in roots {
        for e in std::fs::read_dir(root).into_iter().flatten().flatten() {
            let dir = e.path();
            if !dir.join("project.json").is_file() {
                continue;
            }
            match Project::load(&dir) {
                Ok(p) => ok.push(p),
                Err(e) => bad.push((dir, e)),
            }
        }
    }
    (ok, bad)
}

/// Every picture below `root`, however deep. Wallpaper folders in there count as such.
pub fn scan_pictures(root: &Path) -> (Vec<Project>, Vec<(PathBuf, String)>) {
    let (mut ok, mut bad) = (Vec::new(), Vec::new());
    // Links are not followed, so this ends; the depth is only for safety.
    let mut dirs = vec![(root.to_path_buf(), 0)];
    while let Some((dir, depth)) = dirs.pop() {
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let (Ok(m), path) = (e.metadata(), e.path()) else { continue };
            let hidden = m.file_attributes() & 2 != 0 || e.file_name().to_string_lossy().starts_with(['.', '$']);
            if hidden || m.is_symlink() {
                continue;
            }
            if m.is_dir() && path.join("project.json").is_file() {
                match Project::load(&path) {
                    Ok(p) => ok.push(p),
                    Err(e) => bad.push((path, e)),
                }
            } else if m.is_dir() && depth < 16 {
                dirs.push((path, depth + 1));
            // An empty file is one that is only beginning to arrive.
            } else if m.is_file() && m.len() > 0 && Kind::of_file(&path.to_string_lossy()) == Some(Kind::Picture) {
                ok.push(Project::picture(&path));
            }
        }
    }
    (ok, bad)
}

/// Whether a property should be shown, given its `condition` (a small JavaScript-like expression).
pub fn condition(expr: &str, get: &dyn Fn(&str) -> Option<Value>) -> bool {
    Cond { t: tokens(expr), i: 0, get }.or().map(|v| truthy(&v)).unwrap_or(true)
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Null => false,
        _ => true,
    }
}

fn tokens(s: &str) -> Vec<String> {
    let c: Vec<char> = s.chars().collect();
    let (mut i, mut out) = (0, Vec::new());
    while i < c.len() {
        let start = i;
        if c[i].is_whitespace() {
            i += 1;
            continue;
        } else if c[i] == '"' || c[i] == '\'' {
            let q = c[i];
            i += 1;
            while i < c.len() && c[i] != q {
                i += 1;
            }
            out.push(format!("\"{}", c[start + 1..i].iter().collect::<String>()));
            i += 1;
            continue;
        } else if c[i].is_alphanumeric() || c[i] == '_' || c[i] == '.' || c[i] == '$' {
            while i < c.len() && (c[i].is_alphanumeric() || matches!(c[i], '_' | '.' | '$')) {
                i += 1;
            }
        } else {
            i += 1;
            while i < c.len() && matches!(c[i], '=' | '&' | '|') && !matches!(c[start], '(' | ')') {
                i += 1;
            }
        }
        out.push(c[start..i].iter().collect());
    }
    out
}

struct Cond<'a> {
    t: Vec<String>,
    i: usize,
    get: &'a dyn Fn(&str) -> Option<Value>,
}

impl Cond<'_> {
    fn eat(&mut self, ops: &[&str]) -> Option<String> {
        let t = self.t.get(self.i).filter(|t| ops.contains(&t.as_str()))?.clone();
        self.i += 1;
        Some(t)
    }
    fn or(&mut self) -> Option<Value> {
        let mut a = self.and()?;
        while self.eat(&["||"]).is_some() {
            let b = self.and()?;
            a = (truthy(&a) || truthy(&b)).into();
        }
        Some(a)
    }
    fn and(&mut self) -> Option<Value> {
        let mut a = self.cmp()?;
        while self.eat(&["&&"]).is_some() {
            let b = self.cmp()?;
            a = (truthy(&a) && truthy(&b)).into();
        }
        Some(a)
    }
    fn cmp(&mut self) -> Option<Value> {
        let a = self.atom()?;
        let Some(op) = self.eat(&["==", "===", "!=", "!==", ">", "<", ">=", "<="]) else { return Some(a) };
        let b = self.atom()?;
        let same = match (json::num(&a), json::num(&b)) {
            (Some(x), Some(y)) => x == y,
            _ => a == b,
        };
        let (x, y) = (json::num(&a).unwrap_or(f64::NAN), json::num(&b).unwrap_or(f64::NAN));
        Some(
            match op.as_str() {
                "==" | "===" => same,
                "!=" | "!==" => !same,
                ">" => x > y,
                "<" => x < y,
                ">=" => x >= y,
                _ => x <= y,
            }
            .into(),
        )
    }
    fn atom(&mut self) -> Option<Value> {
        if self.eat(&["!"]).is_some() {
            return Some((!truthy(&self.atom()?)).into());
        }
        if self.eat(&["("]).is_some() {
            let v = self.or()?;
            self.eat(&[")"]);
            return Some(v);
        }
        let t = self.t.get(self.i)?.clone();
        self.i += 1;
        Some(match t.as_str() {
            "true" => true.into(),
            "false" => false.into(),
            s if s.starts_with('"') => s[1..].into(),
            s => match s.parse::<f64>() {
                Ok(n) => n.into(),
                Err(_) => (self.get)(s.strip_suffix(".value").unwrap_or(s)).unwrap_or(Value::Null),
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_in_folders() {
        let root = std::env::temp_dir().join(format!("slab-pictures-{}", std::process::id()));
        let put = |name: &str, bytes: &[u8]| {
            let p = root.join(name);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, bytes).unwrap();
        };
        for name in ["a.PNG", "夜 – ночь.jpg", "Nature/Forest/b.v2.jpeg", "notes.txt", ".hidden.png", "real/preview.jpg"] {
            put(name, b"x");
        }
        put("arriving.png", b"");
        put("real/project.json", br#"{"type":"video","file":"a.mp4","title":"Real"}"#);
        std::fs::create_dir_all(root.join("folder.png")).unwrap();
        let (mut ok, bad) = scan_pictures(&root);
        ok.sort_by(|a, b| a.title.cmp(&b.title));
        assert_eq!(ok.iter().map(|p| (p.title.as_str(), p.kind)).collect::<Vec<_>>(), [("Real", Kind::Video), ("a", Kind::Picture), ("b.v2", Kind::Picture), ("夜 – ночь", Kind::Picture)]);
        assert!(bad.is_empty() && ok[1].is_single() && !ok[0].is_single());
        assert_eq!(Project::load(&ok[3].dir).unwrap().entry(), Some(ok[3].dir.clone()));
        std::fs::remove_dir_all(&root).unwrap();
        assert!(Project::load(&ok[3].dir).is_err() && scan_pictures(&root).0.is_empty());
    }

    #[test]
    fn conditions() {
        let get = |k: &str| match k {
            "on" => Some(true.into()),
            "mode" => Some("2".into()),
            _ => None,
        };
        for (e, want) in [
            ("on.value", true),
            ("!on.value", false),
            ("mode.value == 2 && on.value", true),
            ("mode.value === '1' || mode.value=='2'", true),
            ("(on.value == false) || mode.value > 5", false),
            ("missing.value", false),
            ("", true),
        ] {
            assert_eq!(condition(e, &get), want, "{e}");
        }
    }
}
