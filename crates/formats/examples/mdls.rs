use formats::mdl::Mdl;
fn main() {
    for e in std::fs::read_dir(std::env::args().nth(1).unwrap()).unwrap().flatten() {
        let b = std::fs::read(e.path()).unwrap();
        let n = e.file_name().to_string_lossy().chars().take(48).collect::<String>();
        match Mdl::parse(&b) {
            Ok(m) => println!(
                "{n} v{} mesh {:?} bones {} phys {} att {:?} anims {:?}",
                m.version,
                m.meshes.iter().map(|m| (m.vertices.len(), m.indices.len() / 3, m.skinned)).collect::<Vec<_>>(),
                m.bones.len(),
                m.bones.iter().filter(|b| b.physics.is_some()).count(),
                m.attachments.iter().map(|a| (&a.name[..], a.bone)).collect::<Vec<_>>(),
                m.animations.iter().map(|a| (a.id, &a.name[..], a.mode, a.fps, a.length, a.tracks.len(), a.tracks.first().map_or(0, Vec::len))).collect::<Vec<_>>()
            ),
            Err(e) => println!("{n} ERROR {e}"),
        }
    }
}
