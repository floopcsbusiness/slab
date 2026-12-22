use crate::Result;
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::os::windows::fs::FileExt;
use std::path::Path;

/// A `scene.pkg` archive. Only the index is kept in memory; entries are read on demand.
pub struct Package {
    file: File,
    entries: HashMap<String, (u64, usize)>,
}

/// Part of a file, read piece by piece.
pub struct Stream {
    file: File,
    start: u64,
    len: u64,
    at: u64,
}

impl Stream {
    pub fn open(path: &Path) -> std::io::Result<Self> {
        let file = File::open(path)?;
        Ok(Self { len: file.metadata()?.len(), file, start: 0, at: 0 })
    }

    pub fn len(&self) -> u64 {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = (buf.len() as u64).min(self.len.saturating_sub(self.at)) as usize;
        let n = if n == 0 { 0 } else { self.file.seek_read(&mut buf[..n], self.start + self.at)? };
        self.at += n as u64;
        Ok(n)
    }
}

impl Seek for Stream {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        let at = match to {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::Current(n) => self.at.checked_add_signed(n),
            SeekFrom::End(n) => self.len.checked_add_signed(n),
        };
        self.at = at.ok_or(std::io::ErrorKind::InvalidInput)?;
        Ok(self.at)
    }
}

/// Case-insensitive, forward-slash form used to look up archive entries.
pub fn normalize(name: &str) -> String {
    name.trim().replace('\\', "/").to_lowercase()
}

impl Package {
    pub fn open(path: &Path) -> Result<Self> {
        let err = |e: std::io::Error| format!("{}: {e}", path.display());
        let file = File::open(path).map_err(err)?;
        let len = file.metadata().map_err(err)?.len();
        let mut r = std::io::BufReader::new(&file);
        let mut pos = 0u64;
        let u32_ = |pos: &mut u64, r: &mut dyn Read| -> Result<u32> {
            let mut b = [0; 4];
            r.read_exact(&mut b).map_err(err)?;
            *pos += 4;
            Ok(u32::from_le_bytes(b))
        };
        let string = |n: u32, pos: &mut u64, r: &mut dyn Read| -> Result<String> {
            if n > 4096 {
                return Err(format!("{}: entry name too long", path.display()));
            }
            let mut b = vec![0; n as usize];
            r.read_exact(&mut b).map_err(err)?;
            *pos += n as u64;
            Ok(String::from_utf8_lossy(&b).into_owned())
        };
        let n = u32_(&mut pos, &mut r)?;
        let magic = string(n, &mut pos, &mut r)?;
        if !magic.starts_with("PKGV") {
            return Err(format!("{}: not a package", path.display()));
        }
        let count = u32_(&mut pos, &mut r)?;
        let mut raw = Vec::new();
        for _ in 0..count {
            let n = u32_(&mut pos, &mut r)?;
            let name = string(n, &mut pos, &mut r)?;
            raw.push((name, u32_(&mut pos, &mut r)? as u64, u32_(&mut pos, &mut r)? as u64));
        }
        let mut entries = HashMap::with_capacity(raw.len());
        for (name, off, size) in raw {
            if pos + off + size > len {
                return Err(format!("{}: entry {name} is out of bounds", path.display()));
            }
            entries.insert(normalize(&name), (pos + off, size as usize));
        }
        drop(r);
        Ok(Self { file, entries })
    }

    /// An entry as a file of its own, for things too long to load at once.
    pub fn stream(&self, name: &str) -> Option<Stream> {
        let &(start, len) = self.entries.get(&normalize(name))?;
        Some(Stream { file: self.file.try_clone().ok()?, start, len: len as u64, at: 0 })
    }

    pub fn read(&self, name: &str) -> Option<Vec<u8>> {
        let &(mut off, size) = self.entries.get(&normalize(name))?;
        let mut buf = vec![0; size];
        let mut done = 0;
        while done < size {
            match self.file.seek_read(&mut buf[done..], off) {
                Ok(0) | Err(_) => return None,
                Ok(n) => {
                    done += n;
                    off += n as u64;
                }
            }
        }
        Some(buf)
    }

    pub fn contains(&self, name: &str) -> bool {
        self.entries.contains_key(&normalize(name))
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.entries.keys().map(String::as_str)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(entries: &[(&str, u32, u32)], data: &[u8]) -> std::path::PathBuf {
        let mut b = Vec::new();
        let s = |b: &mut Vec<u8>, t: &str| {
            b.extend((t.len() as u32).to_le_bytes());
            b.extend(t.as_bytes());
        };
        s(&mut b, "PKGV0001");
        b.extend((entries.len() as u32).to_le_bytes());
        for (n, o, l) in entries {
            s(&mut b, n);
            b.extend(o.to_le_bytes());
            b.extend(l.to_le_bytes());
        }
        b.extend(data);
        let p = std::env::temp_dir().join(format!("slab-pkg-{}-{}.pkg", std::process::id(), entries.len()));
        std::fs::write(&p, b).unwrap();
        p
    }

    #[test]
    fn reads_entries_case_insensitively() {
        let p = write(&[("Models\\A.json", 1, 3), ("b", 0, 1)], b"xabc");
        let k = Package::open(&p).unwrap();
        assert_eq!(k.read("models/a.JSON").unwrap(), b"abc");
        assert!(k.read("missing").is_none());
        drop(k);
        std::fs::remove_file(p).unwrap();
    }

    #[test]
    fn rejects_out_of_bounds_entries() {
        let p = write(&[("a", 0, 999)], b"abc");
        assert!(Package::open(&p).is_err());
        std::fs::remove_file(p).unwrap();
    }
}
