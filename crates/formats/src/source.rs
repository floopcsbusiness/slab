use crate::pkg::Package;
use crate::{Result, json};
use std::path::{Component, Path, PathBuf};

/// Where a wallpaper's files come from: its package, then its folder, then the shared asset folder.
pub struct Source {
    pub dir: PathBuf,
    package: Option<Package>,
    shared: Vec<PathBuf>,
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
        Ok(Self { dir: dir.into(), package: pkg.map(|p| Package::open(&p)).transpose()?, shared: shared.to_vec() })
    }

    pub fn read(&self, name: &str) -> Option<Vec<u8>> {
        if let Some(b) = self.package.as_ref().and_then(|p| p.read(name)) {
            return Some(b);
        }
        std::iter::once(&self.dir).chain(&self.shared).find_map(|r| std::fs::read(safe_join(r, name)?).ok())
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
