use bytemuck::{Pod, Zeroable};
use flecs_ecs::macros::Component;
use glam::{Mat4, Vec3};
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

#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct MainView {
    pub position: Vec3,
    pub view_proj: Mat4,
    pub exposure: f32,
}

impl MainView {
    pub fn new(camera: &Camera, projection: &PerspectiveCamera, transform: &GlobalTransform) -> MainView {
        MainView {
            position:  transform.translation(),
            view_proj: build_perspective_uniform(camera, projection, transform).view_proj,
            exposure:  projection.exposure,
        }
    }
}

impl Default for MainView {
    fn default() -> Self {
        MainView {
            position:  Vec3::ZERO,
            view_proj: Mat4::IDENTITY,
            exposure:  1.0,
        }
    }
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

            let views = world.query::<(&Camera, &PerspectiveCamera, &GlobalTransform)>().build();
            world.system_named::<&mut MainView>("Pick main view")
                .kind(RenderShadows)
                .each(move |main| {
                    let mut first = None;
                    views.each(|(camera, projection, transform)| {
                        first.get_or_insert_with(|| MainView::new(camera, projection, transform));
                    });
                    *main = first.unwrap_or_default();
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
            )>("Upload camera buffers")
                .kind(Render)
                .each(move |(slot, registry)| {
                    let device = slot.device();
                    orthographic.each(|(camera, projection, transform, buffer)| {
                        write(device, registry, buffer, &build_orthographic_uniform(camera, projection, transform));
                    });
                    perspective.each(|(camera, projection, transform, buffer)| {
                        write(device, registry, buffer, &build_perspective_uniform(camera, projection, transform));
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
