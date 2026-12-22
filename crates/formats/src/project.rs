use crate::json::{self, Map, Value};
use crate::source::safe_join;
use crate::{Result, steam};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Scene,
    Video,
    Web,
    Application,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Scene => "SCENE",
            Self::Video => "VIDEO",
            Self::Web => "WEB",
            Self::Application => "APP",
        }
    }

    /// Guesses the type from the file a wallpaper starts with.
    pub fn of_file(name: &str) -> Option<Self> {
        match name.rsplit_once('.')?.1.to_lowercase().as_str() {
            "json" | "pkg" => Some(Self::Scene),
            "mp4" | "webm" | "mkv" | "mov" | "avi" | "wmv" | "m4v" => Some(Self::Video),
            "html" | "htm" => Some(Self::Web),
            _ => None,
        }
    }
}

/// A wallpaper folder, described by its `project.json`.
#[derive(Clone, Debug)]
pub struct Project {
    /// Folder name; the Workshop id for subscribed wallpapers.
    pub id: String,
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

    /// The file to play, for video and web wallpapers.
    pub fn entry(&self) -> Option<PathBuf> {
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
