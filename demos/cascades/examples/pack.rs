//! Packs the demo files the port needs, split for the 25 MiB Pages limit:
//! `pack DATA OUTDIR`; `pack DATA OUTDIR verify`. Parts hold 28 MB raw at most.
use cascades::{Error, data::Files};

/// Raw bytes at most in one part.
const PART: usize = 28 << 20;

fn main() -> Result<(), Error> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [data, out, rest @ ..] = args.as_slice() else {
        return Err("usage: pack DATA OUTDIR [verify]".into());
    };
    let files = Files::from_path(std::path::Path::new(data))?;
    let part = |n: usize| std::path::Path::new(out).join(format!("cascades-{n}.pack"));
    match rest.first().map(String::as_str) {
        None => {
            std::fs::create_dir_all(out)?;
            for (n, p) in parts(&files)?.iter().enumerate() {
                std::fs::write(part(n), p)?;
            }
            Ok(())
        }
        Some("verify") => {
            let mut all = Files::default();
            let mut n = 0;
            while part(n).exists() {
                all.extend(&std::fs::read(part(n))?)?;
                n += 1;
            }
            for f in files.names() {
                if all.get(&f)? != files.get(&f)? {
                    return Err(format!("{f} differs").into());
                }
            }
            if all.names().len() != files.names().len() {
                return Err("packs hold other files".into());
            }
            println!("{n}: {} files match", files.names().len());
            Ok(())
        }
        Some(other) => Err(format!("unknown {other}").into()),
    }
}

fn parts(files: &Files) -> Result<Vec<Vec<u8>>, Error> {
    let mut groups: Vec<Vec<String>> = vec![Vec::new()];
    let mut size = 0;
    let mut names = files.names();
    names.sort_by_key(|n| std::cmp::Reverse(files.get(n).map(<[u8]>::len).unwrap_or(0)));
    for n in names {
        let len = files.get(&n)?.len();
        if size + len > PART && !groups.last().is_none_or(Vec::is_empty) {
            groups.push(Vec::new());
            size = 0;
        }
        groups.last_mut().expect("a group").push(n);
        size += len;
    }
    groups.iter().map(|g| files.pack_some(g)).collect()
}
