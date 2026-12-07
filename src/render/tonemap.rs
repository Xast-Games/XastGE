use bytemuck::{Pod, Zeroable};
use flecs_ecs::macros::Component;
use glam::Vec2;

use super::{
    RenderDevice, SCENE_FORMAT, include_wgsl,
    pipeline::{Pipeline, RenderPipelineDescriptor},
    shader_resource::{ShaderResource, ShaderResourceLayout},
    texture::{Texture, TextureResourceDescriptor, TextureResourceUsage},
    types::*,
};

#[cfg(feature = "app")]
pub use module::TonemapModule;

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct TonemapParams {
    pub exposure: f32,
    pub encode_srgb: f32,
    pub _padding: Vec2,
}

impl TonemapParams {
    pub fn new(exposure: f32, target: TextureFormat) -> TonemapParams {
        TonemapParams {
            exposure,
            encode_srgb: if target.is_srgb() { 0.0 } else { 1.0 },
            _padding:    Vec2::ZERO,
        }
    }
}

#[derive(Component)]
pub struct Tonemap {
    pipeline: Pipeline,
    layout: ShaderResourceLayout,
}

impl Tonemap {
    pub fn new(render_device: &RenderDevice) -> Tonemap {
        let layout = Tonemap::layout(render_device);
        let pipeline = Pipeline::new_render(render_device, &RenderPipelineDescriptor {
            shader:              include_wgsl!("../../assets/shaders/tonemap.wgsl"),
            bindings:            &[&layout],
            label:               "Tonemap",
            vertex_layout:       None,
            surface_formats:     &[render_device.surface_format()],
            blend_state:         BlendState::REPLACE,
            depth_write_enabled: false,
            depth_compare:       CompareFunction::Always,
            front_face:          FrontFace::Ccw,
            cull_mode:           None,
            topology:            PrimitiveTopology::TriangleList,
        });
        Tonemap { pipeline, layout }
    }

    pub fn layout(render_device: &RenderDevice) -> ShaderResourceLayout {
        ShaderResourceLayout::builder()
            .with_label("Tonemap")
            .with_texture(&TextureResourceDescriptor {
                usage:                TextureResourceUsage::TEXTURE,
                sample_type:          Some(TextureSampleType::Float { filterable: false }),
                sampler_binding_type: None,
                dimension:            TextureDimension::D2,
                view_dimension:       TextureViewDimension::D2,
                format:               SCENE_FORMAT,
            })
            .build(render_device)
    }

    pub fn scene_resource(&self, render_device: &RenderDevice, scene: &Texture) -> ShaderResource {
        ShaderResource::builder()
            .with_texture(scene, TextureResourceUsage::TEXTURE)
            .build(render_device, &self.layout)
    }

    pub fn pipeline(&self) -> &Pipeline {
        &self.pipeline
    }
}

#[cfg(feature = "app")]
mod module {
    use flecs_ecs::prelude::*;

    use crate::{
        RenderPostProcess, Setup,
        app::RenderSlot,
        render::{
            RenderSurface,
            camera::{Camera, PerspectiveCamera},
        },
    };

    use super::*;

    #[derive(Component)]
    pub struct TonemapModule;

    impl Module for TonemapModule {
        fn module(world: &World) {
            world.component::<Tonemap>().add_trait::<flecs::Singleton>();

            let w = world.clone();
            world.system_named::<&RenderSlot>("Create tonemap")
                .kind(Setup)
                .each(move |slot| {
                    w.set(Tonemap::new(slot.device()));
                });

            let cameras = world.query::<&PerspectiveCamera>()
                .with(Camera::id())
                .build();

            world.system_named::<(&mut RenderSlot, &Tonemap)>("Tonemap the frame")
                .kind(RenderPostProcess)
                .each(move |(slot, tonemap)| {
                    let mut exposure = None;
                    cameras.each(|camera| {
                        exposure.get_or_insert(camera.exposure);
                    });

                    let (device, canvas, ctx) = slot.parts_mut();
                    let params = TonemapParams::new(exposure.unwrap_or(1.0), device.surface_format());
                    let scene = tonemap.scene_resource(device, device.scene_texture());
                    let canvases: &[&dyn RenderSurface] = &[canvas];
                    let mut pass = ctx.render_pass(canvases, device.depth_texture(), Operations {
                        load:  LoadOp::Clear(GpuColor::BLACK),
                        store: StoreOp::Store,
                    });
                    pass.set_pipeline(tonemap.pipeline());
                    pass.set_shader_resource(0, &scene);
                    pass.set_push_constants(&params);
                    pass.draw_vertices(0..3);
                });
        }
    }
}
