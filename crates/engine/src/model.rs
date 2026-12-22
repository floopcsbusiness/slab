//! 3D models: parts with their own materials, drawn with depth.
use crate::image::{Mesh, copy_constants};
use crate::pass::Draw;
use crate::render::{Renderer, Stage, textures};
use crate::shader::Combos;
use crate::world::World;
use formats::Result;
use std::collections::HashMap;

pub struct Model {
    parts: Vec<(Mesh, Vec<Stage>)>,
}

impl Model {
    pub fn build(r: &mut Renderer, world: &World, i: usize) -> Result<Self> {
        let o = &world.objects[i];
        let file = o.json["model"].as_str().ok_or("layer has no model")?;
        let mdl = world.loaded(file).ok_or_else(|| format!("cannot read {file}"))?;
        let mut parts = Vec::new();
        for (n, m) in mdl.meshes.iter().enumerate() {
            let material = r.files.json(&m.material)?;
            let mut c = Combos::from([("HDR".into(), r.hdr as i32)]);
            if let Some(p) = o.puppet.as_ref().filter(|_| m.skinned) {
                c.insert("SKINNING".into(), 1);
                c.insert("BONECOUNT".into(), p.world.len().max(1) as i32);
            }
            let passes = material["passes"].as_array().into_iter().flatten();
            let stages = passes.map(|p| r.stage(p, o.materials.get(n), &[], None, &c, &HashMap::new())).collect::<Result<_>>()?;
            parts.push((Mesh::new(r, std::slice::from_ref(m), [1.0; 2])?, stages));
        }
        Ok(Self { parts })
    }

    pub fn draw(&mut self, r: &mut Renderer, world: &World, i: usize) {
        if let Err(e) = self.try_draw(r, world, i) {
            r.problem(format!("{}: {e}", world.objects[i].name));
        }
    }

    fn try_draw(&mut self, r: &mut Renderer, world: &World, i: usize) -> Result<()> {
        let o = &world.objects[i];
        let now = r.now.clone();
        let deep = o.props.flag("perspective", false);
        let mut d = Draw::new(o.world.then(if deep { &now.view.perspective } else { &now.view.flat }));
        (d.model, d.deep) = (o.world, deep);
        if let Some(p) = &o.puppet {
            d.bones = &p.skin;
        }
        for (n, (mesh, stages)) in self.parts.iter_mut().enumerate() {
            for s in stages {
                if let Some(m) = o.materials.get(n).filter(|m| m.constants.rev != s.rev) {
                    s.rev = m.constants.rev;
                    copy_constants(s, m);
                }
                let tex = textures(r, world, s, None, &[], true);
                r.to_screen();
                r.changed |= s.pass.bind(&r.gpu, &now.frame, &d, &tex);
                mesh.draw(r, s, false)?;
            }
        }
        Ok(())
    }
}
