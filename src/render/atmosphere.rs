use bytemuck::{Pod, Zeroable};
use flecs_ecs::macros::Component;
use glam::{Mat4, UVec2, Vec3, Vec4};

use super::{
    RenderDevice, RenderSurface, SCENE_FORMAT,
    buffer::{BufferHandle, BufferResourceDescriptor},
    draw_context::DrawContext,
    include_wgsl,
    lighting::SunUniform,
    pass::ComputeDescriptor,
    pipeline::{ComputePipelineDescriptor, Pipeline, RenderPipelineDescriptor},
    registry::RenderRegistry,
    shader_resource::{ShaderResource, ShaderResourceLayout},
    texture::{Texture, TextureDescriptor, TextureResourceDescriptor, TextureResourceUsage},
    types::*,
};

pub const SKY_VIEW_SIZE: UVec2 = UVec2::new(192, 108);
pub const SKY_VIEW_FORMAT: TextureFormat = TextureFormat::Rgba16Float;
pub const MIN_ALTITUDE: f32 = 0.001;

#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct Atmosphere {
    pub planet_radius: f32,
    pub height: f32,
    pub kilometres_per_unit: f32,
    pub rayleigh_scattering: Vec3,
    pub rayleigh_height: f32,
    pub mie_scattering: f32,
    pub mie_absorption: f32,
    pub mie_height: f32,
    pub mie_anisotropy: f32,
    pub ozone_absorption: Vec3,
    pub ozone_center: f32,
    pub ozone_width: f32,
    pub multiple_scattering: f32,
    pub ground_albedo: Vec3,
    pub sun_radius_degrees: f32,
}

impl Default for Atmosphere {
    fn default() -> Self {
        Atmosphere {
            planet_radius:       6360.0,
            height:              100.0,
            kilometres_per_unit: 0.001,
            rayleigh_scattering: Vec3::new(0.005802, 0.013558, 0.0331),
            rayleigh_height:     8.0,
            mie_scattering:      0.003996,
            mie_absorption:      0.000444,
            mie_height:          1.2,
            mie_anisotropy:      0.8,
            ozone_absorption:    Vec3::new(0.000650, 0.001881, 0.000085),
            ozone_center:        25.0,
            ozone_width:         30.0,
            multiple_scattering: 0.25,
            ground_albedo:       Vec3::splat(0.3),
            sun_radius_degrees:  0.5,
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct AtmosphereUniform {
    pub inverse_view_proj: Mat4,
    pub camera: Vec4,
    pub sun: Vec4,
    pub sun_color: Vec4,
    pub rayleigh: Vec4,
    pub mie: Vec4,
    pub ozone: Vec4,
    pub planet: Vec4,
    pub ground: Vec4,
}

impl AtmosphereUniform {
    pub fn new(atmosphere: &Atmosphere, sun: &SunUniform, camera: Vec3, inverse_view_proj: Mat4) -> AtmosphereUniform {
        let altitude = (camera.y * atmosphere.kilometres_per_unit).clamp(MIN_ALTITUDE, atmosphere.height - MIN_ALTITUDE);

        AtmosphereUniform {
            inverse_view_proj,
            camera:    camera.extend(altitude),
            sun:       sun.sun,
            sun_color: sun.color.truncate().extend(atmosphere.sun_radius_degrees.to_radians()),
            rayleigh:  atmosphere.rayleigh_scattering.extend(atmosphere.rayleigh_height),
            mie:       Vec4::new(
                atmosphere.mie_scattering,
                atmosphere.mie_absorption,
                atmosphere.mie_height,
                atmosphere.mie_anisotropy,
            ),
            ozone:     atmosphere.ozone_absorption.extend(atmosphere.ozone_center),
            planet:    Vec4::new(
                atmosphere.planet_radius,
                atmosphere.planet_radius + atmosphere.height,
                atmosphere.ozone_width,
                atmosphere.multiple_scattering,
            ),
            ground:    atmosphere.ground_albedo.extend(0.0),
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct SkyEnvironment {
    pub sky: Vec4,
    pub ground: Vec4,
    pub sun: Vec4,
}

pub struct Sky {
    view: Texture,
    uniform: BufferHandle,
    environment: BufferHandle,
    view_pipeline: Pipeline,
    environment_pipeline: Pipeline,
    draw_pipeline: Pipeline,
    view_resource: ShaderResource,
    environment_resource: ShaderResource,
    draw_resource: ShaderResource,
}

impl Sky {
    pub fn new(render_device: &RenderDevice, registry: &mut RenderRegistry) -> Sky {
        let view = Texture::new(render_device, TextureDescriptor {
            width:          SKY_VIEW_SIZE.x,
            height:         SKY_VIEW_SIZE.y,
            format:         SKY_VIEW_FORMAT,
            usage:          TextureUsages::TEXTURE_BINDING | TextureUsages::STORAGE_BINDING,
            address_mode_u: AddressMode::Repeat,
            label:          "Sky view".to_owned(),
            ..Default::default()
        });
        let uniform = registry.new_buffer::<AtmosphereUniform>(render_device, 1, BufferUsages::UNIFORM);
        let environment = registry.new_buffer::<SkyEnvironment>(render_device, 1, BufferUsages::UNIFORM | BufferUsages::STORAGE);
        let uniform_buffer = registry.get_buffer(uniform).expect("Atmosphere buffer was just created");
        let environment_buffer = registry.get_buffer(environment).expect("Sky environment buffer was just created");
        let sampled = TextureResourceUsage::TEXTURE | TextureResourceUsage::SAMPLER;

        let view_layout = ShaderResourceLayout::builder()
            .with_label("Sky view")
            .with_buffer(&buffer(ShaderStages::COMPUTE, BufferBindingType::Uniform))
            .with_buffer(&buffer(ShaderStages::COMPUTE, BufferBindingType::Storage { read_only: false }))
            .with_texture(&Sky::view_descriptor(TextureResourceUsage::STORAGE))
            .build(render_device);
        let environment_layout = ShaderResourceLayout::builder()
            .with_label("Sky environment")
            .with_buffer(&buffer(ShaderStages::COMPUTE, BufferBindingType::Storage { read_only: false }))
            .with_texture(&Sky::view_descriptor(sampled))
            .build(render_device);
        let draw_layout = ShaderResourceLayout::builder()
            .with_label("Sky")
            .with_buffer(&buffer(ShaderStages::VERTEX_FRAGMENT, BufferBindingType::Uniform))
            .with_buffer(&buffer(ShaderStages::FRAGMENT, BufferBindingType::Uniform))
            .with_texture(&Sky::view_descriptor(sampled))
            .build(render_device);

        let view_resource = ShaderResource::builder()
            .with_buffer(uniform_buffer)
            .with_buffer(environment_buffer)
            .with_texture(&view, TextureResourceUsage::STORAGE)
            .build(render_device, &view_layout);
        let environment_resource = ShaderResource::builder()
            .with_buffer(environment_buffer)
            .with_texture(&view, sampled)
            .build(render_device, &environment_layout);
        let draw_resource = ShaderResource::builder()
            .with_buffer(uniform_buffer)
            .with_buffer(environment_buffer)
            .with_texture(&view, sampled)
            .build(render_device, &draw_layout);

        let view_pipeline = Pipeline::new_compute(render_device, &ComputePipelineDescriptor {
            shader:   include_wgsl!("../../assets/shaders/sky_view.wgsl"),
            bindings: &[&view_layout],
            label:    "Sky view",
        });
        let environment_pipeline = Pipeline::new_compute(render_device, &ComputePipelineDescriptor {
            shader:   include_wgsl!("../../assets/shaders/sky_environment.wgsl"),
            bindings: &[&environment_layout],
            label:    "Sky environment",
        });
        let draw_pipeline = Pipeline::new_render(render_device, &RenderPipelineDescriptor {
            shader:              include_wgsl!("../../assets/shaders/sky.wgsl"),
            bindings:            &[&draw_layout],
            label:               "Sky",
            vertex_layout:       None,
            surface_formats:     &[SCENE_FORMAT],
            blend_state:         BlendState::REPLACE,
            depth_write_enabled: false,
            depth_compare:       CompareFunction::LessEqual,
            front_face:          FrontFace::Ccw,
            cull_mode:           None,
            topology:            PrimitiveTopology::TriangleList,
        });

        Sky {
            view,
            uniform,
            environment,
            view_pipeline,
            environment_pipeline,
            draw_pipeline,
            view_resource,
            environment_resource,
            draw_resource,
        }
    }

    pub fn view_descriptor(usage: TextureResourceUsage) -> TextureResourceDescriptor {
        TextureResourceDescriptor {
            usage,
            sample_type:          Some(TextureSampleType::Float { filterable: true }),
            sampler_binding_type: Some(SamplerBindingType::Filtering),
            dimension:            TextureDimension::D2,
            view_dimension:       TextureViewDimension::D2,
            format:               SKY_VIEW_FORMAT,
        }
    }

    pub fn view(&self) -> &Texture {
        &self.view
    }

    pub fn environment(&self) -> BufferHandle {
        self.environment
    }

    pub fn write(&self, render_device: &RenderDevice, registry: &RenderRegistry, uniform: &AtmosphereUniform) {
        if let Some(buffer) = registry.get_buffer(self.uniform)
            && let Err(e) = buffer.fill_exact(render_device, 0, std::slice::from_ref(uniform))
        {
            log::error!("Cannot update atmosphere buffer: {e}");
        }
    }

    pub fn bake(&self, ctx: &mut DrawContext) {
        ctx.compute_pass().compute::<Mat4>(ComputeDescriptor {
            instance_data:    None,
            pipeline:         &self.view_pipeline,
            shader_resources: &[&self.view_resource],
            size:             SKY_VIEW_SIZE,
        });
        ctx.compute_pass().compute::<Mat4>(ComputeDescriptor {
            instance_data:    None,
            pipeline:         &self.environment_pipeline,
            shader_resources: &[&self.environment_resource],
            size:             UVec2::ONE,
        });
    }

    pub fn draw(&self, render_device: &RenderDevice, ctx: &mut DrawContext) {
        let canvases: &[&dyn RenderSurface] = &[render_device.scene_texture()];
        let mut pass = ctx.render_pass(canvases, render_device.depth_texture(), Operations {
            load:  LoadOp::Load,
            store: StoreOp::Store,
        });
        pass.set_pipeline(&self.draw_pipeline);
        pass.set_shader_resource(0, &self.draw_resource);
        pass.draw_vertices(0..3);
    }
}

fn buffer(visibility: ShaderStages, buffer_type: BufferBindingType) -> BufferResourceDescriptor {
    BufferResourceDescriptor { visibility, buffer_type }
}
