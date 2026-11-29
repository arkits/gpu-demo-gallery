//! Sound as the engine plays it (XAudio2 + X3DAudio, sound_voice.cpp 0x4bf470).
//!
//! A `wav` resource is u32 28 (header size), u32 data bytes, the PCM
//! WAVEFORMAT (tag, channels, rate, bytes/s, align, bits) and 4 unused bytes,
//! then 16-bit samples.
//!
//! A voice plays at gain 1 (+0x54). World.play_sound's fourth argument sets the
//! emitter's CurveDistanceScaler (+0x50, default 50) and the fifth makes it
//! positional: X3DAudioCalculate with a mono emitter and the volume curve
//! (0,1)–(1,0) at 0x57e7a0, so the gain falls linearly to 0 at the scaler's
//! distance, panned between the speakers by the emitter's azimuth around the
//! listener (World.set_listener's pose: x right, y forward, z up). Others play
//! at gain 1 on their own channels.

use glam::{Mat4, Vec3};

/// Decoded samples, interleaved.
pub struct Pcm {
    pub channels: u16,
    pub rate: u32,
    pub samples: Vec<f32>,
}

pub fn decode(d: &[u8]) -> Option<Pcm> {
    let u32_at = |o: usize| Some(u32::from_le_bytes(d.get(o..o + 4)?.try_into().ok()?));
    let u16_at = |o: usize| Some(u16::from_le_bytes(d.get(o..o + 2)?.try_into().ok()?));
    let header = u32_at(0)? as usize;
    let size = u32_at(4)? as usize;
    let (tag, channels, rate, bits) = (u16_at(8)?, u16_at(10)?, u32_at(12)?, u16_at(22)?);
    if tag != 1 || bits != 16 || channels == 0 {
        return None;
    }
    let body = d.get(header..(header + size).min(d.len()))?;
    let samples = body
        .chunks_exact(2)
        .map(|b| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0)
        .collect();
    Some(Pcm {
        channels,
        rate,
        samples,
    })
}

/// The default CurveDistanceScaler (0x4bf330).
pub const DEFAULT_SCALER: f32 = 50.0;

/// Left and right gains of a mono positional emitter heard by `listener`.
pub fn positional(listener: Mat4, pos: Vec3, scaler: f32) -> [f32; 2] {
    let local = listener.inverse().transform_point3(pos);
    let d = local.length();
    let gain = (1.0 - d / scaler.max(1e-6)).clamp(0.0, 1.0);
    // Azimuth in the listener's horizontal plane, right positive.
    let horizontal = local.x.hypot(local.y);
    let pan = if horizontal > 1e-6 {
        (local.x / horizontal).clamp(-1.0, 1.0)
    } else {
        0.0
    };
    let a = (pan + 1.0) * std::f32::consts::FRAC_PI_4;
    [gain * a.cos(), gain * a.sin()]
}
