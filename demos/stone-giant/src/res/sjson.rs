//! BitSquid's compiled config (binary SJSON): nodes are (type u32, payload u32);
//! 0 nil, 1 bool, 2 integer, 3 float, 4 string offset, 5 array, 6 object.

use super::reader::Rd;

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Nil,
    Bool(bool),
    Int(i32),
    Float(f32),
    Str(String),
    Array(Vec<Value>),
    Object(Vec<(String, Value)>),
}

fn cstr(d: &[u8], off: usize) -> String {
    let end = d[off.min(d.len())..]
        .iter()
        .position(|&b| b == 0)
        .map_or(d.len(), |e| off + e);
    String::from_utf8_lossy(&d[off.min(end)..end]).into_owned()
}

fn node(d: &[u8], t: u32, v: u32, depth: u32) -> Value {
    if depth > 64 {
        return Value::Nil;
    }
    match t {
        1 => Value::Bool(v & 0xff != 0),
        2 => Value::Int(v as i32),
        3 => Value::Float(f32::from_bits(v)),
        4 => Value::Str(cstr(d, v as usize)),
        5 => {
            let mut r = Rd::at(d, v as usize);
            let et = r.u32();
            let n = r.count();
            Value::Array((0..n).map(|_| node(d, et, r.u32(), depth + 1)).collect())
        }
        6 => {
            let mut r = Rd::at(d, v as usize);
            let n = r.count();
            Value::Object(
                (0..n)
                    .map(|_| {
                        let k = r.u32();
                        let tt = r.u32();
                        let vv = r.u32();
                        (cstr(d, k as usize), node(d, tt, vv, depth + 1))
                    })
                    .collect(),
            )
        }
        _ => Value::Nil,
    }
}

pub fn parse(d: &[u8]) -> Value {
    let mut r = Rd::new(d);
    let t = r.u32();
    let v = r.u32();
    node(d, t, v, 0)
}

impl Value {
    pub fn get(&self, key: &str) -> &Value {
        static NIL: Value = Value::Nil;
        match self {
            Value::Object(o) => o.iter().find(|(k, _)| k == key).map_or(&NIL, |(_, v)| v),
            _ => &NIL,
        }
    }
    pub fn str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }
    pub fn num(&self) -> Option<f32> {
        match self {
            Value::Int(i) => Some(*i as f32),
            Value::Float(f) => Some(*f),
            _ => None,
        }
    }
    pub fn bool(&self) -> Option<bool> {
        match self {
            Value::Bool(b) => Some(*b),
            _ => None,
        }
    }
    pub fn array(&self) -> &[Value] {
        match self {
            Value::Array(a) => a,
            _ => &[],
        }
    }
    pub fn object(&self) -> &[(String, Value)] {
        match self {
            Value::Object(o) => o,
            _ => &[],
        }
    }
    pub fn is_nil(&self) -> bool {
        matches!(self, Value::Nil)
    }
}
