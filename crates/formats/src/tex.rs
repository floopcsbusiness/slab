use crate::Result;
use crate::reader::Reader;
use std::borrow::Cow;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Rgba8,
    Bc1,
    Bc2,
    Bc3,
    Bc7,
    Rg8,
    R8,
    Rg16F,
    R16F,
    Rgb10A2,
    Rgba16F,
}

impl Format {
    fn from_id(id: i32) -> Result<Self> {
        Ok(match id {
            0 => Self::Rgba8,
            4 => Self::Bc3,
            6 => Self::Bc2,
            7 => Self::Bc1,
            8 => Self::Rg8,
            9 => Self::R8,
            10 => Self::Rg16F,
            11 => Self::R16F,
            12 => Self::Bc7,
            13 => Self::Rgb10A2,
            14 => Self::Rgba16F,
            _ => return Err(format!("unsupported texture format {id}")),
        })
    }
    pub fn is_block(self) -> bool {
        matches!(self, Self::Bc1 | Self::Bc2 | Self::Bc3 | Self::Bc7)
    }
    /// Bytes per row of pixels (or of 4x4 blocks).
    pub fn pitch(self, w: u32) -> usize {
        let w = w as usize;
        match self {
            Self::Bc1 => w.div_ceil(4) * 8,
            Self::Bc2 | Self::Bc3 | Self::Bc7 => w.div_ceil(4) * 16,
            Self::R8 => w,
            Self::Rg8 | Self::R16F => w * 2,
            Self::Rgba8 | Self::Rg16F | Self::Rgb10A2 => w * 4,
            Self::Rgba16F => w * 8,
        }
    }
    pub fn size(self, w: u32, h: u32) -> usize {
        self.pitch(w) * if self.is_block() { (h as usize).div_ceil(4) } else { h as usize }
    }
}

pub const FLAG_POINT: u32 = 1;
pub const FLAG_CLAMP: u32 = 2;
pub const FLAG_ANIMATED: u32 = 4;
pub const FLAG_CLAMP_BORDER: u32 = 8;
const FLAG_VIDEO: u32 = 32;
/// Four bits that say which colour channels of a combined map are in use.
pub const CHANNELS_SHIFT: u32 = 20;

pub struct Mip<'a> {
    pub width: u32,
    pub height: u32,
    raw: &'a [u8],
    unpacked: Option<usize>,
}

impl<'a> Mip<'a> {
    /// The mip's bytes: raw texels, or a whole encoded image/video when `Tex::encoded` is set.
    pub fn bytes(&self) -> Result<Cow<'a, [u8]>> {
        match self.unpacked {
            None => Ok(Cow::Borrowed(self.raw)),
            Some(n) => lz4_flex::block::decompress(self.raw, n).map(Cow::Owned).map_err(|e| e.to_string()),
        }
    }
}

/// One frame of a sprite sheet: an origin and two axis vectors in texels of image `image`.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub image: usize,
    pub time: f32,
    pub x: f32,
    pub y: f32,
    pub axis_x: [f32; 2],
    pub axis_y: [f32; 2],
}

pub struct Tex<'a> {
    pub format: Format,
    pub flags: u32,
    /// Size of the stored texture, which may be padded.
    pub texture: [u32; 2],
    /// Size of the picture inside it.
    pub image: [u32; 2],
    /// `images[i][mip]`
    pub images: Vec<Vec<Mip<'a>>>,
    pub frames: Vec<Frame>,
    pub frame_size: [u32; 2],
    /// Mips hold PNG/JPEG/... files instead of texels.
    pub encoded: bool,
    pub video: bool,
}

const MAX_DIM: u32 = 16384;

impl<'a> Tex<'a> {
    pub fn parse(data: &'a [u8]) -> Result<Self> {
        let r = &mut Reader::new(data);
        let magic = r.cstr()?;
        if !magic.starts_with("TEXV") || !r.cstr()?.starts_with("TEXI") {
            return Err("not a texture".into());
        }
        let format = r.i32()?;
        let flags = r.u32()?;
        let texture = [r.u32()?, r.u32()?];
        let image = [r.u32()?, r.u32()?];
        r.u32()?;
        let container = r.cstr()?;
        let version: u32 = container.strip_prefix("TEXB").and_then(|v| v.parse().ok()).ok_or("bad texture container")?;
        let count = r.count(4)?;
        let encoded = version >= 3 && r.i32()? != -1;
        // Container 4 repeats the video flag and adds a header to each video mip.
        let video4 = version >= 4 && r.i32()? == 1 && !encoded;
        let video = video4 || (flags & FLAG_VIDEO != 0 && !encoded);
        let mut images = Vec::new();
        for _ in 0..count {
            let mut mips = Vec::new();
            for _ in 0..r.count(12)?.min(32) {
                if video4 {
                    r.u32()?;
                    r.u32()?;
                    r.cstr()?;
                    r.u32()?;
                }
                let (width, height) = (r.u32()?, r.u32()?);
                if !video && (width == 0 || height == 0 || width > MAX_DIM || height > MAX_DIM) {
                    return Err(format!("bad mip size {width}x{height}"));
                }
                let (lz4, unpacked) = if version >= 2 { (r.u32()? == 1, r.u32()? as usize) } else { (false, 0) };
                if lz4 && unpacked > 1 << 30 {
                    return Err("mip too large".into());
                }
                let n = r.count(1)?;
                mips.push(Mip { width, height, raw: r.bytes(n)?, unpacked: lz4.then_some(unpacked) });
            }
            images.push(mips);
        }
        if images.first().is_none_or(Vec::is_empty) {
            return Err("texture has no image".into());
        }
        let mut frames = Vec::new();
        let mut frame_size = image;
        if flags & FLAG_ANIMATED != 0 && r.left() > 9 {
            let version = r.cstr()?;
            let n = r.count(32)?;
            if version == "TEXS0003" {
                frame_size = [r.u32()?, r.u32()?];
            }
            let v = |r: &mut Reader| if version == "TEXS0001" { r.i32().map(|v| v as f32) } else { r.f32() };
            for _ in 0..n {
                let image = r.u32()? as usize;
                let time = r.f32()?;
                let (x, y) = (v(r)?, v(r)?);
                // Stored as width, width-y, height-x, height so frames can be packed rotated.
                let axis_x = [v(r)?, v(r)?];
                let axis_y = [v(r)?, v(r)?];
                if image < images.len() {
                    frames.push(Frame { image, time, x, y, axis_x, axis_y });
                }
            }
            if let (true, Some(f)) = (version != "TEXS0003", frames.first()) {
                frame_size = [(f.axis_x[0].hypot(f.axis_x[1])) as u32, (f.axis_y[0].hypot(f.axis_y[1])) as u32];
            }
        }
        Ok(Self { format: if encoded || video { Format::Rgba8 } else { Format::from_id(format)? }, flags, texture, image, images, frames, frame_size, encoded, video })
    }
}

/// Puts PNG or JPEG files of one size into a texture file. Several become an animation, with seconds per picture.
pub fn wrap(images: &[Vec<u8>], [w, h]: [u32; 2], times: &[f32]) -> Vec<u8> {
    let moves = images.len() > 1;
    let mut b = b"TEXV0005\0TEXI0001\0".to_vec();
    let put = |b: &mut Vec<u8>, all: &[u32]| all.iter().for_each(|v| b.extend(v.to_le_bytes()));
    put(&mut b, &[0, FLAG_CLAMP | if moves { FLAG_ANIMATED } else { 0 }, w, h, w, h, 0xFF00_0000]);
    b.extend(b"TEXB0004\0");
    // The kind of file, in the numbers of the FreeImage library.
    let kind = if images.first().is_some_and(|i| i.starts_with(&[0xFF, 0xD8])) { 2 } else { 13 };
    put(&mut b, &[images.len() as u32, kind, 0]);
    for i in images {
        put(&mut b, &[1, w, h, 0, 0, i.len() as u32]);
        b.extend(i);
    }
    if moves {
        b.extend(b"TEXS0003\0");
        put(&mut b, &[images.len() as u32, w, h]);
        for i in 0..images.len() {
            put(&mut b, &[i as u32]);
            let time = times.get(i).copied().unwrap_or(0.1);
            [time, 0.0, 0.0, w as f32, 0.0, 0.0, h as f32].iter().for_each(|v| b.extend(v.to_le_bytes()));
        }
    }
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrapped_pictures_come_back() {
        let one = wrap(&[vec![0xFF, 0xD8, 1, 2]], [30, 20], &[]);
        let t = Tex::parse(&one).unwrap();
        assert_eq!((t.encoded, t.image, t.frames.len(), &t.images[0][0].bytes().unwrap()[..]), (true, [30, 20], 0, &[0xFF, 0xD8, 1, 2][..]));
        let two = wrap(&[vec![1], vec![2]], [8, 4], &[0.5, 0.25]);
        let t = Tex::parse(&two).unwrap();
        assert_eq!((t.images.len(), t.frame_size, t.frames[1].time, t.frames[1].image, t.frames[1].axis_x, t.frames[1].axis_y), (2, [8, 4], 0.25, 1, [8.0, 0.0], [0.0, 4.0]));
    }

    fn sample(lz4: bool) -> Vec<u8> {
        let px = [7u8; 2 * 2 * 4];
        let body = if lz4 { lz4_flex::block::compress(&px) } else { px.to_vec() };
        let mut b = b"TEXV0005\0TEXI0001\0".to_vec();
        for v in [0i32, 2, 2, 2, 2, 2, 0] {
            b.extend(v.to_le_bytes());
        }
        b.extend(b"TEXB0003\0");
        for v in [1i32, -1, 1, 2, 2, lz4 as i32, 16, body.len() as i32] {
            b.extend(v.to_le_bytes());
        }
        b.extend(body);
        b
    }

    #[test]
    fn reads_plain_and_compressed() {
        for lz4 in [false, true] {
            let b = sample(lz4);
            let t = Tex::parse(&b).unwrap();
            assert_eq!((t.format, t.image, t.encoded), (Format::Rgba8, [2, 2], false));
            assert_eq!(&*t.images[0][0].bytes().unwrap(), &[7; 16]);
        }
    }

    #[test]
    fn truncation_never_panics() {
        let b = sample(true);
        for n in 0..b.len() {
            if let Ok(t) = Tex::parse(&b[..n]) {
                let _ = t.images[0][0].bytes();
            }
        }
    }

    #[test]
    fn block_sizes() {
        assert_eq!(Format::Bc1.size(5, 5), 32);
        assert_eq!(Format::Bc3.size(4, 4), 16);
        assert_eq!(Format::Rg8.size(3, 2), 12);
    }
}
