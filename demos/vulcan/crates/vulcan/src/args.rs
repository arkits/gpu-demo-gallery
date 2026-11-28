//! `bin/args.txt` (`0x40e6f0`): the scene file, window width and height, colour/depth/stencil
//! bits, samples, fullscreen, and the most idle seconds. `//` starts a comment.

pub struct Args {
    pub model: String,
    pub window: (u32, u32),
    pub idle: f64,
}

pub fn tokens(s: &str) -> Vec<String> {
    let mut out = vec![];
    for line in s.lines() {
        let line = match line.find("//") {
            Some(i) => &line[..i],
            None => line,
        };
        for t in line.split(|c: char| c.is_whitespace() || c == ',') {
            if !t.is_empty() {
                out.push(t.to_string());
            }
        }
    }
    out
}

pub fn parse(s: &str) -> Option<Args> {
    let t = tokens(s);
    let model = t.first()?.clone();
    let w = t.get(1)?.parse().ok()?;
    let h = t.get(2)?.parse().ok()?;
    let idle = t.get(8).and_then(|x| x.parse().ok()).unwrap_or(60.0);
    Some(Args { model, window: (w, h), idle })
}
