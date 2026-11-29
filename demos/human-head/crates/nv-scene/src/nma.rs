//! The viewer's text scenes (`.nma`, here `menu.nma`): `Kind name { field value ... }`, lists
//! in `[ ]`, `//` comments. A field's value is every token up to the next of the kind's field
//! names, so it is read without knowing its type: numbers become a vector, a quoted string a
//! string, a word (an enum such as `lower_left` or `ps_4_0`) a word, `[ ... ]` nodes.
use crate::schema::{Class, HUMAN_HEAD};
use crate::{Error, Node, Value};

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Word(String),
    Str(String),
    Num(f32),
    Open,
    Close,
    LBracket,
    RBracket,
}

fn lex(text: &str) -> Result<Vec<(usize, Tok)>, Error> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c.is_ascii_whitespace() {
            i += 1;
        } else if c == b'/' && b.get(i + 1) == Some(&b'/') {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
        } else if c == b'/' && b.get(i + 1) == Some(&b'*') {
            let end = text[i + 2..].find("*/").ok_or(Error {
                at: i,
                message: "unclosed comment".into(),
            })?;
            i += end + 4;
        } else if c == b'"' {
            let end = text[i + 1..].find('"').ok_or(Error {
                at: i,
                message: "unclosed string".into(),
            })?;
            out.push((i, Tok::Str(text[i + 1..i + 1 + end].to_owned())));
            i += end + 2;
        } else if c == b'{' || c == b'}' || c == b'[' || c == b']' {
            out.push((
                i,
                [Tok::Open, Tok::Close, Tok::LBracket, Tok::RBracket]
                    [b"{}[]".iter().position(|&x| x == c).unwrap()]
                .clone(),
            ));
            i += 1;
        } else {
            let s = i;
            while i < b.len() && !b[i].is_ascii_whitespace() && !b"{}[]\"".contains(&b[i]) {
                i += 1;
            }
            let w = &text[s..i];
            match w.parse::<f32>() {
                Ok(v)
                    if w.starts_with(|c: char| {
                        c.is_ascii_digit() || c == '-' || c == '.' || c == '+'
                    }) =>
                {
                    out.push((s, Tok::Num(v)))
                }
                _ => out.push((s, Tok::Word(w.to_owned()))),
            }
        }
    }
    Ok(out)
}

struct P {
    t: Vec<(usize, Tok)>,
    i: usize,
}

impl P {
    fn fail<T>(&self, m: impl Into<String>) -> Result<T, Error> {
        Err(Error {
            at: self.t.get(self.i).map_or(usize::MAX, |t| t.0),
            message: m.into(),
        })
    }
    fn peek(&self) -> Option<&Tok> {
        self.t.get(self.i).map(|t| &t.1)
    }
    fn next(&mut self) -> Option<Tok> {
        let t = self.t.get(self.i).map(|t| t.1.clone());
        self.i += 1;
        t
    }

    fn node(&mut self) -> Result<Node, Error> {
        let Some(Tok::Word(kind)) = self.next() else {
            return self.fail("expected a node kind");
        };
        let Some(&(_, kname, fields)) = HUMAN_HEAD.iter().find(|c: &&Class| c.1 == kind) else {
            return self.fail(format!("unknown kind {kind}"));
        };
        let mut node = Node {
            kind: kname,
            name: String::new(),
            fields: vec![],
        };
        match self.next() {
            Some(Tok::Word(n)) => {
                node.name = n;
                if self.next() != Some(Tok::Open) {
                    return self.fail("expected {");
                }
            }
            Some(Tok::Open) => {}
            _ => return self.fail("expected a name or {"),
        }
        loop {
            match self.next() {
                Some(Tok::Close) => return Ok(node),
                Some(Tok::Word(f)) => {
                    let Some(&(fname, _)) = fields.iter().find(|x| x.0 == f) else {
                        return self.fail(format!("{kname} has no field {f}"));
                    };
                    let v = self.value(fields)?;
                    node.fields.push((fname, v));
                }
                _ => return self.fail(format!("expected a field of {kname}")),
            }
        }
    }

    fn value(&mut self, fields: &[(&'static str, crate::Ty)]) -> Result<Value, Error> {
        if self.peek() == Some(&Tok::LBracket) {
            self.i += 1;
            let mut v = Vec::new();
            while self.peek() != Some(&Tok::RBracket) {
                if self.peek().is_none() {
                    return self.fail("unclosed [");
                }
                v.push(self.node()?);
            }
            self.i += 1;
            return Ok(Value::Many(v));
        }
        let mut nums = Vec::new();
        let mut strs = Vec::new();
        let mut words = Vec::new();
        loop {
            match self.peek() {
                Some(Tok::Num(n)) => nums.push(*n),
                Some(Tok::Str(s)) => strs.push(s.clone()),
                Some(Tok::Word(w)) if !fields.iter().any(|f| f.0 == w) => words.push(w.clone()),
                _ => break,
            }
            self.i += 1;
        }
        Ok(match (nums.len(), strs.len(), words.len()) {
            (n, 0, 0) if n > 0 => Value::Vector(nums),
            (0, 1, 0) => Value::Str(strs.remove(0)),
            (0, 0, 1) => Value::Word(words.remove(0)),
            (0, s, 0) if s > 1 => Value::Strs(strs),
            _ => return self.fail("mixed or empty value"),
        })
    }
}

/// Reads a whole text scene; anything after the root node is an error.
pub fn read(text: &str) -> Result<Node, Error> {
    let mut p = P {
        t: lex(text)?,
        i: 0,
    };
    let n = p.node()?;
    if p.i != p.t.len() {
        return p.fail("text after the scene");
    }
    Ok(n)
}
