use bytemuck::{Pod, Zeroable};
use flecs_ecs::macros::Component;
use glam::{Mat4, UVec2, Vec2, Vec3};
use crate::{
    render::{
        RenderDevice, 
        buffer::{BufferHandle, BufferResourceDescriptor}, 
        registry::RenderRegistry, 
        shader_resource::{ShaderResource, ShaderResourceLayout},
        types::*,
    },
    math::GlobalTransform,
};

#[cfg(feature = "app")]
pub use module::CameraModule;

#[derive(Component)]
pub struct CameraBuffer {
    handle: BufferHandle,
    resource: ShaderResource,
}

impl CameraBuffer {
    pub fn new(
        render_device: &RenderDevice, 
        registry: &mut RenderRegistry,
    ) -> CameraBuffer {
        let handle = registry.new_buffer::<CameraUniform>(
            render_device, 
            1, 
            BufferUsages::UNIFORM,
        );
        let buffer = registry.get_buffer(handle)
            .unwrap();
        let resource = ShaderResource::builder()
            .with_buffer(&buffer)
            .build(render_device, &CameraBuffer::layout(render_device));

        CameraBuffer {
            handle,
            resource,
        }
    }

    pub fn handle(&self) -> BufferHandle {
        self.handle
    }
    
    pub fn layout(render_device: &RenderDevice) -> ShaderResourceLayout {
        ShaderResourceLayout::builder()
            .with_label("Camera Buffer")
            .with_buffer(&BufferResourceDescriptor {
                visibility: ShaderStages::VERTEX_FRAGMENT,
                buffer_type: BufferBindingType::Uniform,
            })
            .build(render_device)
    }
    
    pub fn resource(&self) -> &ShaderResource {
        &self.resource
    }
}

#[derive(Clone, Debug, Component)]
pub struct Camera {
    pub near: f32,
    pub far: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            near: 0.1,
            far: 1000.0,
        }
    }
}

impl Camera {
    pub fn view_matrix(transform: &GlobalTransform) -> Mat4 {
        let (_, rotation, translation) = transform.matrix().to_scale_rotation_translation();
        Mat4::from_quat(rotation.conjugate())
            * Mat4::from_translation(-translation)
    }
}

#[derive(Clone, Debug, Component)]
pub struct PerspectiveCamera {
    pub fovy: f32,
    pub aspect: f32,
    pub exposure: f32,
}

impl Default for PerspectiveCamera {
    fn default() -> Self {
        Self {
            fovy: 45.0f32.to_radians(),
            aspect: 16.0 / 9.0,
            exposure: 1.0,
        }
    }
}

impl PerspectiveCamera {
    pub fn new(fovy_deg: f32, aspect: f32) -> Self {
        Self {
            fovy: fovy_deg.to_radians(),
            aspect,
            ..Default::default()
        }
    }

    pub fn from_aspect(aspect: f32) -> Self {
        Self {
            aspect,
            ..Default::default()
        }
    }

    pub fn projection_matrix(&self, near: f32, far: f32) -> Mat4 {
        glam::camera::rh::proj::directx::perspective(
            self.fovy, 
            self.aspect, 
            near, 
            far,
        )
    }

    pub fn set_aspect(&mut self, aspect: f32) {
        self.aspect = aspect;
    }
}

#[derive(Clone, Debug, Component)]
pub struct OrthographicCamera {
    pub left: f32,
    pub right: f32,
    pub bottom: f32,
    pub top: f32,
}

impl OrthographicCamera {
    pub fn new(
        left: f32,
        right: f32,
        bottom: f32,
        top: f32,
    ) -> Self {
        Self {
            left,
            right,
            bottom,
            top,
        }
    }

    /// Create camera in pixel-perfect screen space (0..width, height..0)
    pub fn from_viewport(width: f32, height: f32) -> Self {
        Self {
            left: 0.0,
            right: width,
            bottom: 0.0,
            top: height,
        }
    }

    /// Create camera centered around origin with given size
    pub fn from_size(width: f32, height: f32) -> Self {
        let half_w = width * 0.5;
        let half_h = height * 0.5;

        Self {
            left: -half_w,
            right: half_w,
            bottom: -half_h,
            top: half_h,
        }
    }

    pub fn resize(&mut self, width: f32, height: f32) {
        *self = OrthographicCamera::from_size(width, height);
    }

    pub fn resize_viewport(&mut self, width: f32, height: f32) {
        *self = OrthographicCamera::from_viewport(width, height);
    }

    pub fn projection_matrix(&self, near: f32, far: f32) -> Mat4 {
        glam::camera::rh::proj::directx::orthographic(
            self.left,
            self.right,
            self.bottom,
            self.top,
            near,
            far,
        )
    }
}

pub fn build_perspective_uniform(
    camera: &Camera,
    projection: &PerspectiveCamera,
    transform: &GlobalTransform,
) -> CameraUniform {
    let view = Camera::view_matrix(transform);
    let proj = projection.projection_matrix(camera.near, camera.far);
    let view_proj = proj * view;

    CameraUniform {
        position: transform.translation(),
        view_proj,
        _padding: 0,
    }
}

pub fn build_orthographic_uniform(
    camera: &Camera,
    projection: &OrthographicCamera,
    transform: &GlobalTransform,
) -> CameraUniform {
    let view = Camera::view_matrix(transform);
    let proj = projection.projection_matrix(camera.near, camera.far);
    let view_proj = proj * view;

    CameraUniform {
        position: transform.translation(),
        view_proj,
        _padding: 0,
    }
}

pub const JITTER_FRAMES: u32 = 8;
pub const GOLDEN_ANGLE: f32 = 2.399_963;

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Antialiasing {
    pub enabled: bool,
}

impl Default for Antialiasing {
    fn default() -> Self {
        Antialiasing { enabled: true }
    }
}

#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct MainView {
    pub position: Vec3,
    pub view_proj: Mat4,
    pub exposure: f32,
    pub previous_view_proj: Mat4,
    pub jitter: Vec2,
    pub frame: u32,
}

impl MainView {
    pub fn new(camera: &Camera, projection: &PerspectiveCamera, transform: &GlobalTransform) -> MainView {
        let view_proj = build_perspective_uniform(camera, projection, transform).view_proj;
        MainView {
            position:           transform.translation(),
            view_proj,
            exposure:           projection.exposure,
            previous_view_proj: view_proj,
            jitter:             Vec2::ZERO,
            frame:              0,
        }
    }

    pub fn after(self, previous: &MainView, size: UVec2, antialiasing: &Antialiasing) -> MainView {
        if !antialiasing.enabled {
            return MainView {
                previous_view_proj: previous.view_proj,
                jitter:             Vec2::ZERO,
                frame:              previous.frame,
                ..self
            };
        }
        let frame = previous.frame.wrapping_add(1);
        MainView {
            previous_view_proj: previous.view_proj,
            jitter:             jitter(frame, size),
            frame,
            ..self
        }
    }

    pub fn jittered(&self) -> Mat4 {
        jitter_matrix(self.jitter) * self.view_proj
    }

    pub fn noise_rotation(&self) -> f32 {
        (self.frame % JITTER_FRAMES) as f32 * GOLDEN_ANGLE
    }
}

impl Default for MainView {
    fn default() -> Self {
        MainView {
            position:           Vec3::ZERO,
            view_proj:          Mat4::IDENTITY,
            exposure:           1.0,
            previous_view_proj: Mat4::IDENTITY,
            jitter:             Vec2::ZERO,
            frame:              0,
        }
    }
}

pub fn jitter(frame: u32, size: UVec2) -> Vec2 {
    let index = frame % JITTER_FRAMES + 1;
    let offset = Vec2::new(halton(index, 2), halton(index, 3)) - 0.5;
    offset * 2.0 / size.max(UVec2::ONE).as_vec2()
}

pub fn jitter_matrix(jitter: Vec2) -> Mat4 {
    Mat4::from_translation(jitter.extend(0.0))
}

fn halton(index: u32, base: u32) -> f32 {
    let mut index = index;
    let mut fraction = 1.0;
    let mut result = 0.0;
    while index > 0 {
        fraction /= base as f32;
        result += fraction * (index % base) as f32;
        index /= base;
    }
    result
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Zeroable, Pod)]
pub struct CameraUniform {
    pub position: Vec3,
    pub _padding: u32,
    pub view_proj: Mat4,
}

impl Default for CameraUniform {
    fn default() -> Self {
        Self {
            position: Vec3::ZERO,
            view_proj: Mat4::IDENTITY,
            _padding: 0,
        }
    }
}

#[cfg(feature = "app")]
mod module {
    use flecs_ecs::prelude::*;

    use crate::{
        Render, RenderShadows, Update,
        app::{RenderSlot, window::WindowSize},
        math::{GlobalTransform, TransformModule},
        render::registry::{RenderRegistry, RenderRegistryModule},
    };

    use super::*;

    #[derive(Component)]
    pub struct CameraModule;

    impl Module for CameraModule {
        fn module(world: &World) {
            world.import::<TransformModule>();
            world.import::<RenderRegistryModule>();

            world.component::<MainView>().add_trait::<flecs::Singleton>();
            world.set(MainView::default());

            world.component::<Antialiasing>().add_trait::<flecs::Singleton>();
            world.set(Antialiasing::default());

            let views = world.query::<(&Camera, &PerspectiveCamera, &GlobalTransform)>().build();
            world.system_named::<(&RenderSlot, &Antialiasing, &mut MainView)>("Pick main view")
                .kind(RenderShadows)
                .each(move |(slot, antialiasing, main)| {
                    let mut first = None;
                    views.each(|(camera, projection, transform)| {
                        first.get_or_insert_with(|| MainView::new(camera, projection, transform));
                    });
                    *main = first.unwrap_or_default().after(main, slot.device().size(), antialiasing);
                });

            let orthographic = world.query::<&mut OrthographicCamera>()
                .with(Camera::id())
                .build();
            let perspective = world.query::<&mut PerspectiveCamera>()
                .with(Camera::id())
                .build();

            world.system_named::<&WindowSize>("Fit cameras to window")
                .kind(Update)
                .each(move |size| {
                    if !size.is_changed() {
                        return;
                    }
                    orthographic.each(|camera| camera.resize_viewport(size.width(), size.height()));
                    perspective.each(|camera| camera.set_aspect(size.width() / size.height()));
                });

            let orthographic = world.query::<(&Camera, &OrthographicCamera, &GlobalTransform, &CameraBuffer)>().build();
            let perspective = world.query::<(&Camera, &PerspectiveCamera, &GlobalTransform, &CameraBuffer)>().build();

            world.system_named::<(
                &RenderSlot,
                &RenderRegistry,
                &MainView,
            )>("Upload camera buffers")
                .kind(Render)
                .each(move |(slot, registry, view)| {
                    let device = slot.device();
                    orthographic.each(|(camera, projection, transform, buffer)| {
                        write(device, registry, buffer, &build_orthographic_uniform(camera, projection, transform));
                    });
                    perspective.each(|(camera, projection, transform, buffer)| {
                        let mut uniform = build_perspective_uniform(camera, projection, transform);
                        uniform.view_proj = jitter_matrix(view.jitter) * uniform.view_proj;
                        write(device, registry, buffer, &uniform);
                    });
                });
        }
    }

    fn write(device: &RenderDevice, registry: &RenderRegistry, buffer: &CameraBuffer, uniform: &CameraUniform) {
        match registry.get_buffer(buffer.handle()) {
            Some(storage) => {
                if let Err(e) = storage.fill_exact(device, 0, std::slice::from_ref(uniform)) {
                    log::error!("Cannot update camera buffer: {e}");
                }
            }
            None => log::error!("Camera buffer not found in registry"),
        }
    }
}
