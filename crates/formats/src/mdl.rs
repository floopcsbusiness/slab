use crate::reader::Reader;
use crate::{Result, json};

/// Uploaded to the GPU as is, so the field order matters.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Vertex {
    pub pos: [f32; 3],
    pub normal: [f32; 3],
    pub tangent: [f32; 4],
    pub bones: [u32; 4],
    pub weights: [f32; 4],
    pub uv: [f32; 2],
}

pub struct Mesh {
    pub material: String,
    pub skinned: bool,
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
}

/// Matrices are 16 floats in row-vector order (translation in elements 12..15).
pub type Mat = [f32; 16];

#[derive(Debug)]
pub struct Bone {
    pub name: String,
    pub parent: Option<usize>,
    pub local: Mat,
    pub physics: Option<json::Value>,
}

#[derive(Debug)]
pub struct Attachment {
    pub name: String,
    pub bone: usize,
    pub local: Mat,
}

#[derive(Clone, Copy, Debug)]
pub struct Key {
    pub pos: [f32; 3],
    pub angles: [f32; 3],
    pub scale: [f32; 3],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Loop,
    Mirror,
    Single,
}

pub struct Animation {
    pub id: i32,
    pub name: String,
    pub mode: Mode,
    pub fps: f32,
    pub length: u32,
    /// One track per bone. A track may be empty.
    pub tracks: Vec<Vec<Key>>,
}

#[derive(Default)]
pub struct Mdl {
    pub version: u32,
    pub meshes: Vec<Mesh>,
    pub bones: Vec<Bone>,
    pub attachments: Vec<Attachment>,
    pub animations: Vec<Animation>,
}

const NORMAL: u32 = 2;
const TANGENT: u32 = 4;
const UV: u32 = 8;
const BONES: u32 = 0x0080_0000;
const WEIGHTS: u32 = 0x0100_0000;

impl Mdl {
    pub fn parse(data: &[u8]) -> Result<Self> {
        let r = &mut Reader::new(data);
        let version: u32 = r.cstr()?.strip_prefix("MDLV").and_then(|v| v.parse().ok()).ok_or("not a model")?;
        let base_flags = r.u32()?;
        r.u32()?;
        let count = r.count(16)?;
        let mut out = Mdl { version, ..Default::default() };
        for _ in 0..count {
            out.meshes.push(mesh(r, version, base_flags)?);
        }
        // Sections store their own end offset, so data we do not understand is skipped safely.
        for (tag, pos) in sections(data, r.pos) {
            let r = &mut Reader { data, pos };
            let end = r.u32()? as usize;
            let end = if end > r.pos && end <= data.len() { end } else { data.len() };
            r.data = &data[..end];
            match tag {
                b"MDLS" => out.bones = skeleton(r)?,
                b"MDAT" => out.attachments = attachments(r, out.bones.len())?,
                _ => out.animations = animations(r)?,
            }
        }
        for m in &mut out.meshes {
            let n = out.bones.len() as u32;
            for v in m.vertices.iter_mut().filter(|_| m.skinned) {
                for b in &mut v.bones {
                    *b = if *b < n { *b } else { 0 };
                }
            }
        }
        Ok(out)
    }
}

fn sections(data: &[u8], from: usize) -> Vec<(&'static [u8; 4], usize)> {
    let mut out = Vec::new();
    let mut i = from;
    while i + 9 <= data.len() {
        let hit = [b"MDLS", b"MDAT", b"MDLA"].into_iter().find(|t| {
            data[i..].starts_with(&t[..]) && data[i + 4..i + 8].iter().all(u8::is_ascii_digit) && data[i + 8] == 0
        });
        let Some(tag) = hit else {
            i += 1;
            continue;
        };
        out.push((tag, i + 9));
        let end = data.get(i + 9..i + 13).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()) as usize);
        i = if end > i + 9 && end <= data.len() { end } else { i + 9 };
    }
    out
}

fn mesh(r: &mut Reader, version: u32, base_flags: u32) -> Result<Mesh> {
    let material = r.cstr()?;
    let wide = r.u32()? == 1;
    if version >= 17 {
        r.bytes(24)?; // bounding box
    }
    let flags = if version >= 14 { r.u32()? } else { base_flags };
    let known = 1 | NORMAL | TANGENT | UV | BONES | WEIGHTS;
    let has = |f: u32| flags & f != 0;
    let stride = 12 * has(1) as usize + 12 * has(NORMAL) as usize + 16 * has(TANGENT) as usize + 8 * has(UV) as usize
        + 16 * has(BONES) as usize + 16 * has(WEIGHTS) as usize;
    let size = r.count(1)?;
    if flags & !known != 0 || !has(1) || size % stride != 0 {
        return Err(format!("unsupported vertex layout {flags:#x}"));
    }
    let mut vertices = Vec::with_capacity(size / stride);
    for _ in 0..size / stride {
        let mut v = Vertex { pos: r.floats()?, normal: [0.0, 0.0, 1.0], tangent: [1.0, 0.0, 0.0, 1.0], ..Default::default() };
        if has(NORMAL) {
            v.normal = r.floats()?;
        }
        if has(TANGENT) {
            v.tangent = r.floats()?;
        }
        if has(BONES) {
            for b in &mut v.bones {
                *b = r.u32()?;
            }
        }
        if has(WEIGHTS) {
            v.weights = r.floats()?;
        }
        if has(UV) {
            v.uv = r.floats()?;
        }
        vertices.push(v);
    }
    let n = r.count(1)?;
    let raw = r.bytes(n)?;
    let indices: Vec<u32> = if wide {
        raw.as_chunks::<4>().0.iter().map(|b| u32::from_le_bytes(*b)).collect()
    } else {
        raw.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b) as u32).collect()
    };
    if indices.iter().any(|&i| i as usize >= vertices.len()) {
        return Err("index out of range".into());
    }
    Ok(Mesh { material, skinned: has(BONES) && has(WEIGHTS), vertices, indices })
}

fn skeleton(r: &mut Reader) -> Result<Vec<Bone>> {
    let count = r.count(64)?;
    let mut bones = Vec::with_capacity(count);
    for i in 0..count {
        let name = r.cstr()?;
        r.u32()?;
        let parent = r.i32()?;
        if parent >= i as i32 || r.u32()? != 64 {
            return Err("bad skeleton".into());
        }
        let local = r.floats()?;
        let physics = json::parse(r.cstr()?.as_bytes()).ok();
        bones.push(Bone { name, parent: usize::try_from(parent).ok(), local, physics });
    }
    Ok(bones)
}

fn attachments(r: &mut Reader, bones: usize) -> Result<Vec<Attachment>> {
    let mut out = Vec::new();
    for _ in 0..r.u16()? {
        let bone = r.u16()? as usize;
        let name = r.cstr()?;
        let local = r.floats()?;
        if bone < bones {
            out.push(Attachment { name, bone, local });
        }
    }
    Ok(out)
}

fn animations(r: &mut Reader) -> Result<Vec<Animation>> {
    let count = r.count(20)?;
    let mut out = Vec::new();
    while out.len() < count {
        // Between animations sit version-dependent extras. Find the next one by its play mode string:
        // `id: i32, 0: i32, name\0, mode\0`.
        let rest = &r.data[r.pos..];
        let modes = [(&b"\0loop\0"[..], Mode::Loop), (b"\0mirror\0", Mode::Mirror), (b"\0single\0", Mode::Single)];
        let Some((at, len, mode)) = modes.iter().filter_map(|&(m, mode)| find(rest, m).map(|i| (i, m.len(), mode))).min_by_key(|x| x.0) else {
            break;
        };
        let name_at = rest[..at].iter().rposition(|&b| b == 0).map_or(0, |i| i + 1);
        if name_at < 8 {
            return Err("bad animation header".into());
        }
        let id = i32::from_le_bytes(rest[name_at - 8..name_at - 4].try_into().unwrap());
        let name = String::from_utf8_lossy(&rest[name_at..at]).into_owned();
        r.pos += at + len;
        let fps = r.f32()?;
        let length = r.u32()?;
        r.u32()?;
        let mut tracks = Vec::new();
        for _ in 0..r.count(8)? {
            r.u32()?;
            let size = r.count(1)?;
            if size % 36 != 0 {
                return Err("bad animation track".into());
            }
            let mut keys = Vec::with_capacity(size / 36);
            for _ in 0..size / 36 {
                keys.push(Key { pos: r.floats()?, angles: r.floats()?, scale: r.floats()? });
            }
            tracks.push(keys);
        }
        out.push(Animation { id, name, mode, fps, length, tracks });
    }
    Ok(out)
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn garbage_is_an_error_not_a_panic() {
        assert!(Mdl::parse(b"").is_err());
        let mut b = b"MDLV0013\0".to_vec();
        for v in [9u32, 1, 1] {
            b.extend(v.to_le_bytes());
        }
        b.extend(b"m.json\0\0\0\0\0");
        b.extend(20u32.to_le_bytes());
        for v in [1.0f32, 2.0, 3.0, 0.25, 0.75] {
            b.extend(v.to_le_bytes());
        }
        b.extend(6u32.to_le_bytes());
        b.extend([0u8; 6]);
        let m = Mdl::parse(&b).unwrap();
        assert_eq!((m.meshes[0].vertices[0].pos, m.meshes[0].vertices[0].uv), ([1.0, 2.0, 3.0], [0.25, 0.75]));
        let last = b.len() - 6;
        b[last] = 9;
        assert!(Mdl::parse(&b).is_err(), "index past the last vertex");
        for n in 0..b.len() {
            let _ = Mdl::parse(&b[..n]);
        }
    }
}
