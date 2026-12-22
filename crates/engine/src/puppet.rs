//! Bone animation for puppet layers and skinned models.
use crate::math::{M4, V3, add, lerp3, scale, sub};
use crate::value::Play;
use formats::json::{self, Value};
use formats::mdl::{Key, Mat, Mdl, Mode};
use std::rc::Rc;

pub struct Layer {
    pub id: i64,
    pub name: String,
    /// Index into the model's animations.
    pub animation: usize,
    pub rate: f32,
    pub blend: f32,
    pub visible: bool,
    pub additive: bool,
    pub frame: f32,
    pub playing: bool,
    /// How often it has reached its end.
    pub ends: u32,
    /// Removed once it has finished; used by scripts that trigger one-off animations.
    pub once: bool,
    /// Removed. Its place is free for the next one, so that the others keep their numbers.
    pub gone: bool,
}

/// Spring state of a bone with physics.
#[derive(Clone)]
struct Spring {
    move_stiffness: f32,
    move_friction: f32,
    turn_stiffness: f32,
    turn_friction: f32,
    moves: bool,
    turns: bool,
    tip: V3,
    position: Option<V3>,
    velocity: V3,
    end: Option<V3>,
    end_velocity: V3,
}

pub struct Puppet {
    pub mdl: Rc<Mdl>,
    pub layers: Vec<Layer>,
    /// Bone matrices in the puppet's own space.
    pub world: Vec<M4>,
    /// The same against each bone's parent, as far as it is known without calculating back.
    local: Vec<Option<M4>>,
    /// Rows of 4x3 matrices ready for the shader.
    pub skin: Vec<f32>,
    /// Bones placed by scripts, for the next pose only. The flag tells whether that is relative to the parent.
    forced: Vec<Option<(bool, M4)>>,
    bind: Vec<Key>,
    unbind: Vec<M4>,
    springs: Vec<Option<Spring>>,
}

/// Splits a matrix into the parts `M4::trs` is built from.
pub fn split(m: &Mat) -> Key {
    let m = M4(*m);
    let rows = [m.row(0), m.row(1), m.row(2)];
    let s = rows.map(crate::math::length);
    let r = |i: usize, j: usize| rows[i][j] / s[i].max(1e-9);
    let y = (-r(0, 2)).clamp(-1.0, 1.0).asin();
    Key { pos: m.translation(), angles: [r(1, 2).atan2(r(2, 2)), y, r(0, 1).atan2(r(0, 0))], scale: s }
}

fn mix(a: &Key, b: &Key, t: f32) -> Key {
    Key { pos: lerp3(a.pos, b.pos, t), angles: lerp3(a.angles, b.angles, t), scale: lerp3(a.scale, b.scale, t) }
}

impl Puppet {
    pub fn new(mdl: Rc<Mdl>) -> Self {
        let bind: Vec<Key> = mdl.bones.iter().map(|b| split(&b.local)).collect();
        let mut world: Vec<M4> = Vec::with_capacity(bind.len());
        for b in &mdl.bones {
            let local = M4(b.local);
            // Bones are stored parents first; anything else would be a broken file.
            let parent = b.parent.and_then(|p| world.get(p));
            world.push(parent.map_or(local, |p| local.then(p)));
        }
        let springs = mdl.bones.iter().map(|b| b.physics.as_ref().and_then(Spring::parse)).collect();
        let mut p = Self {
            unbind: world.iter().map(M4::inverse).collect(),
            local: vec![None; bind.len()],
            skin: Vec::new(),
            forced: vec![None; bind.len()],
            layers: Vec::new(),
            world,
            bind,
            springs,
            mdl,
        };
        p.pose(0.0);
        p
    }

    /// Adds an animation as described by an `animationlayers` entry.
    pub fn add_layer(&mut self, v: &Value) -> Option<usize> {
        let want = json::num(&v["animation"]).map(|n| n as i32);
        let named = v["animation"].as_str().or(v["name"].as_str());
        let animations = &self.mdl.animations;
        let animation = animations
            .iter()
            .position(|a| Some(a.id) == want)
            .or_else(|| animations.iter().position(|a| Some(a.name.as_str()) == named))?;
        let num = |k: &str, d: f32| json::num(&v[k]).unwrap_or(d as f64) as f32;
        let layer = Layer {
            id: json::num(&v["id"]).unwrap_or(0.0) as i64,
            name: v["name"].as_str().unwrap_or(&animations[animation].name).to_owned(),
            animation,
            rate: num("rate", 1.0),
            blend: num("blend", 1.0),
            visible: json::boolean(&v["visible"]).unwrap_or(true),
            additive: json::boolean(&v["additive"]).unwrap_or(false),
            frame: 0.0,
            playing: true,
            ends: 0,
            once: false,
            gone: false,
        };
        let at = self.layers.iter().position(|l| l.gone).unwrap_or(self.layers.len());
        if at < self.layers.len() {
            self.layers[at] = layer;
        } else {
            self.layers.push(layer);
        }
        Some(at)
    }

    pub fn advance(&mut self, dt: f32) {
        for l in &mut self.layers {
            let a = &self.mdl.animations[l.animation];
            if l.playing && l.visible {
                l.frame += dt * a.fps * l.rate;
            }
            let end = a.length.max(1) as f32;
            let round = if a.mode == Mode::Mirror { end * 2.0 } else { end };
            if a.mode == Mode::Single || l.once {
                if l.playing && l.frame >= end {
                    (l.frame, l.playing, l.gone) = (a.length as f32, false, l.once);
                    l.ends += 1;
                }
            } else if !(0.0..round).contains(&l.frame) {
                l.ends += 1;
                l.frame = l.frame.rem_euclid(round);
            }
            l.visible &= !l.gone;
        }
        self.pose(dt);
        self.forced.fill(None);
    }

    fn pose(&mut self, dt: f32) {
        let mut pose = self.bind.clone();
        let shown = || self.layers.iter().filter(|l| l.visible && l.blend != 0.0);
        // The first animation says how the parts lie, even when it is blended in only a little.
        if let Some(l) = shown().next() {
            let tracks = &self.mdl.animations[l.animation].tracks;
            pose.iter_mut().zip(tracks).filter_map(|(p, t)| Some((p, t.first()?))).for_each(|(p, k)| *p = k.clone());
        }
        for l in shown() {
            let a = &self.mdl.animations[l.animation];
            let mode = match a.mode {
                Mode::Loop => Play::Loop,
                Mode::Mirror => Play::Mirror,
                Mode::Single => Play::Single,
            };
            let at = mode.fold(l.frame, a.length as f32);
            for (p, track) in pose.iter_mut().zip(&a.tracks).filter(|(_, t)| !t.is_empty()) {
                let k = (at as usize).min(track.len() - 1);
                let key = mix(&track[k], &track[(k + 1).min(track.len() - 1)], at.fract());
                if l.additive {
                    // Only the movement since the first frame counts.
                    let b = &track[0];
                    p.pos = add(p.pos, scale(sub(key.pos, b.pos), l.blend));
                    p.angles = add(p.angles, scale(sub(key.angles, b.angles), l.blend));
                    for c in 0..3 {
                        let ratio = if b.scale[c].abs() > 1e-6 { key.scale[c] / b.scale[c] } else { 1.0 };
                        p.scale[c] *= crate::math::lerp(1.0, ratio, l.blend);
                    }
                } else {
                    *p = mix(p, &key, l.blend);
                }
            }
        }
        for i in 0..pose.len() {
            let k = &pose[i];
            let parent = self.mdl.bones[i].parent.filter(|p| *p < i).map(|p| self.world[p]);
            let place = |m: M4| parent.map_or(m, |p| m.then(&p));
            let local = match self.forced[i] {
                Some((true, m)) => Some(m),
                Some((false, _)) => None,
                None => Some(M4::trs(k.pos, k.angles, k.scale)),
            };
            self.local[i] = local.filter(|_| self.springs[i].is_none());
            let mut m = local.map(place).or(self.forced[i].map(|f| f.1)).unwrap_or(M4::IDENTITY);
            if let Some(s) = &mut self.springs[i] {
                m = s.step(m, dt);
            }
            self.world[i] = m;
        }
        self.skin.clear();
        for (u, w) in self.unbind.iter().zip(&self.world) {
            let m = u.then(w).0;
            // Four rows of three, each padded to a full register.
            self.skin.extend([m[0], m[1], m[2], 0.0, m[4], m[5], m[6], 0.0, m[8], m[9], m[10], 0.0, m[12], m[13], m[14], 0.0]);
        }
    }

    pub fn attachment(&self, name: &str) -> Option<M4> {
        let a = self.mdl.attachments.iter().find(|a| a.name == name)?;
        Some(M4(a.local).then(self.world.get(a.bone)?))
    }

    pub fn bone(&self, name: &str) -> Option<usize> {
        self.mdl.bones.iter().position(|b| b.name == name)
    }

    /// A bone's matrix, relative to its parent or to the puppet.
    pub fn get_bone(&self, b: usize, local: bool) -> Option<M4> {
        let m = *self.world.get(b)?;
        // Scripts that turn a bone in every frame would make it creep away with the rounding of the way back.
        if let Some(l) = self.local[b].filter(|_| local) {
            return Some(l);
        }
        let parent = self.mdl.bones[b].parent.filter(|_| local).and_then(|p| self.world.get(p));
        Some(parent.map_or(m, |p| m.then(&p.inverse())))
    }

    /// Places a bone for the next frame.
    pub fn set_bone(&mut self, b: usize, local: bool, m: M4) {
        if let Some(f) = self.forced.get_mut(b) {
            *f = Some((local, m));
        }
    }

    /// Gives a bone other angles against its parent for the next frame. Place and size stay.
    pub fn turn_bone(&mut self, b: usize, angles: V3) {
        let Some(m) = self.get_bone(b, true).filter(|_| angles.iter().all(|a| a.is_finite())) else { return };
        let size = [0, 1, 2].map(|r| crate::math::length(m.row(r)));
        self.set_bone(b, true, M4::trs(m.translation(), angles, size));
    }

    /// Whether anything can still move without outside help.
    pub fn moving(&self) -> bool {
        self.springs.iter().any(Option::is_some) || self.layers.iter().any(|l| l.visible && l.playing && l.rate != 0.0)
    }
}

impl Spring {
    fn parse(v: &Value) -> Option<Self> {
        let flag = |k: &str| json::boolean(&v[k]).unwrap_or(false);
        let num = |k: &str, d: f64| json::num(&v[k]).unwrap_or(d) as f32;
        let (moves, turns) = (flag("t"), flag("r"));
        (moves || turns).then(|| Self {
            move_stiffness: num("ts", 200.0),
            move_friction: num("tf", 20.0),
            turn_stiffness: num("rs", 200.0),
            turn_friction: num("rf", 20.0),
            moves,
            turns,
            tip: json::vec(&v["tp"], [1.0, 0.0, 0.0]),
            position: None,
            velocity: [0.0; 3],
            end: None,
            end_velocity: [0.0; 3],
        })
    }

    /// Lets the bone lag behind its animated position. Steps are capped so a pause cannot fling it.
    fn step(&mut self, target: M4, dt: f32) -> M4 {
        let dt = dt.min(0.05);
        let mut m = target;
        if self.moves {
            let (p, v) = spring(self.position.unwrap_or(target.translation()), self.velocity, target.translation(), self.move_stiffness, self.move_friction, dt);
            (self.position, self.velocity) = (Some(p), v);
            m.0[12..15].copy_from_slice(&p);
        }
        if self.turns {
            let goal = m.point(self.tip);
            let (e, v) = spring(self.end.unwrap_or(goal), self.end_velocity, goal, self.turn_stiffness, self.turn_friction, dt);
            (self.end, self.end_velocity) = (Some(e), v);
            let at = m.translation();
            let angle = |p: V3| (p[1] - at[1]).atan2(p[0] - at[0]);
            let turn = M4::euler([0.0, 0.0, angle(e) - angle(goal)]);
            m.0[12..15].copy_from_slice(&[0.0; 3]);
            m = m.then(&turn);
            m.0[12..15].copy_from_slice(&at);
        }
        m
    }
}

fn spring(p: V3, v: V3, goal: V3, stiffness: f32, friction: f32, dt: f32) -> (V3, V3) {
    let v = scale(add(v, scale(sub(goal, p), stiffness * dt)), (-friction * dt).exp());
    (add(p, scale(v, dt)), v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use formats::mdl::{Animation, Bone};

    fn arm() -> Puppet {
        let bone = |name: &str, parent, x: f32| Bone { name: name.into(), parent, local: M4::translate([x, 0.0, 0.0]).0, physics: None };
        let key = |x: f32, a: f32| Key { pos: [x, 0.0, 0.0], angles: [0.0, 0.0, a], scale: [1.0; 3] };
        let turn = std::f32::consts::FRAC_PI_2;
        Puppet::new(Rc::new(Mdl {
            bones: vec![bone("a", None, 10.0), bone("b", Some(0), 5.0)],
            animations: vec![Animation {
                id: 7,
                name: "turn".into(),
                mode: Mode::Single,
                fps: 1.0,
                length: 2,
                tracks: vec![vec![key(10.0, 0.0), key(10.0, turn * 0.5), key(10.0, turn)], vec![]],
            }],
            ..Default::default()
        }))
    }

    #[test]
    fn rest_pose_moves_nothing_and_animation_turns_children() {
        let mut p = arm();
        let m = |p: &Puppet, b: usize| M4(std::array::from_fn(|i| if i % 4 == 3 { (i == 15) as u8 as f32 } else { p.skin[b * 16 + i] }));
        assert_eq!(m(&p, 1).point([15.0, 1.0, 0.0]), [15.0, 1.0, 0.0]);
        p.add_layer(&json::parse(br#"{"animation":7}"#).unwrap()).unwrap();
        p.advance(5.0);
        let at = m(&p, 1).point([15.0, 0.0, 0.0]);
        assert!((at[0] - 10.0).abs() < 1e-4 && (at[1] - 5.0).abs() < 1e-4, "{at:?}");
        assert!(!p.moving());
    }

    #[test]
    fn scripts_turn_bones() {
        let mut p = arm();
        p.turn_bone(1, [0.0, 0.0, std::f32::consts::FRAC_PI_2]);
        p.turn_bone(0, [f32::NAN; 3]);
        p.turn_bone(9, [0.0; 3]);
        p.advance(0.0);
        let at = p.world[1].point([1.0, 0.0, 0.0]);
        assert!((at[0] - 15.0).abs() < 1e-5 && (at[1] - 1.0).abs() < 1e-5, "{at:?}");
        // An hour at 60 frames per second.
        for i in 0..216_000 {
            let a = (i as f32 * 0.01).sin();
            p.turn_bone(0, [a * 0.3, a * 0.2, a]);
            p.turn_bone(1, [a * 0.1, a, a * 0.7]);
            p.advance(0.0);
        }
        let m = p.get_bone(1, true).unwrap();
        assert_eq!(m.translation(), [5.0, 0.0, 0.0]);
        assert!((crate::math::length(m.row(0)) - 1.0).abs() < 1e-3, "{m:?}");
    }

    #[test]
    fn matrices_split_and_rebuild() {
        let m = M4::trs([1.0, 2.0, 3.0], [0.3, -0.4, 2.0], [2.0, 1.0, 0.5]);
        let k = split(&m.0);
        let back = M4::trs(k.pos, k.angles, k.scale);
        assert!(m.0.iter().zip(back.0).all(|(a, b)| (a - b).abs() < 1e-5), "{k:?}");
    }
}
