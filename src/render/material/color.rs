use std::sync::OnceLock;

use flecs_ecs::macros::Component;
use glam::Vec3;

use crate::{
    mesh::Vertex,
    render::{
        RenderDevice,
        buffer::{BufferHandle, BufferResourceDescriptor},
        include_wgsl,
        registry::RenderRegistry,
        shader_resource::{ShaderResource, ShaderResourceLayout},
        types::*,
    },
    utils::Color,
};

use super::Material;

#[derive(Debug, Component)]
pub struct ColorMaterial {
    color: Color,
    color_buffer: BufferHandle,
    dirty: bool,
    resource: OnceLock<ShaderResource>,
}

impl ColorMaterial {
    pub fn new(
        color: Color,
        render_device: &RenderDevice,
        registry: &mut RenderRegistry,
    ) -> ColorMaterial {
        let color_buffer = registry
            .new_buffer::<Vec3>(render_device, 1, BufferUsages::UNIFORM)
            .and_then_mut(registry, |b| b.fill(render_device, 0, &[color.0]));

        ColorMaterial {
            color,
            color_buffer,
            dirty: false,
            resource: OnceLock::new(),
        }
    }

    pub fn release(&self, registry: &mut RenderRegistry) {
        registry.remove_buffer(self.color_buffer);
    }

    pub fn update_color(
        &mut self,
        new_color: Color,
        render_device: &RenderDevice,
        registry: &RenderRegistry,
    ) {
        self.color = new_color;
        registry
            .get_buffer(self.color_buffer)
            .expect("Cannot update color buffer")
            .fill_exact(render_device, 0, &[new_color.0])
            .expect("Failed to update color buffer");
    }

    // Sets color without updating the inner buffer. Must call `update`
    // afterwards or just use single `update_color` method
    pub fn set_color(&mut self, color: Color) {
        self.color = color;
        self.dirty = true;
    }

    pub fn update(
        &self, 
        registry: &RenderRegistry, 
        render_device: &RenderDevice,
    ) {
        if !self.dirty {
            return;
        }

        registry
            .get_buffer(self.color_buffer)
            .expect("Cannot update color buffer")
            .fill_exact(render_device, 0, &[self.color.0])
            .expect("Failed to update color buffer");
    }
}

impl Material for ColorMaterial {
    fn shader() -> ShaderModuleDescriptor<'static> {
        include_wgsl!("../../../assets/shaders/color.wgsl")
    }

    fn vertex_layout() -> Option<VertexBufferLayout<'static>> {
        Some(Vertex::vertex_buffer_layout())
    }

    fn shader_resource_layout(render_device: &RenderDevice) -> ShaderResourceLayout {
        ShaderResourceLayout::builder()
            .with_label("Color Material")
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
                .with_buffer(registry.get_buffer(self.color_buffer).unwrap())
                .build(
                    render_device, 
                    &Self::shader_resource_layout(render_device),
                )
        })
    }
}
