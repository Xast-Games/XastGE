use std::f32::consts::PI;

use glam::{UVec2, Vec2, Vec3};
use half::f16;

#[derive(Debug, Clone, PartialEq)]
pub struct SkyCapture {
    pub size: UVec2,
    pub texels: Vec<Vec3>,
}

impl SkyCapture {
    pub fn from_rgba16f(size: UVec2, bytes: &[u8]) -> SkyCapture {
        let texels = bytes
            .chunks_exact(8)
            .map(|texel| {
                let channel = |i: usize| f16::from_le_bytes([texel[2 * i], texel[2 * i + 1]]).to_f32();
                Vec3::new(channel(0), channel(1), channel(2))
            })
            .collect();
        SkyCapture { size, texels }
    }

    pub fn uniform(radiance: Vec3) -> SkyCapture {
        SkyCapture {
            size:   UVec2::ONE,
            texels: vec![radiance],
        }
    }

    pub fn radiance(&self, dir: Vec3) -> Vec3 {
        let size = self.size.as_ivec2();
        let at = sky_uv(dir) * self.size.as_vec2() - 0.5;
        let base = at.floor();
        let f = at - base;
        let base = base.as_ivec2();
        let texel = |dx: i32, dy: i32| {
            let x = (base.x + dx).rem_euclid(size.x);
            let y = (base.y + dy).clamp(0, size.y - 1);
            self.texels[(y * size.x + x) as usize]
        };
        let top = texel(0, 0).lerp(texel(1, 0), f.x);
        let bottom = texel(0, 1).lerp(texel(1, 1), f.x);
        top.lerp(bottom, f.y)
    }
}

pub fn sky_uv(dir: Vec3) -> Vec2 {
    let latitude = dir.y.clamp(-1.0, 1.0).asin();
    let v = 0.5 + 0.5 * latitude.signum() * (latitude.abs() / (PI * 0.5)).sqrt();
    Vec2::new(dir.z.atan2(dir.x) / (2.0 * PI) + 0.5, v)
}

pub fn encode_rgba16f(texels: &[Vec3]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(texels.len() * 8);
    for texel in texels {
        for channel in [texel.x, texel.y, texel.z, 1.0] {
            bytes.extend_from_slice(&f16::from_f32(channel).to_le_bytes());
        }
    }
    bytes
}
