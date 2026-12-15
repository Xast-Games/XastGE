use bytemuck::{Pod, Zeroable};
use flecs_ecs::macros::Component;
use glam::{Mat4, UVec2, Vec2};

use super::{
    RenderDevice, SCENE_FORMAT, VELOCITY_FORMAT, include_wgsl,
    buffer::{BufferHandle, BufferResourceDescriptor},
    camera::{Antialiasing, MainView},
    draw_context::DrawContext,
    pass::ComputeDescriptor,
    pipeline::{ComputePipelineDescriptor, Pipeline, RenderPipelineDescriptor},
    registry::RenderRegistry,
    shader_resource::{ShaderResource, ShaderResourceLayout},
    texture::{Texture, TextureDescriptor, TextureResourceDescriptor, TextureResourceUsage},
    types::*,
};

#[cfg(feature = "app")]
pub use module::{TemporalModule, write_motion};

#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct PreviousTransform {
    pub matrix: Mat4,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct MotionView {
    pub jittered: Mat4,
    pub current: Mat4,
    pub previous: Mat4,
}

impl MotionView {
    pub fn new(view: &MainView) -> MotionView {
        MotionView {
            jittered: view.jittered(),
            current:  view.view_proj,
            previous: view.previous_view_proj,
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct MotionInstance {
    pub transform: Mat4,
    pub previous: Mat4,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct ResolveUniform {
    pub inverse_view_proj: Mat4,
    pub previous_view_proj: Mat4,
    pub jitter: Vec2,
    pub history: f32,
    pub _padding: f32,
}

impl ResolveUniform {
    pub fn new(view: &MainView, history: bool) -> ResolveUniform {
        ResolveUniform {
            inverse_view_proj:  view.jittered().inverse(),
            previous_view_proj: view.previous_view_proj,
            jitter:             view.jitter,
            history:            if history { 1.0 } else { 0.0 },
            _padding:           0.0,
        }
    }
}

struct History {
    textures: [Texture; 2],
    current: usize,
    size: UVec2,
    valid: bool,
}

impl History {
    fn new(render_device: &RenderDevice, size: UVec2) -> History {
        let texture = || Texture::new(render_device, TextureDescriptor {
            width:  size.x,
            height: size.y,
            format: SCENE_FORMAT,
            usage:  TextureUsages::STORAGE_BINDING | TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC,
            label:  "Temporal history".to_owned(),
            ..Default::default()
        });
        History {
            textures: [texture(), texture()],
            current:  0,
            size,
            valid:    false,
        }
    }
}

#[derive(Component)]
pub struct Temporal {
    motion_view: BufferHandle,
    motion_layout: ShaderResourceLayout,
    motion_resource: ShaderResource,
    resolve_uniform: BufferHandle,
    resolve_layout: ShaderResourceLayout,
    resolve_pipeline: Pipeline,
    history: Option<History>,
}

impl Temporal {
    pub fn new(render_device: &RenderDevice, registry: &mut RenderRegistry) -> Temporal {
        let motion_view = registry.new_buffer::<MotionView>(render_device, 1, BufferUsages::UNIFORM);
        let resolve_uniform = registry.new_buffer::<ResolveUniform>(render_device, 1, BufferUsages::UNIFORM);
        let motion_layout = Temporal::motion_layout(render_device);
        let resolve_layout = Temporal::resolve_layout(render_device);
        let motion_resource = ShaderResource::builder()
            .with_buffer(registry.get_buffer(motion_view).expect("Motion view buffer was just registered"))
            .build(render_device, &motion_layout);
        let resolve_pipeline = Pipeline::new_compute(render_device, &ComputePipelineDescriptor {
            shader:   Temporal::resolve_shader(),
            bindings: &[&resolve_layout],
            label:    "Temporal resolve",
        });

        Temporal {
            motion_view,
            motion_layout,
            motion_resource,
            resolve_uniform,
            resolve_layout,
            resolve_pipeline,
            history: None,
        }
    }

    pub fn motion_shader() -> ShaderModuleDescriptor<'static> {
        include_wgsl!("../../assets/shaders/motion.wgsl")
    }

    pub fn resolve_shader() -> ShaderModuleDescriptor<'static> {
        include_wgsl!("../../assets/shaders/temporal.wgsl")
    }

    pub fn motion_layout(render_device: &RenderDevice) -> ShaderResourceLayout {
        ShaderResourceLayout::builder()
            .with_label("Motion view")
            .with_buffer(&BufferResourceDescriptor {
                visibility:  ShaderStages::VERTEX,
                buffer_type: BufferBindingType::Uniform,
            })
            .build(render_device)
    }

    pub fn resolve_layout(render_device: &RenderDevice) -> ShaderResourceLayout {
        ShaderResourceLayout::builder()
            .with_label("Temporal resolve")
            .with_buffer(&BufferResourceDescriptor {
                visibility:  ShaderStages::COMPUTE,
                buffer_type: BufferBindingType::Uniform,
            })
            .with_texture(&loaded(SCENE_FORMAT, TextureSampleType::Float { filterable: false }))
            .with_texture(&loaded(TextureFormat::Depth32Float, TextureSampleType::Depth))
            .with_texture(&loaded(VELOCITY_FORMAT, TextureSampleType::Float { filterable: false }))
            .with_texture(&TextureResourceDescriptor {
                usage:                TextureResourceUsage::TEXTURE | TextureResourceUsage::SAMPLER,
                sample_type:          Some(TextureSampleType::Float { filterable: true }),
                sampler_binding_type: Some(SamplerBindingType::Filtering),
                dimension:            TextureDimension::D2,
                view_dimension:       TextureViewDimension::D2,
                format:               SCENE_FORMAT,
            })
            .with_texture(&TextureResourceDescriptor {
                usage:                TextureResourceUsage::STORAGE,
                sample_type:          None,
                sampler_binding_type: None,
                dimension:            TextureDimension::D2,
                view_dimension:       TextureViewDimension::D2,
                format:               SCENE_FORMAT,
            })
            .build(render_device)
    }

    pub fn motion_resource(&self) -> &ShaderResource {
        &self.motion_resource
    }

    pub fn motion_pipeline(
        &self,
        render_device: &RenderDevice,
        vertex_layout: VertexBufferLayout<'static>,
        front_face: FrontFace,
        cull_mode: Option<Face>,
        topology: PrimitiveTopology,
    ) -> Pipeline {
        Pipeline::new_render(render_device, &RenderPipelineDescriptor {
            shader:              Temporal::motion_shader(),
            bindings:            &[&self.motion_layout],
            label:               "Motion",
            vertex_layout:       Some(vertex_layout),
            surface_formats:     &[VELOCITY_FORMAT],
            blend_state:         BlendState::REPLACE,
            depth_write_enabled: false,
            depth_compare:       CompareFunction::LessEqual,
            front_face,
            cull_mode,
            topology,
        })
    }

    pub fn write(&self, render_device: &RenderDevice, registry: &RenderRegistry, view: &MainView) {
        if let Some(buffer) = registry.get_buffer(self.motion_view)
            && let Err(e) = buffer.fill_exact(render_device, 0, std::slice::from_ref(&MotionView::new(view)))
        {
            log::error!("Cannot update motion view: {e}");
        }
    }

    pub fn forget(&mut self) {
        if let Some(history) = self.history.as_mut() {
            history.valid = false;
        }
    }

    pub fn resolve(&mut self, render_device: &RenderDevice, registry: &RenderRegistry, ctx: &mut DrawContext, view: &MainView) {
        let size = render_device.size();
        if self.history.as_ref().is_none_or(|history| history.size != size) {
            self.history = Some(History::new(render_device, size));
        }
        let Some(history) = self.history.as_mut() else {
            return;
        };
        let Some(uniform) = registry.get_buffer(self.resolve_uniform) else {
            log::error!("Temporal resolve buffer not found in registry");
            return;
        };
        if let Err(e) = uniform.fill_exact(render_device, 0, std::slice::from_ref(&ResolveUniform::new(view, history.valid))) {
            log::error!("Cannot update temporal resolve: {e}");
            return;
        }

        let read = history.current;
        let write = 1 - read;
        let resource = ShaderResource::builder()
            .with_buffer(uniform)
            .with_texture(render_device.scene_texture(), TextureResourceUsage::TEXTURE)
            .with_texture(render_device.depth_texture(), TextureResourceUsage::TEXTURE)
            .with_texture(render_device.velocity_texture(), TextureResourceUsage::TEXTURE)
            .with_texture(&history.textures[read], TextureResourceUsage::TEXTURE | TextureResourceUsage::SAMPLER)
            .with_texture(&history.textures[write], TextureResourceUsage::STORAGE)
            .build(render_device, &self.resolve_layout);

        ctx.compute_pass().compute::<Mat4>(ComputeDescriptor {
            instance_data:    None,
            pipeline:         &self.resolve_pipeline,
            shader_resources: &[&resource],
            size,
        });
        ctx.copy_texture(&history.textures[write], render_device.scene_texture());

        history.current = write;
        history.valid = true;
    }
}

fn loaded(format: TextureFormat, sample_type: TextureSampleType) -> TextureResourceDescriptor {
    TextureResourceDescriptor {
        usage:                TextureResourceUsage::TEXTURE,
        sample_type:          Some(sample_type),
        sampler_binding_type: None,
        dimension:            TextureDimension::D2,
        view_dimension:       TextureViewDimension::D2,
        format,
    }
}

#[cfg(feature = "app")]
mod module {
    use flecs_ecs::prelude::*;
    use pretty_type_name::pretty_type_name;

    use crate::{
        Render, RenderPostProcess, Setup,
        app::RenderSlot,
        math::{GlobalTransform, TransformModule},
        mesh::MeshHandle,
        render::{
            Drawable, RenderSurface,
            camera::CameraModule,
            material::Material,
            registry::RenderRegistryModule,
        },
    };

    use super::*;

    #[derive(Component)]
    pub struct TemporalModule;

    impl Module for TemporalModule {
        fn module(world: &World) {
            world.import::<TransformModule>();
            world.import::<RenderRegistryModule>();
            world.import::<CameraModule>();

            world.component::<PreviousTransform>();
            world.component::<Temporal>().add_trait::<flecs::Singleton>();

            let w = world.clone();
            world.system_named::<(
                &mut RenderRegistry,
                &RenderSlot,
            )>("Create temporal antialiasing")
                .kind(Setup)
                .each(move |(registry, slot)| {
                    w.set(Temporal::new(slot.device(), registry));
                });

            world.system_named::<(
                &RenderSlot,
                &RenderRegistry,
                &Temporal,
                &MainView,
            )>("Upload motion view")
                .kind(Render)
                .each(|(slot, registry, temporal, view)| {
                    temporal.write(slot.device(), registry, view);
                });

            world.system_named::<(
                &mut RenderSlot,
                &RenderRegistry,
                &mut Temporal,
                &MainView,
                &Antialiasing,
            )>("Resolve temporal antialiasing")
                .kind(RenderPostProcess)
                .each(|(slot, registry, temporal, view, antialiasing)| {
                    if !antialiasing.enabled {
                        temporal.forget();
                        return;
                    }
                    let (device, _, ctx) = slot.parts_mut();
                    temporal.resolve(device, registry, ctx, view);
                });

            world.system_named::<(&GlobalTransform, &mut PreviousTransform)>("Remember transforms")
                .kind(RenderPostProcess)
                .each(|(transform, previous)| {
                    previous.matrix = transform.matrix();
                });

            world.system_named::<&GlobalTransform>("Start remembering transforms")
                .kind(RenderPostProcess)
                .without(PreviousTransform::id())
                .each_entity(|entity, transform| {
                    entity.set(PreviousTransform { matrix: transform.matrix() });
                });
        }
    }

    pub fn write_motion<M, V>(world: &World)
    where
        M: Material + 'static,
        V: Send + Sync + 'static,
    {
        world.import::<TemporalModule>();

        let mut drawables = world.query::<(&MeshHandle<V>, &M, &GlobalTransform, Option<&PreviousTransform>)>().build();
        let name = format!("Write {} motion", pretty_type_name::<M>());
        let mut pipeline = None;

        world.system_named::<(
            &mut RenderSlot,
            &RenderRegistry,
            &Temporal,
            &Antialiasing,
        )>(&name)
            .kind(Render)
            .each(move |(slot, registry, temporal, antialiasing)| {
                if !antialiasing.enabled || !drawables.is_true() {
                    return;
                }
                let Some(layout) = M::vertex_layout() else {
                    return;
                };
                let (device, _, ctx) = slot.parts_mut();
                let pipeline = pipeline.get_or_insert_with(|| {
                    temporal.motion_pipeline(device, layout, M::front_face(), M::cull_mode(), M::topology())
                });

                let targets: &[&dyn RenderSurface] = &[device.velocity_texture()];
                let mut pass = ctx.render_pass(targets, device.depth_texture(), Operations {
                    load:  LoadOp::Load,
                    store: StoreOp::Store,
                });
                pass.set_pipeline(pipeline);
                pass.set_shader_resource(0, temporal.motion_resource());

                drawables.each(|(mesh, _, transform, previous)| {
                    let Some(vertices) = registry.get_buffer(mesh.vertex_buffer()) else {
                        return;
                    };
                    let Some(indices) = mesh.index_buffer().and_then(|handle| registry.get_buffer(handle)) else {
                        return;
                    };
                    pass.set_push_constants(&MotionInstance {
                        transform: transform.matrix(),
                        previous:  previous.map_or(transform.matrix(), |previous| previous.matrix),
                    });
                    pass.draw_indexed_buffers(vertices, indices, 0..mesh.count());
                });
            });
    }
}
