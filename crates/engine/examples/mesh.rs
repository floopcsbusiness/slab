//! `mesh <file.mdl>...`: extents, centre distance and winding of every mesh.
fn main() {
    for f in std::env::args().skip(1) {
        let m = formats::mdl::Mdl::parse(&std::fs::read(&f).unwrap()).unwrap();
        println!("{f}: v{} {} bones {} animations", m.version, m.bones.len(), m.animations.len());
        for m in &m.meshes {
            let ext = |k: usize| m.vertices.iter().fold((f32::MAX, f32::MIN), |a, v| (a.0.min(v.pos[k]), a.1.max(v.pos[k])));
            let far = m.vertices.iter().map(|v| v.pos.iter().map(|c| c * c).sum::<f32>().sqrt()).fold(0.0, f32::max);
            // How often the winding agrees with the normals.
            let agree = m.indices.chunks(3).filter(|t| {
                let p = |i: usize| m.vertices[t[i] as usize].pos;
                let (a, b, c) = (p(0), p(1), p(2));
                let (u, v) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
                let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
                let w = m.vertices[t[0] as usize].normal;
                n[0] * w[0] + n[1] * w[1] + n[2] * w[2] > 0.0
            }).count();
            println!("  {} v {} t {} x {:?} y {:?} z {:?} radius {far} winding agrees {}%", m.material, m.vertices.len(), m.indices.len() / 3, ext(0), ext(1), ext(2), agree * 300 / m.indices.len().max(1));
        }
    }
}
