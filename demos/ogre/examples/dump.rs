//! Prints a scene tree: `dump FILE.nmb [max floats]`.
use ogre::tree::{Node, Value, read_binary};

fn show(n: &Node, depth: usize, max: usize) {
    let pad = "  ".repeat(depth);
    println!("{pad}{} '{}'", n.kind, n.name);
    for (k, v) in &n.fields {
        match v {
            Value::Node(c) => {
                println!("{pad}  .{k}:");
                show(c, depth + 2, max)
            }
            Value::Nodes(cs) => {
                println!("{pad}  .{k}: [{}]", cs.len());
                for c in cs {
                    show(c, depth + 2, max)
                }
            }
            Value::Floats(f) if f.len() > max => {
                println!("{pad}  .{k} = floats[{}] {:?}..", f.len(), &f[..max])
            }
            Value::Ints(f) if f.len() > max => {
                println!("{pad}  .{k} = ints[{}] {:?}..", f.len(), &f[..max])
            }
            Value::Texts(f) if f.len() > max => {
                println!("{pad}  .{k} = texts[{}] {:?}..", f.len(), &f[..max])
            }
            v => println!("{pad}  .{k} = {v:?}"),
        }
    }
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let max = a.get(1).and_then(|m| m.parse().ok()).unwrap_or(8);
    let n = read_binary(&std::fs::read(&a[0]).unwrap()).unwrap();
    show(&n, 0, max);
}
