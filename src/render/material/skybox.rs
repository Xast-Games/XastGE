use std::sync::OnceLock;

use bytemuck::{Pod, Zeroable};
use flecs_ecs::macros::Component;
use glam::Vec2;

use crate::{
    mesh::Vertex,
    render::{
        RenderDevice,
        buffer::{BufferHandle, BufferResourceDescriptor},
        include_wgsl,
        registry::RenderRegistry,
        shader_resource::{ShaderResource, ShaderResourceLayout},
        texture::{Texture, TextureHandle, TextureResourceDescriptor, TextureResourceUsage},
        types::*,
    },
};

use super::Material;

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct SkyParams {
    pub brightness: f32,
    pub sun_boost: f32,
    pub _padding: Vec2,
}

impl Default for SkyParams {
    fn default() -> Self {
        SkyParams {
            brightness: 1.0,
            sun_boost:  8.0,
            _padding:   Vec2::ZERO,
        }
    }
}

#[derive(Debug, Clone, Component)]
pub struct SkyboxMaterial {
    cubemap: TextureHandle,
    params: BufferHandle,
    resource: OnceLock<ShaderResource>,
}

impl SkyboxMaterial {
    pub fn new(cubemap: TextureHandle, params: SkyParams, render_device: &RenderDevice, registry: &mut RenderRegistry) -> Self {
        let params = registry
            .new_buffer::<SkyParams>(render_device, 1, BufferUsages::UNIFORM)
            .and_then_mut(registry, |b| b.fill(render_device, 0, std::slice::from_ref(&params)));

        Self { cubemap, params, resource: OnceLock::new() }
    }
}

impl Material for SkyboxMaterial {
    fn shader() -> ShaderModuleDescriptor<'static> {
        include_wgsl!("../../../assets/shaders/skybox.wgsl")
    }

    fn vertex_layout() -> Option<VertexBufferLayout<'static>> {
        Some(Vertex::vertex_buffer_layout())
    }

    fn shader_resource_layout(render_device: &RenderDevice) -> ShaderResourceLayout {
        ShaderResourceLayout::builder()
            .with_label("Skybox Material")
            .with_texture(&TextureResourceDescriptor {
                usage: TextureResourceUsage::TEXTURE | TextureResourceUsage::SAMPLER,
                sample_type: Some(TextureSampleType::Float { filterable: true }),
                sampler_binding_type: Some(SamplerBindingType::Filtering),
                dimension: TextureDimension::D2,
                view_dimension: TextureViewDimension::Cube,
                format: Texture::DEFAULT_FORMAT,
            })
            .with_buffer(&BufferResourceDescriptor {
                visibility:  ShaderStages::FRAGMENT,
                buffer_type: BufferBindingType::Uniform,
            })
            .build(render_device)
    }

    fn shader_resource(
        &self,
        render_device: &RenderDevice,
        registry: &RenderRegistry,
    ) -> &ShaderResource {
        self.resource.get_or_init(|| {
            ShaderResource::builder()
                .with_texture(
                    registry.get_texture(self.cubemap).unwrap(),
                    TextureResourceUsage::TEXTURE | TextureResourceUsage::SAMPLER,
                )
                .with_buffer(registry.get_buffer(self.params).unwrap())
                .build(
                    render_device,
                    &Self::shader_resource_layout(render_device),
                )
        })
    }

    fn depth_write_enabled() -> bool {
        false
    }

    fn depth_compare() -> CompareFunction {
        CompareFunction::LessEqual
    }

    fn cull_mode() -> Option<Face> {
        Some(Face::Front)
    }
}
