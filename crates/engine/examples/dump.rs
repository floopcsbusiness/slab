//! Prints the generated HLSL of one shader: `dump <wallpaper folder> <shader> [COMBO=1 ...]`.
use engine::shader::{Combos, Source2};
use formats::{source::Source, steam};
use std::path::Path;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let shared = [steam::Library::locate(Path::new("C:/Program Files (x86)/Steam")).assets().unwrap()];
    let src = Source::open(Path::new(&a[0]), &shared).unwrap();
    let combos: Combos = a[2..].iter().filter_map(|c| c.split_once('=')).map(|(k, v)| (k.into(), v.parse().unwrap())).collect();
    let s = Source2::load(&src, &a[1]).unwrap();
    println!("{}", s.debug_hlsl(&s.combos(&combos, &|_| None, &Combos::new())).unwrap());
}
