use std::sync::OnceLock;

use flecs_ecs::macros::Component;
use image::ImageError;

use crate::{
    mesh::TerrainVertex,
    render::{
        RenderDevice,
        buffer::{BufferHandle, BufferResourceDescriptor},
        lighting::lit_wgsl,
        registry::RenderRegistry,
        shader::compose,
        shader_resource::{ShaderResource, ShaderResourceLayout},
        texture::{TextureDescriptor, TextureHandle, TextureResourceDescriptor, TextureResourceUsage},
        types::*,
    },
    terrain::{TerrainLayer, TerrainPalette},
};

use super::Material;

#[derive(Debug, Clone, Copy)]
pub struct TerrainTextures {
    pub albedo: TextureHandle,
    pub normal: TextureHandle,
}

#[derive(Debug, thiserror::Error)]
pub enum TerrainTextureError {
    #[error("cannot load `{path}`: {source}")]
    Image { path: String, source: ImageError },
    #[error("terrain needs at least one layer")]
    NoLayers,
}

impl TerrainTextures {
    pub fn load(
        layers: &[TerrainLayer],
        render_device: &RenderDevice,
        registry: &mut RenderRegistry,
    ) -> Result<TerrainTextures, TerrainTextureError> {
        use rayon::prelude::*;

        let packed: Vec<_> = layers.par_iter().map(pack_layer).collect::<Result<_, _>>()?;
        let size = packed.first().ok_or(TerrainTextureError::NoLayers)?.0.dimensions();

        let resize = |image: &image::RgbaImage| {
            if image.dimensions() == size {
                image.clone()
            } else {
                image::imageops::resize(image, size.0, size.1, image::imageops::FilterType::Triangle)
            }
        };
        let albedo: Vec<_> = packed.iter().map(|(a, _)| resize(a)).collect();
        let normal: Vec<_> = packed.iter().map(|(_, n)| resize(n)).collect();

        let descriptor = |label: &str, format| TextureDescriptor {
            label: label.to_owned(),
            format,
            filter: FilterMode::Linear,
            mipmap_filter: MipmapFilterMode::Linear,
            address_mode_u: AddressMode::Repeat,
            address_mode_v: AddressMode::Repeat,
            anisotropy: 8,
            ..Default::default()
        };

        let albedo = registry
            .new_texture_array(render_device, &albedo, descriptor("Terrain albedo", TextureFormat::Rgba8UnormSrgb))
            .ok_or(TerrainTextureError::NoLayers)?;
        let normal = registry
            .new_texture_array(render_device, &normal, descriptor("Terrain normal", TextureFormat::Rgba8Unorm))
            .ok_or(TerrainTextureError::NoLayers)?;

        Ok(TerrainTextures { albedo, normal })
    }
}

#[derive(Debug, Clone, Component)]
pub struct TerrainMaterial {
    palette_buffer: BufferHandle,
    textures: TerrainTextures,
    resource: OnceLock<ShaderResource>,
}

impl TerrainMaterial {
    pub fn new(
        palette: &TerrainPalette,
        textures: TerrainTextures,
        render_device: &RenderDevice,
        registry: &mut RenderRegistry,
    ) -> TerrainMaterial {
        let palette_buffer = registry
            .new_buffer::<TerrainPalette>(render_device, 1, BufferUsages::UNIFORM)
            .and_then_mut(registry, |b| b.fill(render_device, 0, std::slice::from_ref(palette)));

        TerrainMaterial { palette_buffer, textures, resource: OnceLock::new() }
    }

    pub fn release(&self, registry: &mut RenderRegistry) {
        registry.remove_buffer(self.palette_buffer);
        registry.remove_texture(self.textures.albedo);
        registry.remove_texture(self.textures.normal);
    }
}

impl Material for TerrainMaterial {
    const LIT: bool = true;

    fn shader() -> ShaderModuleDescriptor<'static> {
        compose("Terrain", &[&lit_wgsl(), include_str!("../../../assets/shaders/terrain.wgsl")])
    }

    fn vertex_layout() -> Option<VertexBufferLayout<'static>> {
        Some(TerrainVertex::vertex_buffer_layout())
    }

    fn shader_resource_layout(render_device: &RenderDevice) -> ShaderResourceLayout {
        ShaderResourceLayout::builder()
            .with_label("Terrain Material")
            .with_buffer(&BufferResourceDescriptor {
                visibility: ShaderStages::FRAGMENT,
                buffer_type: BufferBindingType::Uniform,
            })
            .with_texture(&layer_array(TextureFormat::Rgba8UnormSrgb))
            .with_texture(&layer_array(TextureFormat::Rgba8Unorm))
            .build(render_device)
    }

    fn shader_resource(
        &self,
        render_device: &RenderDevice,
        registry: &RenderRegistry,
    ) -> &ShaderResource {
        self.resource.get_or_init(|| {
            let usage = TextureResourceUsage::TEXTURE | TextureResourceUsage::SAMPLER;
            ShaderResource::builder()
                .with_buffer(registry.get_buffer(self.palette_buffer).unwrap())
                .with_texture(registry.get_texture(self.textures.albedo).unwrap(), usage)
                .with_texture(registry.get_texture(self.textures.normal).unwrap(), usage)
                .build(
                    render_device,
                    &Self::shader_resource_layout(render_device),
                )
        })
    }
}

fn open_rgba(path: &str, size: Option<(u32, u32)>) -> Result<image::RgbaImage, TerrainTextureError> {
    let image = image::open(path)
        .map_err(|source| TerrainTextureError::Image { path: path.to_owned(), source })?
        .to_rgba8();

    Ok(match size {
        Some((w, h)) if image.dimensions() != (w, h) => {
            image::imageops::resize(&image, w, h, image::imageops::FilterType::Triangle)
        }
        _ => image,
    })
}

fn pack_layer(layer: &TerrainLayer) -> Result<(image::RgbaImage, image::RgbaImage), TerrainTextureError> {
    let mut albedo = open_rgba(&layer.color, None)?;
    let size = Some(albedo.dimensions());
    let height = open_rgba(&layer.height, size)?;
    let mut normal = open_rgba(&layer.normal, size)?;
    let occlusion = open_rgba(&layer.occlusion, size)?;
    let roughness = open_rgba(&layer.roughness, size)?;

    for (pixel, h) in albedo.pixels_mut().zip(height.pixels()) {
        pixel.0[3] = h.0[0];
    }
    for ((pixel, ao), r) in normal.pixels_mut().zip(occlusion.pixels()).zip(roughness.pixels()) {
        pixel.0[2] = r.0[0];
        pixel.0[3] = ao.0[0];
    }

    Ok((albedo, normal))
}

fn layer_array(format: TextureFormat) -> TextureResourceDescriptor {
    TextureResourceDescriptor {
        usage: TextureResourceUsage::TEXTURE | TextureResourceUsage::SAMPLER,
        sample_type: Some(TextureSampleType::Float { filterable: true }),
        sampler_binding_type: Some(SamplerBindingType::Filtering),
        dimension: TextureDimension::D2,
        view_dimension: TextureViewDimension::D2Array,
        format,
    }
}
