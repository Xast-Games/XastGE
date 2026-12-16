use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};

use flecs_ecs::prelude::*;
use glam::{Mat4, Vec2, Vec3, Vec4};
use image::RgbaImage;
use thiserror::Error;

use crate::{
    math::Transform,
    mesh::{Mesh, MeshHandle, Vertex},
    unwrap::{LightmapMesh, UNWRAP_PADDING, UNWRAP_TEXELS_PER_METRE, unwrap},
};

use super::{
    RenderDevice,
    material::{BlendedLitMaterial, GlassMaterial, LitMaps, LitMaterial, LitParams},
    registry::RenderRegistry,
    texture::{Texture, TextureDescriptor, TextureHandle},
    types::*,
};

const FALLBACK_ALBEDO: Vec3 = Vec3::splat(0.8);

#[derive(Debug, Error)]
pub enum ModelError {
    #[error("cannot load model {path}: {source}")]
    Gltf { path: PathBuf, source: gltf::Error },
    #[error("model {path}: {message}")]
    Format { path: PathBuf, message: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transparency {
    Opaque,
    Blended,
    Refracted,
}

#[derive(Debug, Clone)]
pub struct GltfModelPiece {
    pub mesh: MeshHandle<Vertex>,
    pub material: LitMaterial,
    pub transparency: Transparency,
    pub transform: Transform,
    pub lightmap: Option<LightmapMesh>,
}

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelPiece {
    pub index: u32,
}

pub fn load_model(
    path: impl AsRef<Path>,
    lightmapped: bool,
    render_device: &RenderDevice,
    registry: &mut RenderRegistry,
) -> Result<Vec<GltfModelPiece>, ModelError> {
    let path = path.as_ref();
    let (document, buffers, images) =
        gltf::import(path).map_err(|source| ModelError::Gltf { path: path.to_owned(), source })?;

    let scene = document
        .default_scene()
        .or_else(|| document.scenes().next())
        .ok_or_else(|| ModelError::Format { path: path.to_owned(), message: "has no scene".to_owned() })?;

    let mut maps = ModelMaps { images: &images, made: HashMap::new() };
    let materials = document
        .materials()
        .map(|material| lit_material(&material, &mut maps, render_device, registry))
        .collect();
    let transparencies = document.materials().map(|material| transparency(&material)).collect();
    let albedos = match lightmapped {
        true => document.materials().map(|material| material_albedo(&material, &images)).collect(),
        false => Vec::new(),
    };

    let mut loader = Loader {
        path,
        buffers: &buffers,
        render_device,
        registry,
        materials,
        transparencies,
        albedos,
        lightmapped,
        fallback: None,
        meshes: HashMap::new(),
        pieces: Vec::new(),
    };
    for node in scene.nodes() {
        walk(&node, Mat4::IDENTITY, 0, &mut |node, matrix| loader.node(node, matrix));
    }
    Ok(loader.pieces)
}

pub fn spawn_pieces(pieces: &[GltfModelPiece], parent: EntityView<'_>) {
    let world = parent.world();
    for (index, piece) in pieces.iter().enumerate() {
        let entity = world
            .entity()
            .child_of(parent)
            .set(piece.mesh)
            .set(piece.transform)
            .set(ModelPiece { index: index as u32 });
        match piece.transparency {
            Transparency::Opaque => entity.set(piece.material.clone()),
            Transparency::Blended => entity.set(BlendedLitMaterial { lit: piece.material.clone() }),
            Transparency::Refracted => entity.set(GlassMaterial { lit: piece.material.clone() }),
        };
        if let Some(lightmap) = &piece.lightmap {
            entity.set(lightmap.clone());
        }
    }
}

struct Loader<'a> {
    path: &'a Path,
    buffers: &'a [gltf::buffer::Data],
    render_device: &'a RenderDevice,
    registry: &'a mut RenderRegistry,
    materials: Vec<LitMaterial>,
    transparencies: Vec<Transparency>,
    albedos: Vec<Vec3>,
    lightmapped: bool,
    fallback: Option<LitMaterial>,
    meshes: HashMap<usize, Vec<GltfModelPiece>>,
    pieces: Vec<GltfModelPiece>,
}

impl Loader<'_> {
    fn node(&mut self, node: &gltf::Node, matrix: Mat4) {
        let Some(mesh) = node.mesh() else {
            return;
        };
        let transform = Transform::from_matrix(matrix);
        for piece in self.mesh(&mesh) {
            self.pieces.push(GltfModelPiece { transform, ..piece });
        }
    }

    fn mesh(&mut self, mesh: &gltf::Mesh) -> Vec<GltfModelPiece> {
        if let Some(known) = self.meshes.get(&mesh.index()) {
            return known.clone();
        }

        let mut uploaded = Vec::new();
        for primitive in mesh.primitives() {
            let Some(data) = read_mesh(&primitive, self.buffers) else {
                continue;
            };
            let material = match primitive.material().index().and_then(|i| self.materials.get(i)) {
                Some(material) => material.clone(),
                None => self.fallback(),
            };
            let lightmap = self.lightmapped
                .then(|| unwrap(&data, UNWRAP_TEXELS_PER_METRE, UNWRAP_PADDING))
                .and_then(|result| {
                    result
                        .inspect_err(|e| log::warn!("Cannot unwrap a mesh of `{}`: {e}", self.path.display()))
                        .ok()
                })
                .map(|unwrapped| LightmapMesh {
                    unwrapped: Arc::new(unwrapped),
                    albedo:    primitive.material().index().and_then(|i| self.albedos.get(i)).copied().unwrap_or(FALLBACK_ALBEDO),
                });
            let mesh = match &lightmap {
                Some(lightmap) => MeshHandle::upload(&lightmap.unwrapped.mesh, self.render_device, self.registry),
                None => MeshHandle::upload(&data, self.render_device, self.registry),
            };
            uploaded.push(GltfModelPiece {
                mesh,
                material,
                transparency: primitive.material().index().and_then(|i| self.transparencies.get(i)).copied().unwrap_or(Transparency::Opaque),
                transform: Transform::default(),
                lightmap,
            });
        }

        self.meshes.insert(mesh.index(), uploaded.clone());
        uploaded
    }

    fn fallback(&mut self) -> LitMaterial {
        if let Some(material) = &self.fallback {
            return material.clone();
        }
        let albedo = self.registry.white_texture(self.render_device);
        let material = LitMaterial::new(LitParams::default(), albedo, self.render_device, self.registry);
        self.fallback = Some(material.clone());
        material
    }
}

fn walk(node: &gltf::Node, parent: Mat4, depth: usize, visit: &mut impl FnMut(&gltf::Node, Mat4)) {
    if depth > 64 {
        return;
    }
    let matrix = parent * Mat4::from_cols_array_2d(&node.transform().matrix());
    visit(node, matrix);
    for child in node.children() {
        walk(&child, matrix, depth + 1, visit);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum MapKind {
    Color,
    Data,
    Roughness,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct MapKey {
    image: usize,
    kind: MapKind,
}

struct ModelMaps<'a> {
    images: &'a [gltf::image::Data],
    made: HashMap<MapKey, Option<TextureHandle>>,
}

impl ModelMaps<'_> {
    fn get(
        &mut self,
        texture: Option<gltf::Texture<'_>>,
        kind: MapKind,
        render_device: &RenderDevice,
        registry: &mut RenderRegistry,
    ) -> Option<TextureHandle> {
        let key = MapKey { image: texture?.source().index(), kind };
        if let Some(made) = self.made.get(&key) {
            return *made;
        }
        let made = self.images.get(key.image).and_then(rgba).map(|image| {
            let (image, format) = match kind {
                MapKind::Color => (image, Texture::DEFAULT_FORMAT),
                MapKind::Data => (image, TextureFormat::Rgba8Unorm),
                MapKind::Roughness => (green(&image), TextureFormat::Rgba8Unorm),
            };
            registry.new_texture_2d(render_device, &image, texture_descriptor(format))
        });
        self.made.insert(key, made);
        made
    }
}

fn green(source: &RgbaImage) -> RgbaImage {
    RgbaImage::from_fn(source.width(), source.height(), |x, y| {
        let g = source.get_pixel(x, y)[1];
        image::Rgba([g, g, g, 255])
    })
}

fn lit_material(
    material: &gltf::Material,
    maps: &mut ModelMaps<'_>,
    render_device: &RenderDevice,
    registry: &mut RenderRegistry,
) -> LitMaterial {
    let pbr = material.pbr_metallic_roughness();
    let albedo = maps.get(pbr.base_color_texture().map(|info| info.texture()), MapKind::Color, render_device, registry);
    let normal = maps.get(material.normal_texture().map(|info| info.texture()), MapKind::Data, render_device, registry);
    let roughness = maps.get(pbr.metallic_roughness_texture().map(|info| info.texture()), MapKind::Roughness, render_device, registry);
    let occlusion = maps.get(material.occlusion_texture().map(|info| info.texture()), MapKind::Data, render_device, registry);
    let emissive = maps.get(material.emissive_texture().map(|info| info.texture()), MapKind::Color, render_device, registry);

    let albedo = match albedo {
        Some(albedo) => albedo,
        None => registry.white_texture(render_device),
    };
    let plain = LitMaps::plain(albedo, render_device, registry);
    let maps = LitMaps {
        normal:    normal.unwrap_or(plain.normal),
        roughness: roughness.unwrap_or(plain.roughness),
        occlusion: occlusion.unwrap_or(plain.occlusion),
        emissive:  emissive.unwrap_or_else(|| registry.white_texture(render_device)),
        ..plain
    };
    let params = LitParams {
        emissive:     emission(material),
        cutout:       cutout(material),
        transmission: material.transmission().map_or(0.0, |transmission| transmission.transmission_factor()),
        ior:          material.ior().unwrap_or(1.5),
        ..LitParams::new(Vec4::from_array(pbr.base_color_factor()), pbr.roughness_factor())
    };
    LitMaterial::with_maps(params, maps, render_device, registry)
}

fn emission(material: &gltf::Material) -> Vec4 {
    (Vec3::from_array(material.emissive_factor()) * material.emissive_strength().unwrap_or(1.0)).extend(0.0)
}

fn cutout(material: &gltf::Material) -> f32 {
    match material.alpha_mode() {
        gltf::material::AlphaMode::Mask => material.alpha_cutoff().unwrap_or(0.5),
        _ => 0.0,
    }
}

fn transparency(material: &gltf::Material) -> Transparency {
    if material.transmission().is_some_and(|transmission| transmission.transmission_factor() > 0.0) {
        Transparency::Refracted
    } else if material.alpha_mode() == gltf::material::AlphaMode::Blend {
        Transparency::Blended
    } else {
        Transparency::Opaque
    }
}

fn material_albedo(material: &gltf::Material, images: &[gltf::image::Data]) -> Vec3 {
    let pbr = material.pbr_metallic_roughness();
    let factor = Vec4::from_array(pbr.base_color_factor()).truncate();
    let texture = pbr
        .base_color_texture()
        .and_then(|info| images.get(info.texture().source().index()))
        .and_then(rgba)
        .map_or(Vec3::ONE, |image| average_linear(&image));
    factor * texture
}

fn average_linear(image: &RgbaImage) -> Vec3 {
    let decode = |c: u8| {
        let c = c as f32 / 255.0;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    let count = (image.width() * image.height()).max(1) as f32;
    image.pixels().map(|pixel| Vec3::new(decode(pixel[0]), decode(pixel[1]), decode(pixel[2]))).sum::<Vec3>() / count
}

fn texture_descriptor(format: TextureFormat) -> TextureDescriptor {
    TextureDescriptor {
        label: "Model".to_owned(),
        format,
        filter: FilterMode::Linear,
        mipmap_filter: MipmapFilterMode::Linear,
        address_mode_u: AddressMode::Repeat,
        address_mode_v: AddressMode::Repeat,
        anisotropy: 8,
        ..Default::default()
    }
}

fn rgba(image: &gltf::image::Data) -> Option<RgbaImage> {
    use gltf::image::Format;

    let pixels = &image.pixels;
    let data: Vec<u8> = match image.format {
        Format::R8G8B8A8 => pixels.clone(),
        Format::R8G8B8 => pixels.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
        Format::R8G8 => pixels.chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
        Format::R8 => pixels.iter().flat_map(|&v| [v, v, v, 255]).collect(),
        _ => return None,
    };
    RgbaImage::from_raw(image.width, image.height, data)
}

fn smooth_normals(positions: &[Vec3], indices: &[u32]) -> Vec<Vec3> {
    let mut normals = vec![Vec3::ZERO; positions.len()];
    for tri in indices.chunks_exact(3) {
        let [a, b, c] = [tri[0] as usize, tri[1] as usize, tri[2] as usize];
        let face = (positions[b] - positions[a]).cross(positions[c] - positions[a]);
        normals[a] += face;
        normals[b] += face;
        normals[c] += face;
    }
    normals.into_iter().map(|n| n.normalize_or(Vec3::Y)).collect()
}

fn read_mesh(primitive: &gltf::Primitive, buffers: &[gltf::buffer::Data]) -> Option<Mesh<Vertex>> {
    if primitive.mode() != gltf::mesh::Mode::Triangles {
        return None;
    }
    let reader = primitive.reader(|buffer| buffers.get(buffer.index()).map(|data| &data.0[..]));

    let positions: Vec<Vec3> = reader.read_positions()?.map(Vec3::from_array).collect();
    let mut indices: Vec<u32> = match reader.read_indices() {
        Some(indices) => indices.into_u32().collect(),
        None => (0..positions.len() as u32).collect(),
    };
    indices.truncate(indices.len() / 3 * 3);
    if indices.is_empty() || indices.iter().any(|&i| i as usize >= positions.len()) {
        return None;
    }

    let normals = reader
        .read_normals()
        .map(|normals| normals.map(Vec3::from_array).collect::<Vec<_>>())
        .filter(|normals| normals.len() == positions.len())
        .unwrap_or_else(|| smooth_normals(&positions, &indices));
    let texcoords: Vec<Vec2> = reader
        .read_tex_coords(0)
        .map(|coords| coords.into_f32().map(Vec2::from_array).collect())
        .unwrap_or_default();

    let vertices = positions
        .iter()
        .zip(&normals)
        .enumerate()
        .map(|(i, (position, normal))| Vertex {
            position: *position,
            normal: normal.normalize_or(Vec3::Y),
            texcoord: texcoords.get(i).copied().unwrap_or(Vec2::ZERO),
            lightmap: Vec2::ZERO,
        })
        .collect();

    Some(Mesh::new(vertices, indices))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quad_bin() -> Vec<u8> {
        let positions = [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 0.0, 1.0], [0.0, 0.0, 1.0]];
        let indices = [0u16, 3, 2, 0, 2, 1];

        let mut bytes = Vec::new();
        for p in positions.iter().flatten() {
            bytes.extend_from_slice(&p.to_le_bytes());
        }
        for i in indices {
            bytes.extend_from_slice(&i.to_le_bytes());
        }
        bytes
    }

    const QUAD_GLTF: &str = r#"{
        "asset": { "version": "2.0" },
        "scene": 0,
        "scenes": [{ "nodes": [0, 2] }],
        "nodes": [
            { "translation": [10.0, 0.0, 0.0], "scale": [2.0, 2.0, 2.0], "children": [1] },
            { "mesh": 0, "translation": [0.0, 1.0, 0.0] },
            { "mesh": 0, "translation": [-5.0, 0.0, 0.0] }
        ],
        "meshes": [{
            "primitives": [
                { "attributes": { "POSITION": 0 }, "indices": 1, "material": 0 },
                { "attributes": { "POSITION": 0 }, "indices": 1 }
            ]
        }],
        "materials": [{ "name": "Red", "pbrMetallicRoughness": { "baseColorFactor": [1.0, 0.0, 0.0, 1.0], "roughnessFactor": 0.3 } }],
        "buffers": [{ "uri": "quad.bin", "byteLength": 60 }],
        "bufferViews": [
            { "buffer": 0, "byteOffset": 0, "byteLength": 48, "target": 34962 },
            { "buffer": 0, "byteOffset": 48, "byteLength": 12, "target": 34963 }
        ],
        "accessors": [
            { "bufferView": 0, "componentType": 5126, "count": 4, "type": "VEC3", "min": [0.0, 0.0, 0.0], "max": [1.0, 0.0, 1.0] },
            { "bufferView": 1, "componentType": 5123, "count": 6, "type": "SCALAR" }
        ]
    }"#;

    fn quad(name: &str) -> (gltf::Document, Vec<gltf::buffer::Data>) {
        let dir = std::env::temp_dir().join(format!("xastge-model-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("scratch dir");
        std::fs::write(dir.join("quad.bin"), quad_bin()).unwrap();
        std::fs::write(dir.join("quad.gltf"), QUAD_GLTF).unwrap();
        let (document, buffers, _) = gltf::import(dir.join("quad.gltf")).expect("quad loads");
        (document, buffers)
    }

    #[test]
    fn meshes_stay_in_their_own_space() {
        let (document, buffers) = quad("mesh");
        let primitive = document.meshes().next().unwrap().primitives().next().unwrap();

        let mesh = read_mesh(&primitive, &buffers).expect("triangles are read");

        assert_eq!(mesh.indices, vec![0, 3, 2, 0, 2, 1]);
        assert_eq!(mesh.vertices[2].position, Vec3::new(1.0, 0.0, 1.0));
        for vertex in &mesh.vertices {
            assert!((vertex.normal - Vec3::Y).length() < 1e-5, "{:?}", vertex.normal);
            assert_eq!(vertex.texcoord, Vec2::ZERO);
        }
    }

    #[test]
    fn walk_composes_node_transforms() {
        let (document, _) = quad("walk");
        let scene = document.default_scene().unwrap();

        let mut placed = Vec::new();
        for node in scene.nodes() {
            walk(&node, Mat4::IDENTITY, 0, &mut |node, matrix| {
                if node.mesh().is_some() {
                    placed.push(matrix);
                }
            });
        }

        assert_eq!(placed.len(), 2);
        let corner = placed[0].transform_point3(Vec3::new(1.0, 0.0, 1.0));
        assert!((corner - Vec3::new(12.0, 2.0, 2.0)).length() < 1e-5);
        assert!(placed[1].abs_diff_eq(Mat4::from_translation(Vec3::new(-5.0, 0.0, 0.0)), 1e-6));
    }

    const LOOKS: &str = r#"{
        "asset": { "version": "2.0" },
        "extensionsUsed": ["KHR_materials_emissive_strength", "KHR_materials_transmission", "KHR_materials_ior"],
        "materials": [
            { "name": "Plain" },
            { "name": "Bulb", "emissiveFactor": [1.0, 0.5, 0.25], "extensions": { "KHR_materials_emissive_strength": { "emissiveStrength": 4.0 } } },
            { "name": "Glass", "alphaMode": "BLEND" },
            { "name": "Leaf", "alphaMode": "MASK", "alphaCutoff": 0.3 },
            { "name": "Lens", "alphaMode": "BLEND", "extensions": { "KHR_materials_transmission": { "transmissionFactor": 1.0 }, "KHR_materials_ior": { "ior": 1.45 } } }
        ]
    }"#;

    fn looks() -> gltf::Document {
        gltf::Gltf::from_slice(LOOKS.as_bytes()).expect("materials parse").document
    }

    #[test]
    fn emission_is_scaled_by_its_strength() {
        let document = looks();
        let emitted: Vec<Vec4> = document.materials().map(|material| emission(&material)).collect();

        assert_eq!(emitted[0], Vec4::ZERO);
        assert_eq!(emitted[1], Vec4::new(4.0, 2.0, 1.0, 0.0));
    }

    #[test]
    fn transmission_and_alpha_modes_pick_the_transparency() {
        let document = looks();
        let materials: Vec<gltf::Material> = document.materials().collect();
        let picked: Vec<Transparency> = materials.iter().map(transparency).collect();

        assert_eq!(picked, vec![
            Transparency::Opaque,
            Transparency::Opaque,
            Transparency::Blended,
            Transparency::Opaque,
            Transparency::Refracted,
        ]);
        assert_eq!(materials.iter().map(cutout).collect::<Vec<_>>(), vec![0.0, 0.0, 0.0, 0.3, 0.0]);
        assert_eq!(materials[4].ior(), Some(1.45));
    }

    #[test]
    fn roughness_comes_from_the_green_channel() {
        let packed = RgbaImage::from_pixel(2, 1, image::Rgba([10, 200, 30, 40]));

        let roughness = green(&packed);

        assert!(roughness.pixels().all(|pixel| pixel.0 == [200, 200, 200, 255]));
    }
}
