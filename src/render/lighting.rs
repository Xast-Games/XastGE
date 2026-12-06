use bytemuck::{Pod, Zeroable};
use flecs_ecs::macros::Component;
use glam::{Mat4, UVec4, Vec3, Vec4};

use crate::{
    light::{LightSource, Sunlight},
    math::GlobalTransform,
};

use super::{
    RenderDevice,
    buffer::{BufferHandle, BufferResourceDescriptor},
    registry::RenderRegistry,
    shader_resource::{ShaderResource, ShaderResourceLayout},
    texture::{Texture, TextureDescriptor, TextureResourceDescriptor, TextureResourceUsage},
    types::*,
};

#[cfg(feature = "app")]
pub use module::{LightingModule, cast_shadows};

pub const MAX_LIGHTS: usize = 32;
pub const INTENSITY_SCALE: f32 = 0.004;
pub const SHADOW_RESOLUTION: u32 = 2048;

#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct ShadowSettings {
    pub extent: f32,
    pub depth_bias: f32,
    pub normal_offset_texels: f32,
}

impl Default for ShadowSettings {
    fn default() -> Self {
        ShadowSettings {
            extent:               150.0,
            depth_bias:           0.1,
            normal_offset_texels: 1.5,
        }
    }
}

#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct LitEnvironment {
    pub sky: Vec3,
    pub ground: Vec3,
    pub ambient: f32,
    pub fog_color: Vec3,
    pub fog_density: f32,
}

impl Default for LitEnvironment {
    fn default() -> Self {
        LitEnvironment {
            sky:         Vec3::new(0.55, 0.68, 0.85),
            ground:      Vec3::new(0.25, 0.22, 0.18),
            ambient:     0.4,
            fog_color:   Vec3::new(0.55, 0.68, 0.85),
            fog_density: 0.00012,
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct SunUniform {
    pub view_proj: Mat4,
    pub sun: Vec4,
    pub params: Vec4,
    pub color: Vec4,
}

impl SunUniform {
    pub fn new(sun: &Sunlight, transform: &GlobalTransform, shadows: &ShadowSettings, focus: Vec3) -> SunUniform {
        let dir = (transform.rotation() * Vec3::Z).normalize_or(Vec3::Y);
        let resolution = SHADOW_RESOLUTION as f32;
        let half = shadows.extent.max(10.0);
        let center = Vec3::new(focus.x, 0.0, focus.z);
        let up = if dir.y.abs() > 0.99 { Vec3::Z } else { Vec3::Y };

        let view = Mat4::look_at_rh(dir, Vec3::ZERO, up);
        let texel = 2.0 * half / resolution;
        let p = view.transform_point3(center);
        let (sx, sy) = ((p.x / texel).round() * texel, (p.y / texel).round() * texel);
        let depth = -p.z;
        let reach = half + 4000.0;
        let proj = Mat4::orthographic_rh(sx - half, sx + half, sy - half, sy + half, depth - reach, depth + reach);

        SunUniform {
            view_proj: proj * view,
            sun:       dir.extend(sun.strength),
            params:    Vec4::new(
                1.0 / resolution,
                shadows.depth_bias / (2.0 * reach),
                shadows.normal_offset_texels * texel,
                if sun.shadows { 1.0 } else { 0.0 },
            ),
            color:     sun.color.extend(1.0),
        }
    }

    pub fn none() -> SunUniform {
        SunUniform {
            view_proj: Mat4::IDENTITY,
            sun:       Vec4::new(0.0, 1.0, 0.0, 0.0),
            params:    Vec4::ZERO,
            color:     Vec4::ZERO,
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct GpuLight {
    pub position: Vec4,
    pub color: Vec4,
    pub direction: Vec4,
    pub cone: Vec4,
}

impl GpuLight {
    pub fn new(light: &LightSource, transform: &GlobalTransform) -> GpuLight {
        let cone = match light.cone {
            Some(cone) => {
                let outer = cone.outer_degrees.clamp(0.5, 89.5);
                let inner = cone.inner_degrees.clamp(0.0, outer - 0.25);
                Vec4::new(inner.to_radians().cos(), outer.to_radians().cos(), 1.0, 0.0)
            }
            None => Vec4::ZERO,
        };

        GpuLight {
            position:  transform.translation().extend(light.range),
            color:     light.color.extend(light.intensity * INTENSITY_SCALE),
            direction: (transform.rotation() * Vec3::NEG_Z).normalize_or(Vec3::NEG_Y).extend(0.0),
            cone,
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct LightsUniform {
    pub sky: Vec4,
    pub ground: Vec4,
    pub fog: Vec4,
    pub count: UVec4,
    pub lights: [GpuLight; MAX_LIGHTS],
}

impl LightsUniform {
    pub fn new(environment: &LitEnvironment, focus: Vec3, lights: &[(LightSource, GlobalTransform)]) -> LightsUniform {
        let mut nearest: Vec<&(LightSource, GlobalTransform)> = lights
            .iter()
            .filter(|(light, _)| light.range > 0.0 && light.intensity > 0.0)
            .collect();
        let reach = |(light, transform): &(LightSource, GlobalTransform)| transform.translation().distance(focus) - light.range;
        nearest.sort_by(|a, b| reach(a).total_cmp(&reach(b)));
        nearest.truncate(MAX_LIGHTS);

        let mut uniform = LightsUniform::zeroed();
        uniform.sky = environment.sky.extend(environment.ambient);
        uniform.ground = environment.ground.extend(0.0);
        uniform.fog = environment.fog_color.extend(environment.fog_density);
        uniform.count = UVec4::new(nearest.len() as u32, 0, 0, 0);
        for (slot, (light, transform)) in uniform.lights.iter_mut().zip(nearest) {
            *slot = GpuLight::new(light, transform);
        }
        uniform
    }
}

#[derive(Component)]
pub struct Lighting {
    shadow_map: Texture,
    sun: BufferHandle,
    lights: BufferHandle,
    resource: ShaderResource,
    shadow_resource: ShaderResource,
    casts_shadows: bool,
}

impl Lighting {
    pub fn new(render_device: &RenderDevice, registry: &mut RenderRegistry) -> Lighting {
        let shadow_map = Texture::new(render_device, TextureDescriptor {
            width:  SHADOW_RESOLUTION,
            height: SHADOW_RESOLUTION,
            format: TextureFormat::Depth32Float,
            usage:  TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
            label:  "Shadow map".to_owned(),
            ..Default::default()
        });

        let sun = registry.new_buffer::<SunUniform>(render_device, 1, BufferUsages::UNIFORM);
        let lights = registry.new_buffer::<LightsUniform>(render_device, 1, BufferUsages::UNIFORM);

        let resource = ShaderResource::builder()
            .with_buffer(registry.get_buffer(sun).expect("Sun buffer was just created"))
            .with_buffer(registry.get_buffer(lights).expect("Lights buffer was just created"))
            .build(render_device, &Lighting::layout(render_device));
        let shadow_resource = ShaderResource::builder()
            .with_texture(&shadow_map, TextureResourceUsage::TEXTURE)
            .build(render_device, &Lighting::shadow_layout(render_device));

        Lighting { shadow_map, sun, lights, resource, shadow_resource, casts_shadows: false }
    }

    pub fn layout(render_device: &RenderDevice) -> ShaderResourceLayout {
        ShaderResourceLayout::builder()
            .with_label("Lighting")
            .with_buffer(&BufferResourceDescriptor {
                visibility:  ShaderStages::VERTEX_FRAGMENT,
                buffer_type: BufferBindingType::Uniform,
            })
            .with_buffer(&BufferResourceDescriptor {
                visibility:  ShaderStages::FRAGMENT,
                buffer_type: BufferBindingType::Uniform,
            })
            .build(render_device)
    }

    pub fn shadow_layout(render_device: &RenderDevice) -> ShaderResourceLayout {
        ShaderResourceLayout::builder()
            .with_label("Shadow map")
            .with_texture(&TextureResourceDescriptor {
                usage:                TextureResourceUsage::TEXTURE,
                sample_type:          Some(TextureSampleType::Depth),
                sampler_binding_type: None,
                dimension:            TextureDimension::D2,
                view_dimension:       TextureViewDimension::D2,
                format:               TextureFormat::Depth32Float,
            })
            .build(render_device)
    }

    pub fn write(&self, render_device: &RenderDevice, registry: &RenderRegistry, sun: &SunUniform, lights: &LightsUniform) {
        if let Some(buffer) = registry.get_buffer(self.sun)
            && let Err(e) = buffer.fill_exact(render_device, 0, std::slice::from_ref(sun))
        {
            log::error!("Cannot update sun buffer: {e}");
        }
        if let Some(buffer) = registry.get_buffer(self.lights)
            && let Err(e) = buffer.fill_exact(render_device, 0, std::slice::from_ref(lights))
        {
            log::error!("Cannot update lights buffer: {e}");
        }
    }

    pub fn resource(&self) -> &ShaderResource {
        &self.resource
    }

    pub fn shadow_resource(&self) -> &ShaderResource {
        &self.shadow_resource
    }

    pub fn shadow_map(&self) -> &Texture {
        &self.shadow_map
    }

    pub fn casts_shadows(&self) -> bool {
        self.casts_shadows
    }
}

#[cfg(feature = "app")]
mod module {
    use flecs_ecs::prelude::*;
    use glam::Vec3;

    use crate::{
        RenderShadows, Setup, Update,
        app::{ClearColor, RenderSlot},
        light::{LightSource, Sunlight},
        math::{GlobalTransform, TransformModule},
        mesh::MeshHandle,
        render::{
            Drawable, RenderDevice, RenderSurface,
            camera::PerspectiveCamera,
            include_wgsl,
            material::Material,
            pass::RenderPass,
            pipeline::{Pipeline, RenderPipelineDescriptor},
            registry::{RenderRegistry, RenderRegistryModule},
        },
    };

    use pretty_type_name::pretty_type_name;

    use super::*;

    #[derive(Component)]
    pub struct LightingModule;

    impl Module for LightingModule {
        fn module(world: &World) {
            world.import::<TransformModule>();
            world.import::<RenderRegistryModule>();

            world.component::<ShadowSettings>().add_trait::<flecs::Singleton>();
            world.set(ShadowSettings::default());

            world.component::<LitEnvironment>().add_trait::<flecs::Singleton>();
            world.set(LitEnvironment::default());

            world.component::<Lighting>().add_trait::<flecs::Singleton>();

            let w = world.clone();
            world.system_named::<(
                &mut RenderRegistry,
                &RenderSlot,
            )>("Create lighting")
                .kind(Setup)
                .each(move |(registry, slot)| {
                    w.set(Lighting::new(slot.device(), registry));
                });

            world.system_named::<(
                &LitEnvironment,
                &mut ClearColor,
            )>("Clear with sky color")
                .kind(Update)
                .each(|(environment, clear)| {
                    clear.0 = GpuColor {
                        r: environment.sky.x as f64,
                        g: environment.sky.y as f64,
                        b: environment.sky.z as f64,
                        a: 1.0,
                    };
                });

            let cameras = world.query::<&GlobalTransform>()
                .with(PerspectiveCamera::id())
                .build();
            let suns = world.query::<(&Sunlight, &GlobalTransform)>().build();
            let sources = world.query::<(&LightSource, &GlobalTransform)>().build();

            world.system_named::<(
                &mut RenderSlot,
                &RenderRegistry,
                &mut Lighting,
                &ShadowSettings,
                &LitEnvironment,
            )>("Upload lights")
                .kind(RenderShadows)
                .each(move |(slot, registry, lighting, shadows, environment)| {
                    let mut focus = None;
                    cameras.each(|transform| {
                        focus.get_or_insert(transform.translation());
                    });
                    let focus = focus.unwrap_or(Vec3::ZERO);

                    let mut sun = None;
                    suns.each(|(light, transform)| {
                        sun.get_or_insert((*light, *transform));
                    });
                    let sun_uniform = match &sun {
                        Some((light, transform)) => SunUniform::new(light, transform, shadows, focus),
                        None => SunUniform::none(),
                    };
                    lighting.casts_shadows = sun.is_some_and(|(light, _)| light.shadows);

                    let mut lights = Vec::new();
                    sources.each(|(light, transform)| lights.push((*light, *transform)));
                    let lights_uniform = LightsUniform::new(environment, focus, &lights);

                    let (device, _, ctx) = slot.parts_mut();
                    lighting.write(device, registry, &sun_uniform, &lights_uniform);
                    if lighting.casts_shadows {
                        ctx.clear_depth(lighting.shadow_map());
                    }
                });
        }
    }

    pub fn cast_shadows<M, V>(world: &World)
    where
        M: Material + 'static,
        V: Send + Sync + 'static,
    {
        world.import::<LightingModule>();

        let casters = world.query::<(&MeshHandle<V>, &M, &GlobalTransform)>().build();
        let name = format!("Cast {} shadows", pretty_type_name::<M>());
        let mut pipeline = None;

        world.system_named::<(
            &mut RenderSlot,
            &RenderRegistry,
            &Lighting,
        )>(&name)
            .kind(RenderShadows)
            .each(move |(slot, registry, lighting)| {
                if !lighting.casts_shadows() {
                    return;
                }
                let Some(layout) = M::vertex_layout() else {
                    return;
                };

                let (device, _, ctx) = slot.parts_mut();
                let pipeline = pipeline.get_or_insert_with(|| shadow_pipeline(device, layout));

                let no_color: &[&dyn RenderSurface] = &[];
                let mut pass = ctx.render_pass(no_color, lighting.shadow_map(), Operations {
                    load:  LoadOp::Load,
                    store: StoreOp::Store,
                });
                pass.set_pipeline(pipeline);
                pass.set_shader_resource(0, lighting.resource());

                casters.each(|(mesh, _, transform)| {
                    shadow_draw(&mut pass, registry, mesh, transform);
                });
            });
    }

    fn shadow_pipeline(render_device: &RenderDevice, vertex_layout: VertexBufferLayout<'static>) -> Pipeline {
        Pipeline::new_render(render_device, &RenderPipelineDescriptor {
            shader:              include_wgsl!("../../assets/shaders/terrain_shadow.wgsl"),
            bindings:            &[&Lighting::layout(render_device)],
            label:               "Shadow",
            vertex_layout:       Some(vertex_layout),
            surface_formats:     &[],
            blend_state:         BlendState::REPLACE,
            depth_write_enabled: true,
            depth_compare:       CompareFunction::Less,
            front_face:          FrontFace::Ccw,
            cull_mode:           None,
            topology:            PrimitiveTopology::TriangleList,
        })
    }

    fn shadow_draw<V: Send + Sync + 'static>(
        pass: &mut RenderPass<'_>,
        registry: &RenderRegistry,
        mesh: &MeshHandle<V>,
        transform: &GlobalTransform,
    ) {
        let Some(vertices) = registry.get_buffer(mesh.vertex_buffer()) else {
            return;
        };
        let Some(indices) = mesh.index_buffer().and_then(|h| registry.get_buffer(h)) else {
            return;
        };
        pass.set_push_constants(&transform.matrix());
        pass.draw_indexed_buffers(vertices, indices, 0..mesh.count());
    }
}
