use bytemuck::{Pod, Zeroable};
use flecs_ecs::macros::Component;
use glam::{Mat4, UVec2, UVec4, Vec3, Vec4};

use crate::{
    light::{LightSource, SUN_RADIUS_DEGREES, Sunlight},
    math::GlobalTransform,
};

use super::{
    RenderDevice,
    buffer::{BufferHandle, BufferResourceDescriptor},
    registry::RenderRegistry,
    shader::compose,
    shader_resource::{ShaderResource, ShaderResourceLayout},
    texture::{Texture, TextureDescriptor, TextureResourceDescriptor, TextureResourceUsage},
    types::*,
};

#[cfg(feature = "app")]
pub use module::{LightingModule, cast_shadows};

pub const MAX_LIGHTS: usize = 32;
pub const INTENSITY_SCALE: f32 = 0.004;
pub const SHADOW_RESOLUTION: u32 = 2048;
pub const SHADOW_CASCADES: usize = 4;
pub const SHADOW_REACH: f32 = 4000.0;
pub const SKY_VIEW_SIZE: UVec2 = UVec2::new(192, 108);
pub const SKY_VIEW_FORMAT: TextureFormat = TextureFormat::Rgba16Float;
pub const LIGHTMAP_FORMAT: TextureFormat = TextureFormat::Rgba16Float;
pub const LIGHTMAP_DIRECTION_FORMAT: TextureFormat = TextureFormat::Rgba8Unorm;
pub const LIGHTMAP_OCCLUSION_FORMAT: TextureFormat = TextureFormat::R8Unorm;
pub const LIGHTMAP_OCCLUSION_ONE: f32 = 127.0;

pub fn encode_detail_occlusion(ratio: f32) -> u8 {
    (ratio * LIGHTMAP_OCCLUSION_ONE).round().clamp(0.0, 255.0) as u8
}
pub const LIGHTMAP_FACES: usize = 6;
pub const NO_LIGHTMAP: u32 = u32::MAX;

pub const ENVIRONMENT_WGSL: &str = include_str!("../../assets/shaders/common/environment.wgsl");

pub fn lights_wgsl() -> String {
    [
        &format!(
            "const CASCADES: u32 = {SHADOW_CASCADES}u;\nconst MAX_LIGHTS: u32 = {MAX_LIGHTS}u;\n\
             const LIGHTMAP_FACES: u32 = {LIGHTMAP_FACES}u;\nconst NO_LIGHTMAP: u32 = {NO_LIGHTMAP}u;\n\
             const SHADOW_REACH: f32 = {SHADOW_REACH:?};"
        )
        .as_str(),
        ENVIRONMENT_WGSL,
        include_str!("../../assets/shaders/common/lights.wgsl"),
    ]
    .join("\n")
}

pub fn lit_wgsl() -> String {
    [lights_wgsl().as_str(), include_str!("../../assets/shaders/common/lit.wgsl")].join("\n")
}

pub fn shadow_shader() -> ShaderModuleDescriptor<'static> {
    compose("Shadow", &[&lights_wgsl(), include_str!("../../assets/shaders/terrain_shadow.wgsl")])
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShadowFilter {
    Off,
    Hard,
    Soft,
}

impl ShadowFilter {
    pub fn code(self) -> f32 {
        match self {
            ShadowFilter::Off => 0.0,
            ShadowFilter::Soft => 1.0,
            ShadowFilter::Hard => 2.0,
        }
    }
}

#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct ShadowSettings {
    pub extents: [f32; SHADOW_CASCADES],
    pub depth_bias_texels: f32,
    pub normal_offset_texels: f32,
    pub filter: ShadowFilter,
}

impl Default for ShadowSettings {
    fn default() -> Self {
        ShadowSettings {
            extents:              [8.0, 24.0, 72.0, 220.0],
            depth_bias_texels:    1.0,
            normal_offset_texels: 1.5,
            filter:               ShadowFilter::Soft,
        }
    }
}

#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct LitEnvironment {
    pub ambient: f32,
    pub fog_density: f32,
    pub fog_height: f32,
    pub fog_falloff: f32,
    pub parallax: bool,
    pub detail_occlusion: bool,
}

impl Default for LitEnvironment {
    fn default() -> Self {
        LitEnvironment {
            ambient:          1.0,
            fog_density:      0.00012,
            fog_height:       0.0,
            fog_falloff:      0.0,
            parallax:         true,
            detail_occlusion: true,
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct ShadowCascade {
    pub view_proj: Mat4,
    pub offsets: Vec4,
}

impl ShadowCascade {
    pub fn new(view: Mat4, focus: Vec3, extent: f32, shadows: &ShadowSettings) -> ShadowCascade {
        let half = extent.max(1.0);
        let texel = 2.0 * half / SHADOW_RESOLUTION as f32;
        let snap = |v: f32| (v / texel).round() * texel;
        let x = snap(focus.x);
        let y = snap(focus.y);
        let depth = -focus.z;
        let reach = half + SHADOW_REACH;
        let proj = Mat4::orthographic_rh(x - half, x + half, y - half, y + half, depth - reach, depth + reach);

        ShadowCascade {
            view_proj: proj * view,
            offsets:   Vec4::new(
                shadows.depth_bias_texels * texel / (2.0 * reach),
                shadows.normal_offset_texels * texel,
                texel,
                half,
            ),
        }
    }

    pub fn none() -> ShadowCascade {
        ShadowCascade {
            view_proj: Mat4::IDENTITY,
            offsets:   Vec4::ZERO,
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct SunUniform {
    pub cascades: [ShadowCascade; SHADOW_CASCADES],
    pub sun: Vec4,
    pub color: Vec4,
    pub shadows: Vec4,
}

impl SunUniform {
    pub fn new(sun: &Sunlight, transform: &GlobalTransform, shadows: &ShadowSettings, focus: Vec3) -> SunUniform {
        let dir = (transform.rotation() * Vec3::Z).normalize_or(Vec3::Y);
        let up = if dir.y.abs() > 0.99 { Vec3::Z } else { Vec3::Y };
        let view = Mat4::look_at_rh(dir, Vec3::ZERO, up);
        let center = view.transform_point3(focus);

        SunUniform {
            cascades: shadows.extents.map(|extent| ShadowCascade::new(view, center, extent, shadows)),
            sun:      dir.extend(sun.strength),
            color:    sun.color.extend(1.0),
            shadows:  Vec4::new(
                if sun.shadows { shadows.filter.code() } else { 0.0 },
                1.0 / SHADOW_RESOLUTION as f32,
                sun.radius_degrees.max(0.0).to_radians(),
                0.0,
            ),
        }
    }

    pub fn none() -> SunUniform {
        SunUniform {
            cascades: [ShadowCascade::none(); SHADOW_CASCADES],
            sun:      Vec4::new(0.0, 1.0, 0.0, 0.0),
            color:    Vec4::ZERO,
            shadows:  Vec4::new(0.0, 0.0, SUN_RADIUS_DEGREES.to_radians(), 0.0),
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct ShadowCaster {
    pub transform: Mat4,
    pub cascade: UVec4,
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
            cone:      cone.with_w(if light.baked { 1.0 } else { 0.0 }),
        }
    }

    pub fn is_baked(&self) -> bool {
        self.cone.w > 0.5
    }

    pub fn irradiance(&self, point: Vec3, normal: Vec3) -> Vec3 {
        let offset = self.position.truncate() - point;
        let dist = offset.length();
        let reach = self.position.w;
        if dist >= reach || dist <= 1e-4 {
            return Vec3::ZERO;
        }

        let l = offset / dist;
        let fade = (1.0 - (dist / reach).powi(4)).clamp(0.0, 1.0);
        let mut attenuation = fade * fade / (dist * dist).max(0.01);
        if self.cone.z > 0.5 {
            let along = (-l).dot(self.direction.truncate().normalize_or_zero());
            attenuation *= smoothstep(self.cone.y, self.cone.x, along);
        }
        self.color.truncate() * self.color.w * attenuation * normal.dot(l).max(0.0)
    }
}

fn smoothstep(low: f32, high: f32, x: f32) -> f32 {
    let t = ((x - low) / (high - low)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct LightsUniform {
    pub ambient: Vec4,
    pub fog: Vec4,
    pub count: UVec4,
    pub features: UVec4,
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
        uniform.ambient = Vec4::new(environment.ambient, 0.0, 0.0, 0.0);
        uniform.fog = Vec4::new(environment.fog_density, environment.fog_height, environment.fog_falloff, 0.0);
        uniform.count = UVec4::new(nearest.len() as u32, 0, 0, 0);
        uniform.features = UVec4::new(environment.parallax as u32, environment.detail_occlusion as u32, 0, 0);
        for (slot, (light, transform)) in uniform.lights.iter_mut().zip(nearest) {
            *slot = GpuLight::new(light, transform);
        }
        uniform
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct EnvironmentUniform {
    pub sky: Vec4,
    pub ground: Vec4,
    pub sun: Vec4,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct LightmapFace {
    pub normal: Vec4,
    pub u: Vec4,
    pub v: Vec4,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct InstanceUniform {
    pub transform: Mat4,
    pub lightmap: UVec4,
}

impl InstanceUniform {
    pub fn new(transform: &GlobalTransform, slot: Option<&LightmapSlot>) -> InstanceUniform {
        InstanceUniform {
            transform: transform.matrix(),
            lightmap:  UVec4::new(slot.map_or(NO_LIGHTMAP, |slot| slot.base), 0, 0, 0),
        }
    }
}

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct LightmapSlot {
    pub base: u32,
}

#[derive(Component)]
pub struct Lighting {
    shadow_layers: [Texture; SHADOW_CASCADES],
    sky_view: Texture,
    lightmap: Texture,
    lightmap_directions: Texture,
    lightmap_occlusion: Texture,
    sun: BufferHandle,
    lights: BufferHandle,
    environment: BufferHandle,
    lightmap_faces: BufferHandle,
    sun_uniform: SunUniform,
    resource: ShaderResource,
    shadow_resource: ShaderResource,
}

impl Lighting {
    pub fn new(render_device: &RenderDevice, registry: &mut RenderRegistry) -> Lighting {
        let shadow_map = Texture::new(render_device, TextureDescriptor {
            width:          SHADOW_RESOLUTION,
            height:         SHADOW_RESOLUTION,
            depth:          Some(SHADOW_CASCADES as u32),
            format:         TextureFormat::Depth32Float,
            usage:          TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
            view_dimension: TextureViewDimension::D2Array,
            label:          "Shadow cascades".to_owned(),
            ..Default::default()
        })
        .with_comparison(render_device, CompareFunction::LessEqual);
        let shadow_layers = std::array::from_fn(|cascade| shadow_map.layer(cascade as u32));
        let sky_view = Texture::new(render_device, TextureDescriptor {
            width:          SKY_VIEW_SIZE.x,
            height:         SKY_VIEW_SIZE.y,
            format:         SKY_VIEW_FORMAT,
            usage:          TextureUsages::TEXTURE_BINDING | TextureUsages::STORAGE_BINDING | TextureUsages::COPY_SRC,
            address_mode_u: AddressMode::Repeat,
            label:          "Sky view".to_owned(),
            ..Default::default()
        });

        let sun = registry.new_buffer::<SunUniform>(render_device, 1, BufferUsages::UNIFORM);
        let lights = registry.new_buffer::<LightsUniform>(render_device, 1, BufferUsages::UNIFORM);
        let environment = registry.new_buffer::<EnvironmentUniform>(
            render_device,
            1,
            BufferUsages::UNIFORM | BufferUsages::STORAGE | BufferUsages::COPY_SRC,
        );
        let lightmap = Lighting::lightmap_texture(render_device, UVec2::ONE);
        let lightmap_directions = Lighting::lightmap_direction_texture(render_device, UVec2::ONE);
        lightmap_directions.write_bytes(render_device, &[128, 128, 128, 255], 4);
        let lightmap_occlusion = Lighting::lightmap_occlusion_texture(render_device, UVec2::ONE);
        lightmap_occlusion.write_bytes(render_device, &[encode_detail_occlusion(1.0)], 1);
        let lightmap_faces = registry.new_buffer::<LightmapFace>(render_device, 1, BufferUsages::STORAGE);

        let resource = Lighting::resource_of(
            render_device,
            registry,
            [sun, lights, environment, lightmap_faces],
            &sky_view,
            [&lightmap, &lightmap_directions, &lightmap_occlusion],
        );
        let shadow_resource = ShaderResource::builder()
            .with_texture(&shadow_map, TextureResourceUsage::TEXTURE | TextureResourceUsage::SAMPLER)
            .build(render_device, &Lighting::shadow_layout(render_device));

        Lighting {
            shadow_layers,
            sky_view,
            lightmap,
            lightmap_directions,
            lightmap_occlusion,
            sun,
            lights,
            environment,
            lightmap_faces,
            sun_uniform: SunUniform::none(),
            resource,
            shadow_resource,
        }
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
            .with_buffer(&BufferResourceDescriptor {
                visibility:  ShaderStages::FRAGMENT,
                buffer_type: BufferBindingType::Uniform,
            })
            .with_texture(&Lighting::sky_view_descriptor(TextureResourceUsage::TEXTURE | TextureResourceUsage::SAMPLER))
            .with_texture(&TextureResourceDescriptor {
                usage:                TextureResourceUsage::TEXTURE | TextureResourceUsage::SAMPLER,
                sample_type:          Some(TextureSampleType::Float { filterable: true }),
                sampler_binding_type: Some(SamplerBindingType::Filtering),
                dimension:            TextureDimension::D2,
                view_dimension:       TextureViewDimension::D2,
                format:               LIGHTMAP_FORMAT,
            })
            .with_buffer(&BufferResourceDescriptor {
                visibility:  ShaderStages::VERTEX,
                buffer_type: BufferBindingType::Storage { read_only: true },
            })
            .with_texture(&TextureResourceDescriptor {
                usage:                TextureResourceUsage::TEXTURE | TextureResourceUsage::SAMPLER,
                sample_type:          Some(TextureSampleType::Float { filterable: true }),
                sampler_binding_type: Some(SamplerBindingType::Filtering),
                dimension:            TextureDimension::D2,
                view_dimension:       TextureViewDimension::D2,
                format:               LIGHTMAP_DIRECTION_FORMAT,
            })
            .with_texture(&TextureResourceDescriptor {
                usage:                TextureResourceUsage::TEXTURE | TextureResourceUsage::SAMPLER,
                sample_type:          Some(TextureSampleType::Float { filterable: true }),
                sampler_binding_type: Some(SamplerBindingType::Filtering),
                dimension:            TextureDimension::D2,
                view_dimension:       TextureViewDimension::D2,
                format:               LIGHTMAP_OCCLUSION_FORMAT,
            })
            .build(render_device)
    }

    pub fn lightmap_texture(render_device: &RenderDevice, size: UVec2) -> Texture {
        Texture::new(render_device, TextureDescriptor {
            width:  size.x,
            height: size.y,
            format: LIGHTMAP_FORMAT,
            label:  "Lightmap".to_owned(),
            ..Default::default()
        })
    }

    pub fn lightmap_direction_texture(render_device: &RenderDevice, size: UVec2) -> Texture {
        Texture::new(render_device, TextureDescriptor {
            width:  size.x,
            height: size.y,
            format: LIGHTMAP_DIRECTION_FORMAT,
            label:  "Lightmap directions".to_owned(),
            ..Default::default()
        })
    }

    pub fn lightmap_occlusion_texture(render_device: &RenderDevice, size: UVec2) -> Texture {
        Texture::new(render_device, TextureDescriptor {
            width:  size.x,
            height: size.y,
            format: LIGHTMAP_OCCLUSION_FORMAT,
            label:  "Lightmap occlusion".to_owned(),
            ..Default::default()
        })
    }

    fn resource_of(
        render_device: &RenderDevice,
        registry: &RenderRegistry,
        buffers: [BufferHandle; 4],
        sky_view: &Texture,
        lightmaps: [&Texture; 3],
    ) -> ShaderResource {
        let [lightmap, directions, occlusion] = lightmaps;
        let [sun, lights, environment, faces] = buffers.map(|handle| registry.get_buffer(handle).expect("Lighting owns its buffers"));
        let sampled = TextureResourceUsage::TEXTURE | TextureResourceUsage::SAMPLER;
        ShaderResource::builder()
            .with_buffer(sun)
            .with_buffer(lights)
            .with_buffer(environment)
            .with_texture(sky_view, sampled)
            .with_texture(lightmap, sampled)
            .with_buffer(faces)
            .with_texture(directions, sampled)
            .with_texture(occlusion, sampled)
            .build(render_device, &Lighting::layout(render_device))
    }

    pub fn set_lightmap(
        &mut self,
        render_device: &RenderDevice,
        registry: &mut RenderRegistry,
        lightmap: Texture,
        directions: Texture,
        occlusion: Texture,
        faces: &[LightmapFace],
    ) {
        let zero = [LightmapFace::zeroed()];
        let faces = if faces.is_empty() { &zero[..] } else { faces };
        let buffer = registry.new_buffer::<LightmapFace>(render_device, faces.len(), BufferUsages::STORAGE);
        if let Some(storage) = registry.get_buffer(buffer)
            && let Err(e) = storage.fill_exact(render_device, 0, faces)
        {
            log::error!("Cannot upload lightmap faces: {e}");
        }
        registry.remove_buffer(self.lightmap_faces);
        self.lightmap_faces = buffer;
        self.lightmap = lightmap;
        self.lightmap_directions = directions;
        self.lightmap_occlusion = occlusion;
        self.resource = Lighting::resource_of(
            render_device,
            registry,
            [self.sun, self.lights, self.environment, self.lightmap_faces],
            &self.sky_view,
            [&self.lightmap, &self.lightmap_directions, &self.lightmap_occlusion],
        );
    }

    pub fn shadow_layout(render_device: &RenderDevice) -> ShaderResourceLayout {
        ShaderResourceLayout::builder()
            .with_label("Shadow cascades")
            .with_texture(&TextureResourceDescriptor {
                usage:                TextureResourceUsage::TEXTURE | TextureResourceUsage::SAMPLER,
                sample_type:          Some(TextureSampleType::Depth),
                sampler_binding_type: Some(SamplerBindingType::Comparison),
                dimension:            TextureDimension::D2,
                view_dimension:       TextureViewDimension::D2Array,
                format:               TextureFormat::Depth32Float,
            })
            .build(render_device)
    }

    pub fn sky_view_descriptor(usage: TextureResourceUsage) -> TextureResourceDescriptor {
        TextureResourceDescriptor {
            usage,
            sample_type:          Some(TextureSampleType::Float { filterable: true }),
            sampler_binding_type: Some(SamplerBindingType::Filtering),
            dimension:            TextureDimension::D2,
            view_dimension:       TextureViewDimension::D2,
            format:               SKY_VIEW_FORMAT,
        }
    }

    pub fn write(&mut self, render_device: &RenderDevice, registry: &RenderRegistry, sun: &SunUniform, lights: &LightsUniform) {
        self.sun_uniform = *sun;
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

    pub fn shadow_layers(&self) -> &[Texture] {
        &self.shadow_layers
    }

    pub fn sky_view(&self) -> &Texture {
        &self.sky_view
    }

    pub fn environment(&self) -> BufferHandle {
        self.environment
    }

    pub fn sun(&self) -> &SunUniform {
        &self.sun_uniform
    }

    pub fn casts_shadows(&self) -> bool {
        self.sun_uniform.shadows.x > 0.5
    }
}

#[cfg(feature = "app")]
mod module {
    use flecs_ecs::prelude::*;

    use crate::{
        RenderShadows, Setup,
        app::RenderSlot,
        light::{LightSource, Sunlight},
        math::{GlobalTransform, TransformModule},
        mesh::MeshHandle,
        render::{
            Drawable, RenderDevice, RenderSurface,
            camera::{CameraModule, MainView},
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
            world.import::<CameraModule>();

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

            let suns = world.query::<(&Sunlight, &GlobalTransform)>().build();
            let sources = world.query::<(&LightSource, &GlobalTransform)>().build();

            world.system_named::<(
                &mut RenderSlot,
                &RenderRegistry,
                &mut Lighting,
                &ShadowSettings,
                &LitEnvironment,
                &MainView,
            )>("Upload lights")
                .kind(RenderShadows)
                .each(move |(slot, registry, lighting, shadows, environment, view)| {
                    let mut sun = None;
                    suns.each(|(light, transform)| {
                        sun.get_or_insert_with(|| SunUniform::new(light, transform, shadows, view.position));
                    });
                    let mut sun = sun.unwrap_or_else(SunUniform::none);
                    sun.shadows.w = view.noise_rotation();

                    let mut lights = Vec::new();
                    sources.each(|(light, transform)| lights.push((*light, *transform)));
                    let lights = LightsUniform::new(environment, view.position, &lights);

                    let (device, _, ctx) = slot.parts_mut();
                    lighting.write(device, registry, &sun, &lights);
                    if lighting.casts_shadows() {
                        for layer in lighting.shadow_layers() {
                            ctx.clear_depth(layer);
                        }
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

        let mut casters = world.query::<(&MeshHandle<V>, &M, &GlobalTransform)>().build();
        let name = format!("Cast {} shadows", pretty_type_name::<M>());
        let mut pipeline = None;

        world.system_named::<(
            &mut RenderSlot,
            &RenderRegistry,
            &Lighting,
        )>(&name)
            .kind(RenderShadows)
            .each(move |(slot, registry, lighting)| {
                if !lighting.casts_shadows() || !casters.is_true() {
                    return;
                }
                let Some(layout) = M::vertex_layout() else {
                    return;
                };

                let (device, _, ctx) = slot.parts_mut();
                let pipeline = pipeline.get_or_insert_with(|| shadow_pipeline(device, layout));

                let no_color: &[&dyn RenderSurface] = &[];
                for (cascade, layer) in lighting.shadow_layers().iter().enumerate() {
                    let mut pass = ctx.render_pass(no_color, layer, Operations {
                        load:  LoadOp::Load,
                        store: StoreOp::Store,
                    });
                    pass.set_pipeline(pipeline);
                    pass.set_shader_resource(0, lighting.resource());

                    casters.each(|(mesh, _, transform)| {
                        shadow_draw(&mut pass, registry, mesh, transform, cascade as u32);
                    });
                }
            });
    }

    fn shadow_pipeline(render_device: &RenderDevice, vertex_layout: VertexBufferLayout<'static>) -> Pipeline {
        Pipeline::new_render(render_device, &RenderPipelineDescriptor {
            shader:              shadow_shader(),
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
        cascade: u32,
    ) {
        let Some(vertices) = registry.get_buffer(mesh.vertex_buffer()) else {
            return;
        };
        let Some(indices) = mesh.index_buffer().and_then(|h| registry.get_buffer(h)) else {
            return;
        };
        pass.set_push_constants(&ShadowCaster {
            transform: transform.matrix(),
            cascade:   UVec4::new(cascade, 0, 0, 0),
        });
        pass.draw_indexed_buffers(vertices, indices, 0..mesh.count());
    }
}
