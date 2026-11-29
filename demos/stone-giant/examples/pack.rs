//! Packs the demo's resources for the web, split for the 25 MiB Pages limit:
//! `pack DATA OUTDIR`, `pack DATA OUTDIR verify`. Each part is an ordinary
//! bundle (one language-0 variant per resource) of at most PART raw bytes, so
//! the player reads parts like the demo's own bundles.
use stone_giant::res::bundle::Bundles;

/// Raw bytes at most in one part: BC textures barely compress, so parts stay
/// below 25 MiB after xz.
const PART: usize = 22 << 20;

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [data, out, rest @ ..] = args.as_slice() else {
        return Err("usage: pack DATA OUTDIR [verify]".into());
    };
    let all = stone_giant::app::bundles_from_dir(std::path::Path::new(data))?;
    let part = |n: usize| std::path::Path::new(out).join(format!("stone-giant-{n}.pack"));
    match rest.first().map(String::as_str) {
        None => {
            std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
            let mut keys = all.keys();
            // Largest first, then fill: fewer, fuller parts.
            keys.sort_by_key(|k| std::cmp::Reverse(all.get(k.0, k.1).map_or(0, <[u8]>::len)));
            let mut groups: Vec<(Vec<(u64, u64)>, usize)> = Vec::new();
            for k in keys {
                let len = all.get(k.0, k.1).map_or(0, <[u8]>::len) + 28;
                match groups.iter_mut().find(|g| g.1 + len <= PART) {
                    Some(g) => {
                        g.0.push(k);
                        g.1 += len;
                    }
                    None => groups.push((vec![k], len)),
                }
            }
            for (n, (g, _)) in groups.iter().enumerate() {
                std::fs::write(part(n), bundle(&all, g)).map_err(|e| e.to_string())?;
            }
            println!("{} resources in {} parts", all.len(), groups.len());
            Ok(())
        }
        Some("verify") => {
            let mut b = Bundles::default();
            let mut n = 0;
            while part(n).exists() {
                stone_giant::app::add_pack(
                    &mut b,
                    &std::fs::read(part(n)).map_err(|e| e.to_string())?,
                )?;
                n += 1;
            }
            for k in all.keys() {
                if b.get(k.0, k.1) != all.get(k.0, k.1) {
                    return Err(format!("{:x}/{:x} differs", k.0, k.1));
                }
            }
            if b.len() != all.len() {
                return Err("packs hold other resources".into());
            }
            println!("{n}: {} resources match", all.len());
            Ok(())
        }
        Some(o) => Err(format!("unknown {o}")),
    }
}

fn bundle(all: &Bundles, keys: &[(u64, u64)]) -> Vec<u8> {
    let mut out = (keys.len() as u32).to_le_bytes().to_vec();
    for (t, n) in keys {
        out.extend(t.to_le_bytes());
        out.extend(n.to_le_bytes());
    }
    for (t, n) in keys {
        let d = all.get(*t, *n).unwrap();
        out.extend(t.to_le_bytes());
        out.extend(n.to_le_bytes());
        out.extend(1u32.to_le_bytes());
        out.extend(0u32.to_le_bytes());
        out.extend((d.len() as u32).to_le_bytes());
        out.extend(d);
    }
    out
}
