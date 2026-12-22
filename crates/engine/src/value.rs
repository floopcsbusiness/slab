//! Dynamic property values: plain, bound to a user property, keyframed or scripted.
use formats::json::{self, Value};
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Num(f32),
    Bool(bool),
    Vec([f32; 4], usize),
    Text(Rc<str>),
}

impl Val {
    pub fn from_json(v: &Value) -> Option<Self> {
        Some(match v {
            Value::Number(n) => Self::Num(n.as_f64()? as f32),
            Value::Bool(b) => Self::Bool(*b),
            Value::String(s) => Self::Text(s.as_str().into()),
            Value::Array(_) => {
                let f = json::floats(v)?;
                let mut a = [0.0; 4];
                a.iter_mut().zip(&f).for_each(|(a, f)| *a = *f);
                Self::Vec(a, f.len().min(4))
            }
            _ => return None,
        })
    }

    pub fn num(&self) -> Option<f32> {
        match self {
            Self::Num(n) => Some(*n),
            Self::Bool(b) => Some(*b as u8 as f32),
            Self::Vec(v, n) if *n > 0 => Some(v[0]),
            Self::Text(s) => s.split_whitespace().next()?.parse().ok(),
            _ => None,
        }
    }

    pub fn bool(&self) -> bool {
        match self {
            Self::Bool(b) => *b,
            Self::Text(s) => !matches!(&**s, "" | "0" | "false"),
            v => v.num().is_some_and(|n| n != 0.0),
        }
    }

    /// Components, and how many were really given.
    pub fn vec(&self) -> Option<([f32; 4], usize)> {
        match self {
            Self::Vec(v, n) => Some((*v, *n)),
            Self::Text(s) => {
                let mut a = [0.0; 4];
                let mut n = 0;
                for (slot, w) in a.iter_mut().zip(s.split([' ', ',']).filter(|w| !w.is_empty())) {
                    *slot = w.parse().ok()?;
                    n += 1;
                }
                (n > 0).then_some((a, n))
            }
            v => v.num().map(|n| ([n, 0.0, 0.0, 0.0], 1)),
        }
    }

    /// Three components; a single number fills all of them.
    pub fn v3(&self) -> Option<[f32; 3]> {
        let (v, n) = self.vec()?;
        Some(if n == 1 { [v[0]; 3] } else { [v[0], v[1], v[2]] })
    }

    pub fn floats(&self) -> Vec<f32> {
        self.vec().map(|(v, n)| v[..n].to_vec()).unwrap_or_default()
    }

    pub fn text(&self) -> String {
        match self {
            Self::Text(s) => s.to_string(),
            Self::Bool(b) => b.to_string(),
            Self::Num(n) => n.to_string(),
            Self::Vec(v, n) => v[..*n].iter().map(f32::to_string).collect::<Vec<_>>().join(" "),
        }
    }
}

/// A property as written in a scene file.
#[derive(Clone, Default, Debug)]
pub struct Setting {
    pub value: Option<Val>,
    pub user: Option<User>,
    pub script: Option<Script>,
    pub curve: Option<Rc<Curve>>,
}

#[derive(Clone, Debug)]
pub struct User {
    pub name: String,
    pub condition: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Script {
    pub source: Rc<str>,
    pub properties: Value,
}

impl Setting {
    pub fn parse(v: &Value) -> Self {
        let Some(o) = v.as_object() else {
            return Self { value: Val::from_json(v), ..Default::default() };
        };
        let user = match &o.get("user") {
            Some(Value::String(s)) => Some(User { name: s.clone(), condition: None }),
            Some(u) => u["name"].as_str().map(|n| User { name: n.into(), condition: u["condition"].as_str().map(str::to_owned) }),
            None => None,
        };
        let script = o.get("script").and_then(Value::as_str).filter(|s| !s.trim().is_empty()).map(|s| Script {
            source: s.into(),
            properties: o.get("scriptproperties").cloned().unwrap_or(Value::Null),
        });
        Self {
            value: o.get("value").and_then(Val::from_json),
            user,
            script,
            curve: o.get("animation").and_then(Curve::parse).map(Rc::new),
        }
    }

    pub fn dynamic(&self) -> bool {
        self.user.is_some() || self.script.is_some() || self.curve.is_some()
    }
}

impl User {
    /// The value a property takes when the user property is set to `v`.
    pub fn resolve(&self, v: &Val) -> Val {
        match &self.condition {
            Some(c) => Val::Bool(v.text() == *c || v.num().is_some_and(|n| c.parse() == Ok(n))),
            None => v.clone(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Play {
    Loop,
    Mirror,
    Single,
}

impl Play {
    pub fn parse(s: Option<&str>) -> Self {
        match s {
            Some("mirror") => Self::Mirror,
            Some("single") => Self::Single,
            _ => Self::Loop,
        }
    }

    /// Folds an ever-growing time into `0..=length`.
    pub fn fold(self, t: f32, length: f32) -> f32 {
        if length <= 0.0 {
            return 0.0;
        }
        match self {
            Self::Loop => t.rem_euclid(length),
            Self::Single => t.clamp(0.0, length),
            Self::Mirror => {
                let x = t.rem_euclid(length * 2.0);
                if x > length { length * 2.0 - x } else { x }
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Key {
    frame: f32,
    value: f32,
    back: [f32; 2],
    front: [f32; 2],
}

#[derive(Debug)]
pub struct Curve {
    channels: Vec<Vec<Key>>,
    pub fps: f32,
    pub length: f32,
    pub mode: Play,
    pub name: String,
    /// The curve is added to the property's own value instead of replacing it.
    pub relative: bool,
    pub start_paused: bool,
}

impl Curve {
    fn parse(v: &Value) -> Option<Self> {
        let handle = |h: &Value| {
            let on = json::boolean(&h["enabled"]).unwrap_or(false);
            let n = |k: &str| json::num(&h[k]).unwrap_or(0.0) as f32;
            if on { [n("x"), n("y")] } else { [0.0, 0.0] }
        };
        let channels: Vec<Vec<Key>> = (0..4)
            .map_while(|i| v[format!("c{i}")].as_array())
            .map(|keys| {
                let mut k: Vec<Key> = keys
                    .iter()
                    .filter_map(|k| {
                        Some(Key {
                            frame: json::num(&k["frame"])? as f32,
                            value: json::num(&k["value"])? as f32,
                            back: handle(&k["back"]),
                            front: handle(&k["front"]),
                        })
                    })
                    .collect();
                k.sort_by(|a, b| a.frame.total_cmp(&b.frame));
                k
            })
            .collect();
        let o = &v["options"];
        let flag = |k: &str| json::boolean(&o[k]).unwrap_or(false);
        (!channels.is_empty()).then(|| Self {
            channels,
            fps: json::num(&o["fps"]).unwrap_or(30.0) as f32,
            length: json::num(&o["length"]).unwrap_or(0.0) as f32,
            mode: Play::parse(o["mode"].as_str()),
            name: o["name"].as_str().unwrap_or("").into(),
            relative: json::boolean(&v["relative"]).unwrap_or(false) || flag("relative"),
            start_paused: flag("startpaused"),
        })
    }

    /// Value at a frame, added to `base` for relative curves.
    pub fn at(&self, frame: f32, base: &Val) -> Val {
        let mut out = [0.0; 4];
        let n = self.channels.len();
        for (o, keys) in out.iter_mut().zip(&self.channels) {
            *o = channel(keys, frame);
        }
        if self.relative
            && let Some((b, bn)) = base.vec()
        {
            let b = if bn == 1 { [b[0]; 4] } else { b };
            out.iter_mut().zip(b).take(n).for_each(|(o, b)| *o += b);
        }
        if n == 1 { Val::Num(out[0]) } else { Val::Vec(out, n) }
    }
}

fn channel(keys: &[Key], frame: f32) -> f32 {
    let i = keys.partition_point(|k| k.frame <= frame);
    let (Some(a), Some(b)) = (i.checked_sub(1).map(|i| keys[i]), keys.get(i)) else {
        // Before the first or after the last key.
        return keys.get(i.saturating_sub(1)).map_or(0.0, |k| k.value);
    };
    let span = b.frame - a.frame;
    // Handles are offsets from their key; clamp them so time never runs backwards.
    let (x1, x2) = (a.front[0].clamp(0.0, span), (span + b.back[0]).clamp(0.0, span));
    let (y0, y1, y2, y3) = (a.value, a.value + a.front[1], b.value + b.back[1], b.value);
    let bez = |t: f32, p0: f32, p1: f32, p2: f32, p3: f32| {
        let u = 1.0 - t;
        u * u * u * p0 + 3.0 * u * u * t * p1 + 3.0 * u * t * t * p2 + t * t * t * p3
    };
    let target = frame - a.frame;
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..24 {
        let mid = (lo + hi) * 0.5;
        if bez(mid, 0.0, x1, x2, span) < target { lo = mid } else { hi = mid }
    }
    bez((lo + hi) * 0.5, y0, y1, y2, y3)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings() {
        let s = Setting::parse(&json::parse(br#"{"user":{"name":"mode","condition":"2"},"value":false}"#).unwrap());
        let u = s.user.unwrap();
        assert_eq!(u.resolve(&Val::Text("2".into())), Val::Bool(true));
        assert_eq!(u.resolve(&Val::Num(2.0)), Val::Bool(true));
        assert_eq!(u.resolve(&Val::Text("3".into())), Val::Bool(false));
        assert_eq!(Val::Text("0.5 1 2".into()).v3(), Some([0.5, 1.0, 2.0]));
        assert_eq!(Val::Text("12:30".into()).vec(), None);
    }

    #[test]
    fn curves() {
        let c = Curve::parse(&json::parse(br#"{"c0":[{"frame":0,"value":1},{"frame":10,"value":3}],"options":{"fps":10,"length":10,"mode":"mirror"}}"#).unwrap()).unwrap();
        let at = |f| c.at(c.mode.fold(f, c.length), &Val::Num(0.0)).num().unwrap();
        assert!((at(5.0) - 2.0).abs() < 1e-3 && (at(15.0) - 2.0).abs() < 1e-3 && (at(20.0) - 1.0).abs() < 1e-3);
    }
}
