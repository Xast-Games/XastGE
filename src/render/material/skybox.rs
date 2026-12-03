use std::sync::OnceLock;

use flecs_ecs::macros::Component;

use crate::{
    mesh::Vertex,
    render::{
        RenderDevice,
        include_wgsl,
        registry::RenderRegistry,
        shader_resource::{ShaderResource, ShaderResourceLayout},
        texture::{Texture, TextureHandle, TextureResourceDescriptor, TextureResourceUsage},
        types::*,
    },
};

use super::Material;

#[derive(Debug, Clone, Component)]
pub struct SkyboxMaterial {
    cubemap: TextureHandle,
    resource: OnceLock<ShaderResource>,
}

impl SkyboxMaterial {
    pub fn new(cubemap: TextureHandle) -> Self {
        Self { cubemap, resource: OnceLock::new() }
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
