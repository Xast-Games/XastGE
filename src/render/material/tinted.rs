use std::sync::OnceLock;

use flecs_ecs::macros::Component;
use glam::Vec3;
use image::ImageError;

use crate::{
    mesh::Vertex,
    render::{
        RenderDevice,
        buffer::{BufferHandle, BufferResourceDescriptor},
        include_wgsl,
        registry::RenderRegistry,
        shader_resource::{ShaderResource, ShaderResourceLayout},
        texture::{Texture, TextureDescriptor, TextureHandle, TextureResourceDescriptor, TextureResourceUsage},
        types::*,
    },
};

use super::Material;

#[derive(Debug, Component)]
pub struct TintedTextureMaterial {
    albedo: TextureHandle,
    pub tint: Vec3,
    tint_buffer: BufferHandle,
    resource: OnceLock<ShaderResource>,
}

impl TintedTextureMaterial {
    pub fn new(
        path: &str, 
        tint: Vec3,
        render_device: &RenderDevice,
        registry: &mut RenderRegistry,
    ) -> Result<TintedTextureMaterial, ImageError> {
        let albedo = registry
            .load_texture(render_device, path, TextureDescriptor::default())?;

        let tint_buffer = registry
            .new_buffer::<Vec3>(render_device, 1, BufferUsages::UNIFORM)
            .and_then_mut(registry, |b| b.fill(render_device, 0, &[tint]));

        Ok(TintedTextureMaterial {
            albedo,
            tint,
            tint_buffer,
            resource: OnceLock::new(),
        })
    }

    pub fn update_tint(
        &mut self,
        new_tint: Vec3,
        render_device: &RenderDevice,
        registry: &mut RenderRegistry,
    ) {
        self.tint = new_tint;
        registry
            .get_buffer(self.tint_buffer)
            .expect("Cannot update tint buffer")
            .fill_exact(render_device, 0, &[new_tint])
            .expect("Failed to update tint buffer");
    }
}

impl Material for TintedTextureMaterial {
    fn shader() -> ShaderModuleDescriptor<'static> {
        include_wgsl!("../../../assets/shaders/basic.wgsl")
    }

    fn vertex_layout() -> Option<VertexBufferLayout<'static>> {
        Some(Vertex::vertex_buffer_layout())
    }

    fn shader_resource_layout(render_device: &RenderDevice) -> ShaderResourceLayout {
        ShaderResourceLayout::builder()
            .with_label("Tinted Texture Material")
            .with_texture(&TextureResourceDescriptor {
                usage: TextureResourceUsage::TEXTURE | TextureResourceUsage::SAMPLER,
                sample_type: Some(TextureSampleType::Float { filterable: true }),
                sampler_binding_type: Some(SamplerBindingType::Filtering),
                dimension: TextureDimension::D2,
                view_dimension: TextureViewDimension::D2,
                format: Texture::DEFAULT_FORMAT,
            })
            .with_buffer(&BufferResourceDescriptor {
                visibility: ShaderStages::FRAGMENT,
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
                    registry.get_texture(self.albedo).unwrap(),
                    TextureResourceUsage::TEXTURE | TextureResourceUsage::SAMPLER,
                )
                .with_buffer(registry.get_buffer(self.tint_buffer).unwrap())
                .build(
                    render_device, 
                    &Self::shader_resource_layout(render_device),
                )
        })
    }
}
