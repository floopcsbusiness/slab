use crate::Result;
pub use serde_json::{Map, Value};

/// Parses JSON as wallpaper authors actually ship it: optional BOM, `//` comments, trailing commas,
/// and raw control characters inside strings.
pub fn parse(bytes: &[u8]) -> Result<Value> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let text = String::from_utf8_lossy(bytes);
    match serde_json::from_str(&text) {
        Ok(v) => Ok(v),
        Err(e) => serde_json::from_str(&relax(&text)).map_err(|_| e.to_string()),
    }
}

fn relax(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    let mut in_str = false;
    while let Some(c) = it.next() {
        if in_str {
            match c {
                '\\' => {
                    out.push(c);
                    out.extend(it.next());
                }
                '"' => {
                    in_str = false;
                    out.push(c);
                }
                '\n' => out.push_str("\\n"),
                '\t' => out.push_str("\\t"),
                c if (c as u32) < 32 => {}
                c => out.push(c),
            }
            continue;
        }
        match c {
            '"' => {
                in_str = true;
                out.push(c);
            }
            '/' if it.peek() == Some(&'/') => {
                while it.peek().is_some_and(|&c| c != '\n') {
                    it.next();
                }
            }
            '}' | ']' => {
                let end = out.trim_end().len();
                if out[..end].ends_with(',') {
                    out.truncate(end - 1);
                }
                out.push(c);
            }
            c => out.push(c),
        }
    }
    out
}

/// Numbers may be stored as numbers, numeric strings or booleans.
pub fn num(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        Value::Bool(b) => Some(*b as u8 as f64),
        _ => None,
    }
}

pub fn boolean(v: &Value) -> Option<bool> {
    match v {
        Value::Bool(b) => Some(*b),
        Value::Number(n) => Some(n.as_f64()? != 0.0),
        Value::String(s) => match s.trim() {
            "true" | "1" => Some(true),
            "false" | "0" | "" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

/// `"1 2 3"` (or a plain number) to floats. Never returns more than 4 components.
pub fn floats(v: &Value) -> Option<Vec<f32>> {
    match v {
        Value::String(s) => {
            let v: Vec<f32> = s.split([' ', ',', '\t']).filter(|p| !p.is_empty()).map_while(|p| p.parse().ok()).take(4).collect();
            (!v.is_empty()).then_some(v)
        }
        Value::Array(a) => a.iter().map(|v| num(v).map(|n| n as f32)).collect::<Option<Vec<_>>>().filter(|v| !v.is_empty()),
        _ => num(v).map(|n| vec![n as f32]),
    }
}

/// Fixed-size vector. A single number fills every component; missing components come from `default`.
pub fn vec<const N: usize>(v: &Value, default: [f32; N]) -> [f32; N] {
    let Some(f) = floats(v) else { return default };
    let mut out = default;
    if f.len() == 1 {
        return [f[0]; N];
    }
    for (o, x) in out.iter_mut().zip(f) {
        *o = x;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tolerates_author_mistakes() {
        let v = parse(b"\xEF\xBB\xBF{\"a\": [1, 2,], // note\n \"b\": \"x//y\", }").unwrap();
        assert_eq!(v["a"][1], 2);
        assert_eq!(v["b"], "x//y");
        assert!(parse(b"{\"a\": ").is_err());
    }

    #[test]
    fn vectors() {
        assert_eq!(vec(&Value::from("1 2"), [9.0, 9.0, 9.0]), [1.0, 2.0, 9.0]);
        assert_eq!(vec(&Value::from(2), [0.0; 3]), [2.0; 3]);
        assert_eq!(vec(&Value::Null, [5.0; 2]), [5.0; 2]);
        assert_eq!(floats(&Value::from("abc")), None);
    }
}
