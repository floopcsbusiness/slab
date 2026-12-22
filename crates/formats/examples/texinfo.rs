//! `texinfo <wallpaper folder> <name part>`: sizes and flags of matching textures.
use formats::{source::Source, tex::Tex};
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let s = Source::open(a[1].as_ref(), &[]).unwrap();
    for n in s.names().iter().filter(|n| n.ends_with(".tex") && n.contains(&a[2])) {
        let b = s.read(n).unwrap();
        match Tex::parse(&b) {
            Ok(t) => println!("{n} image {:?} texture {:?} stored {}x{} {:?} flags {:#x} frames {} mips {}", t.image, t.texture, t.images[0][0].width, t.images[0][0].height, t.format, t.flags, t.frames.len(), t.images[0].len()),
            Err(e) => println!("{n} {e}"),
        }
    }
}
