use std::cmp::Reverse;

use bytemuck::Zeroable;
use glam::{Mat4, UVec2, Vec2, Vec3, Vec4};

use crate::{
    mesh::CUBOID_FACES,
    render::lighting::{LIGHTMAP_FACES, LightmapFace},
    unwrap::UNWRAP_TEXELS_PER_METRE,
};

use super::scene::axis_scale;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LightmapSettings {
    pub texel: f32,
    pub model_texel: f32,
    pub gutter: u32,
    pub max_face_texels: u32,
    pub max_size: u32,
    pub samples: u32,
    pub bounces: u32,
    pub occlusion_scale: u32,
    pub occlusion_radius: f32,
    pub occlusion_samples: u32,
}

impl Default for LightmapSettings {
    fn default() -> Self {
        LightmapSettings {
            texel:             0.1,
            model_texel:       0.025,
            gutter:            2,
            max_face_texels:   1024,
            max_size:          8192,
            samples:           512,
            bounces:           3,
            occlusion_scale:   4,
            occlusion_radius:  0.5,
            occlusion_samples: 64,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LightmapBox {
    pub size: Vec3,
    pub scale: Vec3,
    pub faces: [bool; LIGHTMAP_FACES],
}

impl LightmapBox {
    pub fn extent(&self, axis: Vec3) -> f32 {
        self.size.dot(axis.abs())
    }

    pub fn texels(&self, face: usize, settings: &LightmapSettings) -> UVec2 {
        let [_, u, v] = CUBOID_FACES[face];
        let count = |axis: Vec3| {
            let world = self.extent(axis) * self.scale.dot(axis.abs());
            ((world / settings.texel).ceil() as u32).clamp(1, settings.max_face_texels)
        };
        UVec2::new(count(u), count(v))
    }

    pub fn texel_point(&self, face: usize, rect: FaceRect, texel: UVec2) -> Vec3 {
        let [normal, u, v] = CUBOID_FACES[face];
        let st = (texel.as_vec2() + 0.5) / rect.size.as_vec2() - 0.5;
        normal * self.size * 0.5 + u * st.x * self.extent(u) + v * st.y * self.extent(v)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FaceRect {
    pub origin: UVec2,
    pub size: UVec2,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LightmapLayout {
    pub size: UVec2,
    pub gutter: u32,
    pub rects: Vec<[Option<FaceRect>; LIGHTMAP_FACES]>,
}

#[derive(Debug, Clone, Copy)]
struct PackItem {
    owner: usize,
    face: usize,
    size: UVec2,
}

impl LightmapLayout {
    pub fn pack(boxes: &[LightmapBox], meshes: &[UVec2], settings: &LightmapSettings) -> Option<LightmapLayout> {
        let mut items = Vec::new();
        for (owner, item) in boxes.iter().enumerate() {
            for face in (0..LIGHTMAP_FACES).filter(|face| item.faces[*face]) {
                items.push(PackItem { owner, face, size: item.texels(face, settings) });
            }
        }
        for (index, size) in meshes.iter().enumerate() {
            items.push(PackItem { owner: boxes.len() + index, face: 0, size: *size });
        }
        let owners = boxes.len() + meshes.len();
        items.sort_by_key(|item| Reverse((item.size.y, item.size.x)));

        let mut width = 256.min(settings.max_size);
        loop {
            if let Some(layout) = shelf_pack(&items, owners, width, settings.gutter)
                && layout.size.y <= width
            {
                return Some(layout);
            }
            if width >= settings.max_size {
                return None;
            }
            width = (width * 2).min(settings.max_size);
        }
    }

    pub fn faces(&self, boxes: &[LightmapBox]) -> Vec<LightmapFace> {
        let atlas = self.size.as_vec2();
        let mut faces = Vec::with_capacity(self.rects.len() * LIGHTMAP_FACES);
        for (owner, rects) in self.rects.iter().enumerate() {
            for (face, rect) in rects.iter().enumerate() {
                let record = match (boxes.get(owner), rect) {
                    (_, None) => LightmapFace::zeroed(),
                    (Some(item), Some(rect)) => face_record(item, face, *rect, atlas),
                    (None, Some(rect)) => mesh_record(*rect, atlas),
                };
                faces.push(record);
            }
        }
        faces
    }
}

pub fn mesh_texels(unwrapped: UVec2, matrix: Mat4, settings: &LightmapSettings) -> UVec2 {
    let density = axis_scale(matrix).max_element() / (UNWRAP_TEXELS_PER_METRE * settings.model_texel);
    (unwrapped.as_vec2() * density)
        .ceil()
        .as_uvec2()
        .clamp(UVec2::ONE, UVec2::splat(settings.max_face_texels))
}

pub fn mesh_record(rect: FaceRect, atlas: Vec2) -> LightmapFace {
    let size = rect.size.as_vec2() / atlas;
    let origin = rect.origin.as_vec2() / atlas;
    LightmapFace {
        normal: Vec4::W,
        u:      Vec4::new(size.x, size.y, origin.x, origin.y),
        v:      Vec4::ZERO,
    }
}

pub fn face_record(item: &LightmapBox, face: usize, rect: FaceRect, atlas: Vec2) -> LightmapFace {
    let [normal, u, v] = CUBOID_FACES[face];
    let size = rect.size.as_vec2();
    let origin = rect.origin.as_vec2();
    let axis = |axis: Vec3, texels: f32, start: f32, atlas: f32| {
        (axis * (texels / (item.extent(axis).max(1e-6) * atlas))).extend((start + 0.5 * texels) / atlas)
    };

    LightmapFace {
        normal: normal.extend(0.0),
        u:      axis(u, size.x, origin.x, atlas.x),
        v:      axis(v, size.y, origin.y, atlas.y),
    }
}

fn shelf_pack(items: &[PackItem], owners: usize, width: u32, gutter: u32) -> Option<LightmapLayout> {
    let mut rects = vec![[None; LIGHTMAP_FACES]; owners];
    let mut cursor = UVec2::ZERO;
    let mut shelf = 0;
    for item in items {
        let padded = item.size + UVec2::splat(2 * gutter);
        if padded.x > width {
            return None;
        }
        if cursor.x + padded.x > width {
            cursor = UVec2::new(0, cursor.y + shelf);
            shelf = 0;
        }
        rects[item.owner][item.face] = Some(FaceRect {
            origin: cursor + UVec2::splat(gutter),
            size:   item.size,
        });
        cursor.x += padded.x;
        shelf = shelf.max(padded.y);
    }

    Some(LightmapLayout {
        size: UVec2::new(width, (cursor.y + shelf).max(1)),
        gutter,
        rects,
    })
}
