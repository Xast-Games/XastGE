use std::sync::OnceLock;

use bytemuck::{Pod, Zeroable};
use flecs_ecs::macros::Component;
use glam::{Vec2, Vec4};

use crate::{
    mesh::Vertex,
    render::{
        RenderDevice,
        buffer::{BufferHandle, BufferResourceDescriptor},
        lighting::lit_wgsl,
        registry::RenderRegistry,
        shader::compose,
        shader_resource::{ShaderResource, ShaderResourceLayout},
        texture::{Texture, TextureHandle, TextureResourceDescriptor, TextureResourceUsage},
        types::*,
    },
};

use super::Material;

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct LitParams {
    pub base_color: Vec4,
    pub roughness: f32,
    pub specular: f32,
    pub tile: Vec2,
    pub cutout: f32,
    pub depth: f32,
    pub transmission: f32,
    pub ior: f32,
    pub emissive: Vec4,
}

impl LitParams {
    pub fn new(base_color: Vec4, roughness: f32) -> LitParams {
        LitParams {
            base_color,
            roughness: roughness.clamp(0.05, 1.0),
            specular: 0.5,
            tile: Vec2::ZERO,
            cutout: 0.0,
            depth: 0.0,
            transmission: 0.0,
            ior: 1.5,
            emissive: Vec4::ZERO,
        }
    }

    pub fn tiled(base_color: Vec4, roughness: f32, tile: Vec2) -> LitParams {
        LitParams { tile, ..LitParams::new(base_color, roughness) }
    }

    pub fn cut_out(base_color: Vec4, roughness: f32, cutout: f32) -> LitParams {
        LitParams { cutout, ..LitParams::new(base_color, roughness) }
    }
}

impl Default for LitParams {
    fn default() -> Self {
        LitParams::new(Vec4::ONE, 0.8)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LitMaps {
    pub albedo: TextureHandle,
    pub normal: TextureHandle,
    pub roughness: TextureHandle,
    pub occlusion: TextureHandle,
    pub height: TextureHandle,
    pub emissive: TextureHandle,
}

impl LitMaps {
    pub fn plain(albedo: TextureHandle, render_device: &RenderDevice, registry: &mut RenderRegistry) -> LitMaps {
        let white = registry.white_texture(render_device);
        LitMaps {
            albedo,
            normal:    registry.flat_normal_texture(render_device),
            roughness: white,
            occlusion: white,
            height:    white,
            emissive:  registry.black_texture(render_device),
        }
    }
}

#[derive(Debug, Clone, Component)]
pub struct LitMaterial {
    params: BufferHandle,
    maps: LitMaps,
    resource: OnceLock<ShaderResource>,
}

impl LitMaterial {
    pub fn new(
        params: LitParams,
        albedo: TextureHandle,
        render_device: &RenderDevice,
        registry: &mut RenderRegistry,
    ) -> LitMaterial {
        let maps = LitMaps::plain(albedo, render_device, registry);
        LitMaterial::with_maps(params, maps, render_device, registry)
    }

    pub fn with_maps(
        params: LitParams,
        maps: LitMaps,
        render_device: &RenderDevice,
        registry: &mut RenderRegistry,
    ) -> LitMaterial {
        let buffer = registry
            .new_buffer::<LitParams>(render_device, 1, BufferUsages::UNIFORM)
            .and_then_mut(registry, |b| b.fill(render_device, 0, std::slice::from_ref(&params)));

        LitMaterial { params: buffer, maps, resource: OnceLock::new() }
    }

    pub fn write(&self, params: &LitParams, render_device: &RenderDevice, registry: &RenderRegistry) {
        if let Some(buffer) = registry.get_buffer(self.params)
            && let Err(e) = buffer.fill_exact(render_device, 0, std::slice::from_ref(params))
        {
            log::error!("Cannot update lit material: {e}");
        }
    }

    pub fn release(&self, registry: &mut RenderRegistry) {
        registry.remove_buffer(self.params);
    }
}

impl Material for LitMaterial {
    const LIT: bool = true;
    const DEPTH_FRAGMENT: Option<&'static str> = Some("prepass");

    fn shader() -> ShaderModuleDescriptor<'static> {
        compose("Lit", &[&lit_wgsl(), include_str!("../../../assets/shaders/lit.wgsl")])
    }

    fn vertex_layout() -> Option<VertexBufferLayout<'static>> {
        Some(Vertex::vertex_buffer_layout())
    }

    fn shader_resource_layout(render_device: &RenderDevice) -> ShaderResourceLayout {
        ShaderResourceLayout::builder()
            .with_label("Lit Material")
            .with_buffer(&BufferResourceDescriptor {
                visibility: ShaderStages::FRAGMENT,
                buffer_type: BufferBindingType::Uniform,
            })
            .with_texture(&map(Texture::DEFAULT_FORMAT))
            .with_texture(&map(TextureFormat::Rgba8Unorm))
            .with_texture(&map(TextureFormat::Rgba8Unorm))
            .with_texture(&map(TextureFormat::Rgba8Unorm))
            .with_texture(&map(TextureFormat::Rgba8Unorm))
            .with_texture(&map(Texture::DEFAULT_FORMAT))
            .build(render_device)
    }

    fn shader_resource(&self, render_device: &RenderDevice, registry: &RenderRegistry) -> &ShaderResource {
        self.resource.get_or_init(|| {
            let usage = TextureResourceUsage::TEXTURE | TextureResourceUsage::SAMPLER;
            ShaderResource::builder()
                .with_buffer(registry.get_buffer(self.params).unwrap())
                .with_texture(registry.get_texture(self.maps.albedo).unwrap(), usage)
                .with_texture(registry.get_texture(self.maps.normal).unwrap(), usage)
                .with_texture(registry.get_texture(self.maps.roughness).unwrap(), usage)
                .with_texture(registry.get_texture(self.maps.occlusion).unwrap(), usage)
                .with_texture(registry.get_texture(self.maps.height).unwrap(), usage)
                .with_texture(registry.get_texture(self.maps.emissive).unwrap(), usage)
                .build(render_device, &Self::shader_resource_layout(render_device))
        })
    }

    fn blend_state() -> BlendState {
        BlendState::REPLACE
    }

    fn cull_mode() -> Option<Face> {
        None
    }
}

#[derive(Debug, Clone, Component)]
pub struct BlendedLitMaterial {
    pub lit: LitMaterial,
}

impl Material for BlendedLitMaterial {
    const LIT: bool = true;
    const CASTS_SHADOWS: bool = false;

    fn shader() -> ShaderModuleDescriptor<'static> {
        LitMaterial::shader()
    }

    fn vertex_layout() -> Option<VertexBufferLayout<'static>> {
        LitMaterial::vertex_layout()
    }

    fn shader_resource_layout(render_device: &RenderDevice) -> ShaderResourceLayout {
        LitMaterial::shader_resource_layout(render_device)
    }

    fn shader_resource(&self, render_device: &RenderDevice, registry: &RenderRegistry) -> &ShaderResource {
        self.lit.shader_resource(render_device, registry)
    }

    fn blend_state() -> BlendState {
        BlendState::ALPHA_BLENDING
    }

    fn depth_write_enabled() -> bool {
        false
    }

    fn cull_mode() -> Option<Face> {
        None
    }
}

#[derive(Debug, Clone, Component)]
pub struct GlassMaterial {
    pub lit: LitMaterial,
}

impl Material for GlassMaterial {
    const LIT: bool = true;
    const CASTS_SHADOWS: bool = false;
    const FRAGMENT: &'static str = "refracted";
    const REFRACTS: bool = true;

    fn shader() -> ShaderModuleDescriptor<'static> {
        compose("Glass", &[
            &lit_wgsl(),
            include_str!("../../../assets/shaders/lit.wgsl"),
            include_str!("../../../assets/shaders/glass.wgsl"),
        ])
    }

    fn vertex_layout() -> Option<VertexBufferLayout<'static>> {
        LitMaterial::vertex_layout()
    }

    fn shader_resource_layout(render_device: &RenderDevice) -> ShaderResourceLayout {
        LitMaterial::shader_resource_layout(render_device)
    }

    fn shader_resource(&self, render_device: &RenderDevice, registry: &RenderRegistry) -> &ShaderResource {
        self.lit.shader_resource(render_device, registry)
    }

    fn blend_state() -> BlendState {
        BlendState::REPLACE
    }

    fn cull_mode() -> Option<Face> {
        None
    }
}

fn map(format: TextureFormat) -> TextureResourceDescriptor {
    TextureResourceDescriptor {
        usage:                TextureResourceUsage::TEXTURE | TextureResourceUsage::SAMPLER,
        sample_type:          Some(TextureSampleType::Float { filterable: true }),
        sampler_binding_type: Some(SamplerBindingType::Filtering),
        dimension:            TextureDimension::D2,
        view_dimension:       TextureViewDimension::D2,
        format,
    }
}
