//! `bin/args.txt`, read word by word as 0x409b50 does ("//" starts a comment).
use crate::Error;

#[derive(Clone, Debug)]
pub struct Args {
    pub windowed: (u32, u32),
    pub aa: u32,
    pub mip_bias: f32,
    pub uber: i32,
    pub vines: bool,
    pub cull_floaters: bool,
    pub bugs: bool,
    pub rainbows: bool,
    pub logo: bool,
    pub help_button: bool,
    pub grid: i32,
    pub vert_mult: f32,
    pub lichens: i32,
    pub aniso: u16,
    pub start_preset: i32,
    /// Cumulative motif probabilities (five).
    pub motif: [f32; 5],
    /// Per lichen: bump scale, displacement scale, and cumulative probability
    /// within each motif.
    pub bump: [f32; 22],
    pub disp: [f32; 22],
    pub motif_tex: [[f32; 22]; 5],
}

impl Args {
    pub fn parse(text: &str) -> Result<Self, Error> {
        // The scene files come first, up to an empty line.
        let mut lines = text.lines();
        for l in lines.by_ref() {
            if l.trim().is_empty() {
                break;
            }
        }
        let words: Vec<&str> = lines
            .map(|l| l.split("//").next().unwrap_or(""))
            .flat_map(str::split_whitespace)
            .collect();
        let mut w = words.into_iter();
        let mut next = || w.next().ok_or("args.txt is cut short");
        let b = |s: &str| s.eq_ignore_ascii_case("true");
        let f = |s: &str| s.parse::<f32>().map_err(|e| format!("args.txt {s}: {e}"));
        let i = |s: &str| s.parse::<i32>().map_err(|e| format!("args.txt {s}: {e}"));
        let _fullscreen = next()?;
        let _fs = (next()?, next()?);
        let windowed = (i(next()?)? as u32, i(next()?)? as u32);
        let _pixel = next()?;
        let _bits = (next()?, next()?, next()?);
        let _best = next()?;
        let _vsync = next()?;
        let aa = i(next()?)? as u32;
        let _super = next()?;
        let mip_bias = f(next()?)?;
        let uber = i(next()?)?;
        let vines = b(next()?);
        let cull_floaters = b(next()?);
        let bugs = b(next()?);
        let rainbows = b(next()?);
        let logo = b(next()?);
        let help_button = b(next()?);
        let _capture = next()?;
        let _capkeys = next()?;
        let _hal = next()?;
        let _bytes = next()?;
        let grid = i(next()?)?;
        let vert_mult = f(next()?)?;
        let lichens = i(next()?)?.min(22);
        let aniso = i(next()?)? as u16;
        let start_preset = i(next()?)?;
        let mut motif = [0f32; 5];
        for m in &mut motif {
            *m = f(next()?)?;
        }
        let sum: f32 = motif.iter().sum();
        for m in &mut motif {
            *m /= sum;
        }
        for k in 1..5 {
            motif[k] += motif[k - 1];
        }
        let mut bump = [0f32; 22];
        let mut disp = [0f32; 22];
        let mut motif_tex = [[0f32; 22]; 5];
        for t in 0..22 {
            bump[t] = f(next()?)?;
            disp[t] = f(next()?)?;
            for m in &mut motif_tex {
                m[t] = f(next()?)?;
            }
        }
        for m in &mut motif_tex {
            let n = lichens as usize;
            let s: f32 = m[..n].iter().sum();
            for v in &mut m[..n] {
                *v /= s;
            }
            for k in 1..n {
                m[k] += m[k - 1];
            }
            for v in &mut m[n..] {
                *v = 0.0;
            }
        }
        if next()? != "cheese" {
            return Err("args.txt: no 'cheese' at the end".into());
        }
        Ok(Self {
            windowed,
            aa,
            mip_bias,
            uber,
            vines,
            cull_floaters,
            bugs,
            rainbows,
            logo,
            help_button,
            grid,
            vert_mult,
            lichens,
            aniso,
            start_preset,
            motif,
            bump,
            disp,
            motif_tex,
        })
    }

    /// The volume sizes 0x409b50 derives: grid (multiple of 16, 24..192),
    /// MC ring, and volume depth.
    pub fn sizes(&self) -> (i32, i32, i32) {
        let g = ((self.grid & 0xfff0).min(0xc0)).max(0x18);
        let ring = ((g as f32 * self.vert_mult) as i32) & 0xfff0;
        let mut depth = (ring + 0x39) & 0xfff0;
        let mut ring = ring;
        if depth > 0x180 {
            depth = 0x180;
            ring = (depth - 0x32) & 0xfff0;
        }
        (g, ring, depth)
    }
}
