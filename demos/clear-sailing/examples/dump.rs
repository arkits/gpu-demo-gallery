//! Prints a scene file as text, eliding long arrays: `dump FILE`.
use clear_sailing::nmb::{Node, Value, read_binary};
fn show(n: &Node, d: usize) {
    let p = "  ".repeat(d);
    println!("{p}{} {} {{", n.kind, n.name);
    for (k, v) in &n.fields {
        match v {
            Value::Node(c) => {
                println!("{p}  {k}:");
                show(c, d + 2)
            }
            Value::Nodes(cs) => {
                println!("{p}  {k}: [{}]", cs.len());
                for c in cs {
                    show(c, d + 2)
                }
            }
            Value::Floats(f) if f.len() > 16 => {
                println!("{p}  {k}: floats[{}] {:?}..", f.len(), &f[..8])
            }
            Value::Ints(f) if f.len() > 16 => {
                println!("{p}  {k}: ints[{}] {:?}..", f.len(), &f[..8])
            }
            Value::Texts(t) if t.len() > 40 => {
                println!("{p}  {k}: texts[{}] {:?}..", t.len(), &t[..5])
            }
            v => println!("{p}  {k}: {v:?}"),
        }
    }
    println!("{p}}}");
}
fn main() {
    let a = std::env::args().nth(1).unwrap();
    let d = std::fs::read(a).unwrap();
    show(&read_binary(&d).unwrap(), 0);
}
