//! Text scenes (`.nma`): `Scene { lights [ DirectionalLight name { field value ... } ] ... }`.
//!
//! A field is a name followed by its value: numbers and strings up to the next
//! identifier, one identifier (an enum), a `[ ... ]` list (comma-separated tuples or
//! nodes), or an inline node (`curve MayaCurve { ... }`). `//` and `/* */` are comments.

use std::fmt;

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Num(f64),
    Str(String),
    Ident(String),
    /// `[ a b , c d , ]`: tuples separated by commas.
    List(Vec<Vec<Item>>),
    Node(Box<Node>),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Node {
    pub kind: String,
    pub name: String,
    pub fields: Vec<(String, Vec<Item>)>,
}

#[derive(Debug)]
pub struct Error(pub String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl Node {
    pub fn field(&self, name: &str) -> Option<&[Item]> {
        self.fields
            .iter()
            .find(|f| f.0 == name)
            .map(|f| f.1.as_slice())
    }

    pub fn has(&self, name: &str) -> bool {
        self.field(name).is_some()
    }

    /// The numbers of a field (all of them, flattened through lists).
    pub fn nums(&self, name: &str) -> Vec<f64> {
        let mut v = Vec::new();
        if let Some(items) = self.field(name) {
            flatten_nums(items, &mut v);
        }
        v
    }

    pub fn num(&self, name: &str) -> Option<f64> {
        self.nums(name).first().copied()
    }

    pub fn f32_or(&self, name: &str, d: f32) -> f32 {
        self.num(name).map(|v| v as f32).unwrap_or(d)
    }

    pub fn vec<const N: usize>(&self, name: &str) -> Option<[f32; N]> {
        let n = self.nums(name);
        if n.len() < N {
            return None;
        }
        let mut a = [0.0; N];
        for i in 0..N {
            a[i] = n[i] as f32;
        }
        Some(a)
    }

    /// A string or identifier value.
    pub fn str(&self, name: &str) -> Option<&str> {
        match self.field(name)?.first()? {
            Item::Str(s) | Item::Ident(s) => Some(s),
            _ => None,
        }
    }

    pub fn strs(&self, name: &str) -> Vec<&str> {
        let mut v = Vec::new();
        if let Some(items) = self.field(name) {
            for it in items {
                match it {
                    Item::Str(s) | Item::Ident(s) => v.push(s.as_str()),
                    Item::List(l) => {
                        for t in l {
                            for x in t {
                                if let Item::Str(s) | Item::Ident(s) = x {
                                    v.push(s.as_str());
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        v
    }

    /// Nodes in a field (a list of nodes or one inline node).
    pub fn nodes(&self, name: &str) -> Vec<&Node> {
        let mut v = Vec::new();
        if let Some(items) = self.field(name) {
            collect_nodes(items, &mut v);
        }
        v
    }

    pub fn node(&self, name: &str) -> Option<&Node> {
        self.nodes(name).into_iter().next()
    }

    /// List tuples of a field, as numbers.
    pub fn tuples(&self, name: &str) -> Vec<Vec<f64>> {
        let mut out = Vec::new();
        if let Some(items) = self.field(name) {
            for it in items {
                if let Item::List(l) = it {
                    for t in l {
                        let mut v = Vec::new();
                        flatten_nums(t, &mut v);
                        out.push(v);
                    }
                }
            }
        }
        out
    }

    pub fn walk<'a>(&'a self, f: &mut impl FnMut(&'a Node)) {
        f(self);
        for (_, items) in &self.fields {
            for n in item_nodes(items) {
                n.walk(f);
            }
        }
    }
}

fn item_nodes(items: &[Item]) -> Vec<&Node> {
    let mut v = Vec::new();
    collect_nodes(items, &mut v);
    v
}

fn collect_nodes<'a>(items: &'a [Item], v: &mut Vec<&'a Node>) {
    for it in items {
        match it {
            Item::Node(n) => v.push(n),
            Item::List(l) => {
                for t in l {
                    collect_nodes(t, v);
                }
            }
            _ => {}
        }
    }
}

fn flatten_nums(items: &[Item], v: &mut Vec<f64>) {
    for it in items {
        match it {
            Item::Num(x) => v.push(*x),
            Item::List(l) => {
                for t in l {
                    flatten_nums(t, v);
                }
            }
            _ => {}
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Comma,
    Str(String),
    Num(f64),
    Ident(String),
}

fn tokenize(s: &str) -> Result<Vec<Tok>, Error> {
    let b = s.as_bytes();
    let mut i = 0;
    let mut out = Vec::new();
    while i < b.len() {
        let c = b[i];
        match c {
            b' ' | b'\t' | b'\r' | b'\n' | 0 => i += 1,
            b'/' if b.get(i + 1) == Some(&b'/') => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                i += 2;
                while i + 1 < b.len() && !(b[i] == b'*' && b[i + 1] == b'/') {
                    i += 1;
                }
                i += 2;
            }
            b'{' => {
                out.push(Tok::LBrace);
                i += 1
            }
            b'}' => {
                out.push(Tok::RBrace);
                i += 1
            }
            b'[' => {
                out.push(Tok::LBracket);
                i += 1
            }
            b']' => {
                out.push(Tok::RBracket);
                i += 1
            }
            b',' => {
                out.push(Tok::Comma);
                i += 1
            }
            b'"' => {
                let st = i + 1;
                i += 1;
                while i < b.len() && b[i] != b'"' {
                    i += 1;
                }
                out.push(Tok::Str(String::from_utf8_lossy(&b[st..i]).into_owned()));
                i += 1;
            }
            _ => {
                let st = i;
                while i < b.len()
                    && !matches!(
                        b[i],
                        b' ' | b'\t' | b'\r' | b'\n' | b'{' | b'}' | b'[' | b']' | b',' | b'"'
                    )
                {
                    if b[i] == b'/' && matches!(b.get(i + 1), Some(b'/') | Some(b'*')) {
                        break;
                    }
                    i += 1;
                }
                let w = String::from_utf8_lossy(&b[st..i]).into_owned();
                let first = w.as_bytes()[0];
                if first.is_ascii_digit()
                    || ((first == b'-' || first == b'+' || first == b'.') && w.len() > 1)
                {
                    if let Ok(v) = w.parse::<f64>() {
                        out.push(Tok::Num(v));
                        continue;
                    }
                }
                match w.as_str() {
                    "nan" | "-nan" => out.push(Tok::Num(f64::NAN)),
                    "inf" => out.push(Tok::Num(f64::INFINITY)),
                    "-inf" => out.push(Tok::Num(f64::NEG_INFINITY)),
                    _ => out.push(Tok::Ident(w)),
                }
            }
        }
    }
    Ok(out)
}

struct P {
    t: Vec<Tok>,
    p: usize,
}

impl P {
    fn peek(&self, k: usize) -> Option<&Tok> {
        self.t.get(self.p + k)
    }

    fn err<T>(&self, m: &str) -> Result<T, Error> {
        Err(Error(format!(
            "{m} at token {} ({:?})",
            self.p,
            self.peek(0)
        )))
    }

    /// `Kind [name] { fields }` with the cursor on `Kind`.
    fn node(&mut self) -> Result<Node, Error> {
        let kind = match self.peek(0) {
            Some(Tok::Ident(k)) => k.clone(),
            _ => return self.err("expected node kind"),
        };
        self.p += 1;
        let mut name = String::new();
        match self.peek(0) {
            Some(Tok::Ident(n)) | Some(Tok::Str(n)) => {
                name = n.clone();
                self.p += 1;
            }
            _ => {}
        }
        if self.peek(0) != Some(&Tok::LBrace) {
            return self.err("expected {");
        }
        self.p += 1;
        let mut n = Node {
            kind,
            name,
            fields: Vec::new(),
        };
        loop {
            match self.peek(0) {
                Some(Tok::RBrace) => {
                    self.p += 1;
                    return Ok(n);
                }
                Some(Tok::Ident(f)) => {
                    let f = f.clone();
                    self.p += 1;
                    let v = self.value()?;
                    n.fields.push((f, v));
                }
                Some(Tok::Comma) => self.p += 1,
                _ => return self.err("expected field"),
            }
        }
    }

    fn is_node_start(&self) -> bool {
        match (self.peek(0), self.peek(1), self.peek(2)) {
            (Some(Tok::Ident(_)), Some(Tok::LBrace), _) => true,
            (Some(Tok::Ident(_)), Some(Tok::Ident(_) | Tok::Str(_)), Some(Tok::LBrace)) => true,
            _ => false,
        }
    }

    fn value(&mut self) -> Result<Vec<Item>, Error> {
        let mut v = Vec::new();
        // First item: anything.
        match self.peek(0) {
            Some(Tok::LBracket) => {
                v.push(self.list()?);
                return Ok(v);
            }
            Some(Tok::Ident(_)) if self.is_node_start() => {
                v.push(Item::Node(Box::new(self.node()?)));
                return Ok(v);
            }
            Some(Tok::Ident(s)) => {
                v.push(Item::Ident(s.clone()));
                self.p += 1;
                return Ok(v);
            }
            Some(Tok::Num(_)) | Some(Tok::Str(_)) => {}
            _ => return self.err("expected value"),
        }
        loop {
            match self.peek(0) {
                Some(Tok::Num(x)) => {
                    v.push(Item::Num(*x));
                    self.p += 1;
                }
                Some(Tok::Str(s)) => {
                    v.push(Item::Str(s.clone()));
                    self.p += 1;
                }
                _ => return Ok(v),
            }
        }
    }

    fn list(&mut self) -> Result<Item, Error> {
        self.p += 1;
        let mut groups = Vec::new();
        let mut cur = Vec::new();
        loop {
            match self.peek(0) {
                Some(Tok::RBracket) => {
                    self.p += 1;
                    if !cur.is_empty() {
                        groups.push(cur);
                    }
                    return Ok(Item::List(groups));
                }
                Some(Tok::Comma) => {
                    self.p += 1;
                    groups.push(std::mem::take(&mut cur));
                }
                Some(Tok::Num(x)) => {
                    cur.push(Item::Num(*x));
                    self.p += 1;
                }
                Some(Tok::Str(s)) => {
                    cur.push(Item::Str(s.clone()));
                    self.p += 1;
                }
                Some(Tok::Ident(_)) if self.is_node_start() => {
                    cur.push(Item::Node(Box::new(self.node()?)));
                }
                Some(Tok::Ident(s)) => {
                    cur.push(Item::Ident(s.clone()));
                    self.p += 1;
                }
                Some(Tok::LBracket) => cur.push(self.list()?),
                _ => return self.err("unterminated list"),
            }
        }
    }
}

/// Parse a whole file (`Scene { ... }`).
pub fn parse(text: &str) -> Result<Node, Error> {
    let mut p = P {
        t: tokenize(text)?,
        p: 0,
    };
    let n = p.node()?;
    Ok(n)
}
