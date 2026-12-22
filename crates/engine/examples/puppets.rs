//! `puppets <wallpaper dir>`: prints every puppet's bones, mesh extent and how far the pose moves it.
use engine::{puppet::Puppet, world::World};
use std::rc::Rc;
fn main() {
    let assets = std::path::PathBuf::from("C:/Program Files (x86)/Steam/steamapps/common/wallpaper_engine/assets");
    for dir in std::env::args().skip(1) {
        let p = formats::project::Project::load(std::path::Path::new(&dir)).unwrap();
        let files = Rc::new(formats::source::Source::open(&p.content, &[assets.clone()]).unwrap());
        let w = World::load(files, "scene.json", Default::default()).unwrap();
        for o in &w.objects {
            let Some(p) = &o.puppet else { continue };
            let file = o.json["image"].as_str().and_then(|f| w.files.json(f).ok()).and_then(|m| Some(m["puppet"].as_str()?.to_owned()));
            show(&o.name, p, &file.and_then(|f| w.meshes(&f)).unwrap_or_default());
        }
    }
}
fn show(name: &str, p: &Puppet, meshes: &[formats::mdl::Mesh]) {
    println!("{name}: {} bones, {} animations {:?}, {} attachments, mdl v{}", p.mdl.bones.len(), p.mdl.animations.len(), p.mdl.animations.iter().map(|a| (a.id, a.name.as_str(), a.length, a.fps)).collect::<Vec<_>>(), p.mdl.attachments.len(), p.mdl.version);
    for l in &p.layers { println!("  layer {} anim {} visible {} blend {} rate {} additive {}", l.name, l.animation, l.visible, l.blend, l.rate, l.additive) }
    for (i, b) in p.mdl.bones.iter().enumerate().take(6) { println!("  bone {i} {:?} parent {:?} at {:?} posed {:?}", b.name, b.parent, &b.local[12..15], p.world[i].translation()) }
    for m in meshes {
        let ext = |f: &dyn Fn(&formats::mdl::Vertex) -> f32| (m.vertices.iter().map(f).fold(f32::MAX, f32::min), m.vertices.iter().map(f).fold(f32::MIN, f32::max));
        println!("  mesh {} v {} i {} x {:?} y {:?} z {:?} uv {:?} {:?} skinned {} maxbone {} weights {:?}", m.material, m.vertices.len(), m.indices.len(), ext(&|v| v.pos[0]), ext(&|v| v.pos[1]), ext(&|v| v.pos[2]), ext(&|v| v.uv[0]), ext(&|v| v.uv[1]), m.skinned, m.vertices.iter().flat_map(|v| v.bones).max().unwrap_or(0), m.vertices.first().map(|v| (v.bones, v.weights)));
    }
}
