use formats::mdl::Mdl;
fn main() {
    for p in std::env::args().skip(1) {
        let m = Mdl::parse(&std::fs::read(&p).unwrap()).unwrap();
        println!("== {p} v{} meshes {} bones {} anims {}", m.version, m.meshes.len(), m.bones.len(), m.animations.len());
        for s in &m.meshes {
            let r = |f: &dyn Fn(&formats::mdl::Vertex) -> f32| s.vertices.iter().map(f).fold((f32::MAX, f32::MIN), |a, v| (a.0.min(v), a.1.max(v)));
            println!("  mesh {} skinned {} v{} i{} x{:?} y{:?} z{:?} u{:?} v{:?}", s.material, s.skinned, s.vertices.len(), s.indices.len(), r(&|v| v.pos[0]), r(&|v| v.pos[1]), r(&|v| v.pos[2]), r(&|v| v.uv[0]), r(&|v| v.uv[1]));
        }
        for (i, b) in m.bones.iter().enumerate().take(5) {
            println!("  bone {i} {:?} parent {:?} t {:?} x {:?} phys {}", b.name, b.parent, &b.local[12..15], &b.local[0..3], b.physics.is_some());
            for a in m.animations.iter().take(3) {
                if let Some(t) = a.tracks.get(i).filter(|t| !t.is_empty()) {
                    println!("     anim {} {:?} fps {} len {} keys {} k0 {:?} mid {:?}", a.id, a.mode, a.fps, a.length, t.len(), t[0], t[t.len() / 2]);
                }
            }
        }
    }
}
