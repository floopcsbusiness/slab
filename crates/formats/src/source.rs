use crate::pkg::{Package, Stream};
use crate::{Result, json};
use std::cell::RefCell;
use std::path::{Component, Path, PathBuf};

/// Where a wallpaper's files come from: its package, then its folder, then the shared asset folder.
pub struct Source {
    pub dir: PathBuf,
    package: Option<Package>,
    shared: Vec<PathBuf>,
    /// Folders of shared effects in use, which carry their own shaders and materials.
    extra: RefCell<Vec<PathBuf>>,
    /// A file with changes that are not saved yet.
    draft: Option<(String, Vec<u8>)>,
}

/// Joins a wallpaper-supplied path, refusing anything that could leave `root`.
pub fn safe_join(root: &Path, name: &str) -> Option<PathBuf> {
    let name = name.trim();
    let rel = Path::new(name);
    let clean = !name.contains(':') && rel.components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
    (clean && !name.is_empty()).then(|| root.join(rel))
}

impl Source {
    pub fn open(dir: &Path, shared: &[PathBuf]) -> Result<Self> {
        let pkg = dir.join("scene.pkg");
        let pkg = if pkg.is_file() { Some(pkg) } else { Some(dir.join("gifscene.pkg")).filter(|p| p.is_file()) };
        Ok(Self { dir: dir.into(), package: pkg.map(|p| Package::open(&p)).transpose()?, shared: shared.to_vec(), extra: Default::default(), draft: None })
    }

    /// Uses these contents instead of what the file says.
    pub fn with_draft(mut self, name: &str, text: Vec<u8>) -> Self {
        self.draft = Some((name.into(), text));
        self
    }

    pub fn read(&self, name: &str) -> Option<Vec<u8>> {
        if let Some((_, b)) = self.draft.as_ref().filter(|d| d.0 == name) {
            return Some(b.clone());
        }
        if let Some(b) = self.package.as_ref().and_then(|p| p.read(name)) {
            return Some(b);
        }
        std::iter::once(&self.dir).chain(&self.shared).chain(self.extra.borrow().iter()).find_map(|r| std::fs::read(safe_join(r, name)?).ok())
    }

    /// Like `read`, for files that are too long to load at once.
    pub fn stream(&self, name: &str) -> Option<Stream> {
        let packed = self.package.as_ref().and_then(|p| p.stream(name));
        packed.or_else(|| std::iter::once(&self.dir).chain(&self.shared).find_map(|r| Stream::open(&safe_join(r, name)?).ok()))
    }

    /// Also looks for files inside this folder of the shared assets from now on.
    pub fn also(&self, folder: &str) {
        for dir in self.shared.iter().filter_map(|r| safe_join(r, folder)).filter(|d| d.is_dir()) {
            let mut extra = self.extra.borrow_mut();
            if !extra.contains(&dir) {
                extra.push(dir);
            }
        }
    }

    /// Like `read`, but never falls back to the shared assets.
    pub fn owns(&self, name: &str) -> bool {
        self.package.as_ref().is_some_and(|p| p.contains(name)) || safe_join(&self.dir, name).is_some_and(|p| p.is_file())
    }

    pub fn json(&self, name: &str) -> Result<json::Value> {
        let b = self.read(name).ok_or_else(|| format!("missing file {name}"))?;
        json::parse(&b).map_err(|e| format!("{name}: {e}"))
    }

    pub fn names(&self) -> Vec<String> {
        self.package.iter().flat_map(|p| p.names().map(str::to_owned)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_cannot_escape() {
        let r = Path::new("C:/w");
        for bad in ["../x", "a/../../x", "C:/x", "/x", "\\\\srv\\x", "a:stream", ""] {
            assert!(safe_join(r, bad).is_none(), "{bad}");
        }
        assert_eq!(safe_join(r, "materials/a.tex").unwrap(), r.join("materials/a.tex"));
    }
}
