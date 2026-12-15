use std::{
    fs::File,
    io::BufWriter,
    path::{Path, PathBuf},
};

use glam::{UVec2, Vec3, Vec4};
use image::{ExtendedColorType, Rgb, RgbaImage, codecs::hdr::HdrEncoder};
use serde::{Deserialize, Serialize};

use crate::render::lighting::{LIGHTMAP_FACES, LightmapFace};

use super::bake::{Baked, DetailOcclusion};

pub const LIGHTMAP_VERSION: u32 = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LightmapFiles {
    pub image: PathBuf,
    pub directions: PathBuf,
    pub occlusion: PathBuf,
    pub manifest: PathBuf,
}

impl LightmapFiles {
    pub fn beside(scene: &Path) -> LightmapFiles {
        LightmapFiles {
            image:      scene.with_extension("lightmap.hdr"),
            directions: scene.with_extension("lightmap.dir.png"),
            occlusion:  scene.with_extension("lightmap.ao.png"),
            manifest:   scene.with_extension("lightmap.json"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Manifest {
    version: u32,
    texel: f32,
    size: UVec2,
    fingerprint: String,
    instances: Vec<ManifestInstance>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct ManifestInstance {
    key: String,
    faces: Vec<[Vec4; 3]>,
}

pub fn save(files: &LightmapFiles, baked: &Baked, texel: f32) -> Result<(), String> {
    let pixels: Vec<Rgb<f32>> = baked.texels.iter().map(|value| Rgb(value.to_array())).collect();
    let image = File::create(&files.image).map_err(|e| format!("Cannot create `{}`: {e}", files.image.display()))?;
    HdrEncoder::new(BufWriter::new(image))
        .encode(&pixels, baked.size.x as usize, baked.size.y as usize)
        .map_err(|e| format!("Cannot write `{}`: {e}", files.image.display()))?;
    RgbaImage::from_raw(baked.size.x, baked.size.y, encode_directions(&baked.directions))
        .ok_or_else(|| "Lightmap directions do not match the lightmap size".to_owned())?
        .save(&files.directions)
        .map_err(|e| format!("Cannot write `{}`: {e}", files.directions.display()))?;
    let occlusion = &baked.occlusion;
    image::save_buffer(&files.occlusion, &occlusion.texels, occlusion.size.x, occlusion.size.y, ExtendedColorType::L8)
        .map_err(|e| format!("Cannot write `{}`: {e}", files.occlusion.display()))?;

    let manifest = Manifest {
        version:     LIGHTMAP_VERSION,
        texel,
        size:        baked.size,
        fingerprint: format!("{:016x}", baked.fingerprint),
        instances:   baked.keys
            .iter()
            .zip(baked.faces.chunks_exact(LIGHTMAP_FACES))
            .map(|(key, faces)| ManifestInstance {
                key:   key.clone(),
                faces: faces.iter().map(|face| [face.normal, face.u, face.v]).collect(),
            })
            .collect(),
    };
    let text = serde_json::to_string_pretty(&manifest).map_err(|e| format!("Cannot encode lightmap manifest: {e}"))?;
    std::fs::write(&files.manifest, text).map_err(|e| format!("Cannot write `{}`: {e}", files.manifest.display()))
}

pub fn load(files: &LightmapFiles) -> Result<Option<Baked>, String> {
    if !files.manifest.exists() {
        return Ok(None);
    }
    let text = std::fs::read_to_string(&files.manifest).map_err(|e| format!("Cannot read `{}`: {e}", files.manifest.display()))?;
    let manifest: Manifest = serde_json::from_str(&text).map_err(|e| format!("Cannot parse `{}`: {e}", files.manifest.display()))?;
    if manifest.version != LIGHTMAP_VERSION {
        return Err(format!("`{}` has version {}, expected {LIGHTMAP_VERSION}", files.manifest.display(), manifest.version));
    }

    let image = image::open(&files.image)
        .map_err(|e| format!("Cannot load `{}`: {e}", files.image.display()))?
        .to_rgb32f();
    if UVec2::new(image.width(), image.height()) != manifest.size {
        return Err(format!("`{}` does not match its manifest size", files.image.display()));
    }
    let directions = image::open(&files.directions)
        .map_err(|e| format!("Cannot load `{}`: {e}", files.directions.display()))?
        .to_rgba8();
    if UVec2::new(directions.width(), directions.height()) != manifest.size {
        return Err(format!("`{}` does not match its manifest size", files.directions.display()));
    }
    let occlusion = load_occlusion(&files.occlusion, manifest.size)?;

    let mut keys = Vec::with_capacity(manifest.instances.len());
    let mut faces = Vec::with_capacity(manifest.instances.len() * LIGHTMAP_FACES);
    for instance in manifest.instances {
        if instance.faces.len() != LIGHTMAP_FACES {
            return Err(format!("`{}`: `{}` has {} faces", files.manifest.display(), instance.key, instance.faces.len()));
        }
        keys.push(instance.key);
        faces.extend(instance.faces.into_iter().map(|[normal, u, v]| LightmapFace { normal, u, v }));
    }

    Ok(Some(Baked {
        size:        manifest.size,
        texels:      image.pixels().map(|pixel| Vec3::from_array(pixel.0)).collect(),
        directions:  directions.pixels().map(|pixel| decode_direction(pixel.0)).collect(),
        occlusion,
        keys,
        faces,
        fingerprint: u64::from_str_radix(&manifest.fingerprint, 16).unwrap_or_default(),
    }))
}

fn load_occlusion(path: &Path, size: UVec2) -> Result<DetailOcclusion, String> {
    if !path.exists() {
        return Ok(DetailOcclusion::neutral());
    }
    let image = image::open(path)
        .map_err(|e| format!("Cannot load `{}`: {e}", path.display()))?
        .to_luma8();
    let found = UVec2::new(image.width(), image.height());
    let scale = found.x / size.x.max(1);
    if scale == 0 || found != size * scale {
        return Err(format!("`{}` is not a whole multiple of the lightmap size", path.display()));
    }
    Ok(DetailOcclusion {
        size:   found,
        texels: image.into_raw(),
    })
}

pub fn encode_directions(directions: &[Vec3]) -> Vec<u8> {
    let channel = |value: f32| ((value.clamp(-1.0, 1.0) * 0.5 + 0.5) * 255.0).round() as u8;
    directions
        .iter()
        .flat_map(|direction| [channel(direction.x), channel(direction.y), channel(direction.z), 255])
        .collect()
}

fn decode_direction(pixel: [u8; 4]) -> Vec3 {
    Vec3::new(pixel[0] as f32, pixel[1] as f32, pixel[2] as f32) / 255.0 * 2.0 - 1.0
}

pub fn fingerprint(parts: impl IntoIterator<Item = u32>) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for part in parts {
        for byte in part.to_le_bytes() {
            hash ^= byte as u64;
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    hash
}
