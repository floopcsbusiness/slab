use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub const WE_APP: &str = "431960";

#[derive(Debug, Default)]
pub struct Vdf {
    pub text: String,
    pub children: Vec<(String, Vdf)>,
}

impl Vdf {
    pub fn parse(s: &str) -> Vdf {
        let mut tokens = Vec::new();
        let mut it = s.chars().peekable();
        while let Some(c) = it.next() {
            match c {
                '"' => {
                    let mut t = String::new();
                    while let Some(c) = it.next() {
                        match c {
                            '\\' => t.extend(it.next()),
                            '"' => break,
                            c => t.push(c),
                        }
                    }
                    tokens.push(Some(t));
                }
                '{' => tokens.push(None),
                '}' => tokens.push(Some("\0}".into())),
                _ => {}
            }
        }
        let mut stack = vec![Vdf::default()];
        let mut names = Vec::new();
        let mut key: Option<String> = None;
        for t in tokens {
            match (t, key.take()) {
                (None, k) => {
                    names.push(k.unwrap_or_default());
                    stack.push(Vdf::default());
                }
                (Some(t), _) if t == "\0}" => {
                    if stack.len() > 1 {
                        let done = stack.pop().unwrap();
                        stack.last_mut().unwrap().children.push((names.pop().unwrap_or_default(), done));
                    }
                }
                (Some(t), None) => key = Some(t),
                (Some(t), Some(k)) => stack.last_mut().unwrap().children.push((k, Vdf { text: t, children: vec![] })),
            }
        }
        stack.swap_remove(0)
    }
    pub fn get(&self, key: &str) -> Option<&Vdf> {
        self.children.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v)
    }
}

/// The Steam folders that matter to us.
#[derive(Clone, Debug, Default)]
pub struct Library {
    /// `steamapps/workshop/content/431960`, one per Steam library that has it.
    pub workshop: Vec<PathBuf>,
    /// The Wallpaper Engine install folder.
    pub engine: Option<PathBuf>,
    manifests: Vec<PathBuf>,
}

impl Library {
    pub fn locate(steam: &Path) -> Self {
        let mut roots = vec![steam.to_path_buf()];
        if let Ok(s) = std::fs::read_to_string(steam.join("steamapps/libraryfolders.vdf")) {
            let v = Vdf::parse(&s);
            for (_, f) in v.get("libraryfolders").map(|v| &v.children[..]).unwrap_or_default() {
                roots.extend(f.get("path").map(|p| PathBuf::from(&p.text)));
            }
        }
        roots = roots.iter().map(|r| std::fs::canonicalize(r).map(plain).unwrap_or(r.clone())).collect();
        roots.sort();
        roots.dedup();
        let mut lib = Library::default();
        for r in roots {
            let apps = r.join("steamapps");
            let we = apps.join("common/wallpaper_engine");
            if lib.engine.is_none() && we.join("assets/shaders").is_dir() {
                lib.engine = Some(we);
            }
            let w = apps.join("workshop/content").join(WE_APP);
            if w.is_dir() {
                lib.workshop.push(w);
            }
            lib.manifests.push(apps.join("workshop").join(format!("appworkshop_{WE_APP}.acf")));
        }
        lib
    }

    pub fn assets(&self) -> Option<PathBuf> {
        self.engine.as_ref().map(|e| e.join("assets"))
    }

    /// Folders whose direct children are wallpapers.
    pub fn wallpaper_roots(&self) -> Vec<PathBuf> {
        let mut v = self.workshop.clone();
        if let Some(e) = &self.engine {
            v.push(e.join("projects/myprojects"));
            v.push(e.join("projects/defaultprojects"));
        }
        v
    }

    /// Workshop id to last-update time (Unix seconds).
    pub fn updated(&self) -> HashMap<String, i64> {
        let mut out = HashMap::new();
        for m in &self.manifests {
            let Ok(s) = std::fs::read_to_string(m) else { continue };
            let v = Vdf::parse(&s);
            let items = v.get("AppWorkshop").and_then(|a| a.get("WorkshopItemsInstalled"));
            for (id, i) in items.map(|i| &i.children[..]).unwrap_or_default() {
                out.insert(id.clone(), i.get("timeupdated").and_then(|t| t.text.parse().ok()).unwrap_or(0));
            }
        }
        out
    }
}

/// `canonicalize` returns `\\?\C:\...`, which some Windows components reject.
pub fn plain(p: PathBuf) -> PathBuf {
    p.to_str().and_then(|s| s.strip_prefix(r"\\?\")).filter(|s| !s.starts_with("UNC")).map(PathBuf::from).unwrap_or(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vdf_nesting_and_escapes() {
        let v = Vdf::parse("\"libraryfolders\"\n{\n \"0\"\n {\n  \"path\" \"C:\\\\Steam\"\n \"apps\" { \"1\" \"2\" }\n }\n}");
        let f = v.get("LibraryFolders").unwrap().get("0").unwrap();
        assert_eq!(f.get("path").unwrap().text, "C:\\Steam");
        assert_eq!(f.get("apps").unwrap().get("1").unwrap().text, "2");
        Vdf::parse("} } { \"a");
    }
}
