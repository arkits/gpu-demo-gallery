//! Bytes of a material shader record after the material binding arrays.
use apollo_11::ue::{Assets, PakFile};
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let pak = PakFile::open(std::path::Path::new("data/Lunar/Content/Paks/Lunar-WindowsNoEditor.pak")).unwrap();
    let a = Assets::new(Box::new(pak));
    let (p, i) = a.object(&args[1]).unwrap();
    let m = apollo_11::ue::mat::load(&p, i, &p.path).unwrap();
    let sm = m.shader_map.unwrap();
    for s in &sm.shaders {
        if s.ty == args[2] {
            let rec = &s.record;
            let mut o = 6;
            let ncoll = u32::from_le_bytes(rec[o..o + 4].try_into().unwrap()) as usize;
            o += 4 + ncoll * 6;
            for _ in 0..4 {
                let n = u32::from_le_bytes(rec[o..o + 4].try_into().unwrap()) as usize;
                o += 4 + n * 8;
            }
            println!("{} arrays end {o} of {} (dxbc at {:?})", s.ty, rec.len(), rec.windows(4).position(|w| w == b"DXBC"));
            let pairs: Vec<(u16, u16)> = (0..48).map(|k| (u16::from_le_bytes([rec[o + k * 4], rec[o + k * 4 + 1]]), u16::from_le_bytes([rec[o + k * 4 + 2], rec[o + k * 4 + 3]]))).collect();
            println!("{pairs:?}");
            let pat = if s.ty.ends_with("VS") { [0x80u8, 0, 0x40, 0, 0, 0] } else { [0x20u8, 0, 0x40, 0, 0, 0] };
            let at = rec.windows(6).position(|w| w == pat);
            println!("ScreenToDecal pattern at {at:?}; bytes {:02x?}", at.map(|a| &rec[a.saturating_sub(12)..a + 18]));
        }
    }
}
