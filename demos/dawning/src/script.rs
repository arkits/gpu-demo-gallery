//! R_Script, the text format of atiscript.txt, the chapters and the .kf object lists:
//! `[Name]` blocks holding `key = value;` lines or a `{ }` of further blocks, with
//! `#define`, `#include <file>` and C comments.
use std::collections::HashMap;

use crate::Error;

#[derive(Debug, Default, Clone)]
pub struct Block {
    pub name: String,
    pub vars: Vec<(String, String)>,
    pub children: Vec<Block>,
}

impl Block {
    /// The last value given for a key, without regard to case.
    pub fn get(&self, key: &str) -> Option<&str> {
        let v = self
            .vars
            .iter()
            .rev()
            .find(|(k, _)| k.eq_ignore_ascii_case(key));
        v.map(|(_, v)| v.as_str())
    }

    pub fn text(&self, key: &str, default: &str) -> String {
        self.get(key).unwrap_or(default).to_string()
    }

    pub fn float(&self, key: &str, default: f32) -> f32 {
        self.get(key).and_then(number).unwrap_or(default)
    }

    /// TRUE/FALSE, YES/NO, or a number.
    pub fn flag(&self, key: &str, default: bool) -> bool {
        match self.get(key) {
            Some(v) => truth(v),
            None => default,
        }
    }

    /// `(a, b, c)`.
    pub fn triple(&self, key: &str, default: [f32; 3]) -> [f32; 3] {
        let Some(v) = self.get(key) else {
            return default;
        };
        let v: Vec<f32> = v
            .trim_matches(|c| c == '(' || c == ')')
            .split(',')
            .filter_map(number)
            .collect();
        if v.len() == 3 {
            [v[0], v[1], v[2]]
        } else {
            default
        }
    }

    /// Children whose names start with `kind` (`[Light - Sun01]` is of kind "light").
    pub fn of<'a>(&'a self, kind: &'a str) -> impl Iterator<Item = &'a Block> + 'a {
        self.children
            .iter()
            .filter(move |b| b.kind().eq_ignore_ascii_case(kind))
    }

    pub fn child(&self, kind: &str) -> Option<&Block> {
        self.children
            .iter()
            .find(|b| b.kind().eq_ignore_ascii_case(kind))
    }

    /// The part of the name before " - ".
    pub fn kind(&self) -> &str {
        self.name.split('-').next().unwrap_or("").trim()
    }

    /// The part after " - ".
    pub fn title(&self) -> &str {
        self.name
            .split_once('-')
            .map(|(_, t)| t.trim())
            .unwrap_or(&self.name)
    }
}

pub fn number(v: &str) -> Option<f32> {
    v.trim().parse::<f32>().ok()
}

pub fn truth(v: &str) -> bool {
    let v = v.trim();
    v.eq_ignore_ascii_case("true")
        || v.eq_ignore_ascii_case("yes")
        || number(v).is_some_and(|n| n != 0.0)
}

fn strip_comments(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let b = s.as_bytes();
    let mut i = 0;
    let mut quoted = false;
    while i < b.len() {
        if b[i] == b'"' {
            quoted = !quoted;
        }
        if !quoted && b[i] == b'/' && b.get(i + 1) == Some(&b'/') {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if !quoted && b[i] == b'/' && b.get(i + 1) == Some(&b'*') {
            i += 2;
            while i + 1 < b.len() && !(b[i] == b'*' && b[i + 1] == b'/') {
                i += 1;
            }
            i += 2;
            continue;
        }
        if b[i] == b'\n' {
            quoted = false;
        }
        out.push(b[i] as char);
        i += 1;
    }
    out
}

/// Expands includes and defines into one text. `open` finds an included file by name.
fn preprocess(
    text: &str,
    open: &dyn Fn(&str) -> Option<String>,
    defines: &mut HashMap<String, String>,
    depth: usize,
) -> Result<String, Error> {
    let text = strip_comments(text);
    let mut out = String::new();
    for line in text.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("#define") {
            let rest = rest.trim();
            let (name, value) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
            defines.insert(name.to_ascii_lowercase(), value.trim().to_string());
            continue;
        }
        if let Some(rest) = t.strip_prefix("#include") {
            let name = rest
                .trim()
                .trim_matches(|c| c == '<' || c == '>' || c == '"');
            if depth > 8 {
                return Err("includes nest too deeply".into());
            }
            let inner = open(name).ok_or_else(|| format!("missing {name}"))?;
            out += &preprocess(&inner, open, defines, depth + 1)?;
            out.push('\n');
            continue;
        }
        out += line;
        out.push('\n');
    }
    Ok(out)
}

/// Splits into `[name]`, `{`, `}`, and `key = value;` items.
enum Item {
    Open(String),
    Begin,
    End,
    Var(String, String),
}

fn items(text: &str, defines: &HashMap<String, String>) -> Vec<Item> {
    let subst = |v: &str| -> String {
        let v = v.trim();
        let unq = v.trim_matches('"');
        if v.starts_with('"') {
            return unq.to_string();
        }
        // Defines apply to whole words.
        let mut out = String::new();
        let mut word = String::new();
        let flush = |w: &mut String, out: &mut String| {
            if !w.is_empty() {
                match defines.get(&w.to_ascii_lowercase()) {
                    Some(r) => *out += r,
                    None => *out += w,
                }
                w.clear();
            }
        };
        for c in v.chars() {
            if c.is_alphanumeric() || c == '_' || c == '.' || c == '-' {
                word.push(c);
            } else {
                flush(&mut word, &mut out);
                out.push(c);
            }
        }
        flush(&mut word, &mut out);
        out.trim().trim_matches('"').to_string()
    };
    let mut out = Vec::new();
    let b: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            c if c.is_whitespace() || c == ';' => i += 1,
            '[' => {
                let end = b[i..]
                    .iter()
                    .position(|&c| c == ']')
                    .map_or(b.len(), |e| i + e);
                out.push(Item::Open(
                    b[i + 1..end].iter().collect::<String>().trim().to_string(),
                ));
                i = end + 1;
            }
            '{' => {
                out.push(Item::Begin);
                i += 1;
            }
            '}' => {
                out.push(Item::End);
                i += 1;
            }
            _ => {
                // key = value up to ';' (or the end of the line when it has none).
                let mut j = i;
                let mut quoted = false;
                while j < b.len() {
                    let c = b[j];
                    if c == '"' {
                        quoted = !quoted;
                    }
                    if !quoted && (c == ';' || c == '\n' || c == '[' || c == '{' || c == '}') {
                        break;
                    }
                    j += 1;
                }
                let s: String = b[i..j].iter().collect();
                if let Some((k, v)) = s.split_once('=') {
                    out.push(Item::Var(k.trim().to_ascii_lowercase(), subst(v)));
                }
                i = if j < b.len() && b[j] == ';' {
                    j + 1
                } else {
                    j.max(i + 1)
                };
            }
        }
    }
    out
}

/// The top-level blocks of a script.
pub fn parse(text: &str, open: &dyn Fn(&str) -> Option<String>) -> Result<Vec<Block>, Error> {
    let mut defines = HashMap::new();
    let text = preprocess(text, open, &mut defines, 0)?;
    let list = items(&text, &defines);
    // A stack of containers; each holds the blocks opened in it.
    let mut stack: Vec<Vec<Block>> = vec![Vec::new()];
    let mut names: Vec<String> = Vec::new();
    for it in list {
        match it {
            Item::Open(name) => stack.last_mut().unwrap().push(Block {
                name,
                ..Default::default()
            }),
            Item::Begin => {
                // The block just opened takes the braces' content as children.
                let name = stack.last().and_then(|s| s.last()).map(|b| b.name.clone());
                names.push(name.unwrap_or_default());
                stack.push(Vec::new());
            }
            Item::End => {
                if stack.len() < 2 {
                    continue;
                }
                let children = stack.pop().unwrap();
                names.pop();
                match stack.last_mut().unwrap().last_mut() {
                    Some(parent) => parent.children = children,
                    None => stack.last_mut().unwrap().extend(children),
                }
            }
            Item::Var(k, v) => {
                if let Some(b) = stack.last_mut().unwrap().last_mut() {
                    b.vars.push((k, v));
                }
            }
        }
    }
    while stack.len() > 1 {
        let children = stack.pop().unwrap();
        if let Some(parent) = stack.last_mut().unwrap().last_mut() {
            parent.children = children;
        }
    }
    Ok(stack.pop().unwrap())
}
