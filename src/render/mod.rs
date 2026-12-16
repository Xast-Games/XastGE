use std::sync::Arc;

use bytemuck::Pod;
use flecs_ecs::macros::Component;
use glam::{IVec2, UVec2};
use glfw::Window;
use parking_lot::Mutex;
use wgpu_profiler::GpuProfiler;

use crate::{error::GameError, render::{buffer::{BufferHandle, BufferStorage}, draw_context::DrawContext, error::RenderError, pipeline::{Pipeline}, shader_resource::{ShaderResource}, texture::{Texture, TextureDescriptor}}};

pub mod error;
pub mod buffer;
pub mod texture;
pub mod pipeline;
pub mod registry;
pub mod material;
pub mod pass;
pub mod draw_context;
pub mod readback;
pub mod shader;
pub mod shader_resource;
pub use crate::mesh;
pub mod atmosphere;
pub mod camera;
pub mod lighting;
pub mod model;
pub mod refraction;
pub mod temporal;
pub mod tonemap;

pub mod types {
    pub use wgpu::{
        BufferUsages,
        ShaderStages,
        BufferBindingType,
        AddressMode,
        FilterMode,
        MipmapFilterMode,
        TextureDimension,
        TextureViewDimension,
        TextureUsages,
        TextureFormat,
        TextureSampleType,
        Extent3d,
        ShaderSource,
        TextureView,
        SamplerBindingType,
        ShaderModuleDescriptor,
        VertexBufferLayout,
        Operations,
        LoadOp,
        StoreOp,
        Color as GpuColor,
        BlendState,
        CompareFunction,
        FrontFace,
        Face,
        PrimitiveTopology,
    };
}

pub use wgpu::include_wgsl;

use types::*;

#[cfg(feature = "app")]
#[derive(Component)]
pub struct RenderModule;

#[cfg(feature = "app")]
impl flecs_ecs::addons::Module for RenderModule {
    fn module(world: &flecs_ecs::core::World) {
        world.import::<crate::math::TransformModule>();
        world.import::<registry::RenderRegistryModule>();
        world.import::<camera::CameraModule>();
        world.import::<lighting::LightingModule>();
        world.import::<atmosphere::AtmosphereModule>();
        world.import::<temporal::TemporalModule>();
        world.import::<refraction::RefractionModule>();
        world.import::<tonemap::TonemapModule>();
    }
}

pub const SCENE_FORMAT: TextureFormat = TextureFormat::Rgba16Float;
pub const VELOCITY_FORMAT: TextureFormat = TextureFormat::Rgba16Float;

pub struct RenderDevice {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    size: UVec2,
    depth_texture: Option<Texture>,
    scene_texture: Option<Texture>,
    velocity_texture: Option<Texture>,
    profiler: Option<Arc<Mutex<GpuProfiler>>>,
}

impl RenderDevice {
    pub async fn new(window: &Window) -> Result<RenderDevice, GameError> {
        let size = IVec2::from(window.get_framebuffer_size()).as_uvec2();

        let instance_descriptor = wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN, 
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        };
        let instance = wgpu::Instance::new(instance_descriptor);
        
        let surface = unsafe {
            let target = wgpu::SurfaceTargetUnsafe::from_display_and_window(window, window)
                .map_err(|e| RenderError::HandleError(e.to_string()))?;
            instance.create_surface_unsafe(target)
                .map_err(RenderError::from)?
        };

        let adapter_descriptor = wgpu::RequestAdapterOptionsBase {
            power_preference: wgpu::PowerPreference::default(),
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        };
        
        let adapter = instance.request_adapter(&adapter_descriptor).await
            .map_err(RenderError::from)?;

        let timers = if cfg!(feature = "profile") {
            adapter.features() & GPU_TIMERS
        } else {
            wgpu::Features::empty()
        };
        let device_descriptor = wgpu::DeviceDescriptor {
            required_features: wgpu::Features::IMMEDIATES | timers,
            required_limits: wgpu::Limits {
                max_immediate_size: 128,
                max_bind_groups: adapter.limits().max_bind_groups,
                ..Default::default()
            },
            label: Some("Logical device"),
            ..Default::default()
        };

        let (device, queue) = adapter.request_device(&device_descriptor).await
            .map_err(RenderError::from)?;

        let surface_capabilities = surface.get_capabilities(&adapter);
        let surface_format = surface_capabilities.formats
            .iter()
            .copied()
            .find(|f | f.is_srgb())
            .unwrap_or(surface_capabilities.formats[0]);
        log::info!("Present modes {:?}", surface_capabilities.present_modes);

        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: surface_format,
            color_space: wgpu::SurfaceColorSpace::Auto,
            width: size.x,
            height: size.y,
            present_mode: wgpu::PresentMode::AutoVsync,
            alpha_mode: surface_capabilities.alpha_modes[0],
            view_formats: vec![],
            desired_maximum_frame_latency: 2
        };
        surface.configure(&device, &config);

        let profiler = gpu_profiler(&device, &queue).map(|profiler| Arc::new(Mutex::new(profiler)));

        let mut render_device = RenderDevice { 
            surface, 
            device, 
            queue, 
            config, 
            size,
            depth_texture: None,
            scene_texture: None,
            velocity_texture: None,
            profiler,
        };

        render_device.depth_texture = Some(Texture::new(
            &render_device, 
            TextureDescriptor {
                width: render_device.config.width,
                height: render_device.config.height,
                filter: wgpu::FilterMode::Linear,
                dimension: wgpu::TextureDimension::D2,
                view_dimension: wgpu::TextureViewDimension::D2,
                format: wgpu::TextureFormat::Depth32Float,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                depth: None,
                mip_level_count: 1,
                label: "Depth Data".to_string(),
                ..Default::default()
            },
        ));
        render_device.scene_texture = Some(Texture::new(&render_device, scene_descriptor(render_device.size)));
        render_device.velocity_texture = Some(Texture::new(&render_device, velocity_descriptor(render_device.size)));

        Ok(render_device)
    }

     /// Retrieves the current canvas for drawing.
    pub fn canvas(&self) -> Result<Canvas, RenderError> {
        let texture = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(texture) | wgpu::CurrentSurfaceTexture::Suboptimal(texture) => texture,
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => return Err(RenderError::Unavailable),
            wgpu::CurrentSurfaceTexture::Outdated => return Err(RenderError::Outdated),
            wgpu::CurrentSurfaceTexture::Lost => return Err(RenderError::Lost),
            wgpu::CurrentSurfaceTexture::Validation => return Err(RenderError::Validation),
        };
        let view = texture.texture.create_view(&wgpu::TextureViewDescriptor::default());

        Ok(Canvas { texture, view })
    }

    /// Creates a new drawing context for issuing draw commands.
    pub fn draw_ctx(&self) -> DrawContext {
        DrawContext {
            encoder:  self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default()),
            profiler: self.profiler.clone(),
        }
    }

    /// Resizes the render_device to the current window size.
    pub fn resize(&mut self) {
        self.resize_with(self.size);
    }

    /// Resizes the render_device to a specified size.
    pub fn resize_with(&mut self, new_size: UVec2) {
        if new_size.x == 0 || new_size.y == 0 { return }

        self.size = new_size;
        self.config.width = new_size.x;
        self.config.height = new_size.y;
        self.surface.configure(&self.device, &self.config);

        if let Some(depth_texture) = &self.depth_texture {
            let mut depth_descr = depth_texture.descriptor().clone();
            depth_descr.width = self.config.width;
            depth_descr.height = self.config.height;
            self.depth_texture = Some(Texture::new(self, depth_descr));
        }
        self.scene_texture = Some(Texture::new(self, scene_descriptor(new_size)));
        self.velocity_texture = Some(Texture::new(self, velocity_descriptor(new_size)));
    }

    /// Retrieves the current size of the render_device.
    pub fn size(&self) -> UVec2 {
        self.size
    }

    /// Retrieves the depth texture used for depth testing.
    pub fn depth_texture(&self) -> &Texture {
        self.depth_texture.as_ref().unwrap()
    }

    pub fn scene_texture(&self) -> &Texture {
        self.scene_texture.as_ref().unwrap()
    }

    pub fn velocity_texture(&self) -> &Texture {
        self.velocity_texture.as_ref().unwrap()
    }

    /// Retrieve current surface format
    pub fn surface_format(&self) -> TextureFormat {
        self.config.format
    }
}

const GPU_TIMERS: wgpu::Features = wgpu::Features::TIMESTAMP_QUERY
    .union(wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS);

#[cfg(feature = "profile")]
fn gpu_profiler(device: &wgpu::Device, queue: &wgpu::Queue) -> Option<GpuProfiler> {
    if !device.features().contains(GPU_TIMERS) {
        log::warn!("The GPU has no timestamp queries, Tracy gets no GPU zones");
        return None;
    }
    GpuProfiler::new_with_tracy_client(Default::default(), wgpu::Backend::Vulkan, device, queue)
        .inspect_err(|e| log::warn!("Tracy gets no GPU zones: {e}"))
        .ok()
}

#[cfg(not(feature = "profile"))]
fn gpu_profiler(_device: &wgpu::Device, _queue: &wgpu::Queue) -> Option<GpuProfiler> {
    None
}

fn scene_descriptor(size: UVec2) -> TextureDescriptor {
    TextureDescriptor {
        width:  size.x,
        height: size.y,
        format: SCENE_FORMAT,
        usage:  TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC | TextureUsages::COPY_DST,
        label:  "Scene".to_owned(),
        ..Default::default()
    }
}

fn velocity_descriptor(size: UVec2) -> TextureDescriptor {
    TextureDescriptor {
        width:  size.x,
        height: size.y,
        format: VELOCITY_FORMAT,
        filter: FilterMode::Nearest,
        usage:  TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
        label:  "Velocity".to_owned(),
        ..Default::default()
    }
}

/// Trait for surface, which are meant to be rendered to. E.g. Canvas 
/// or texture with RENDER_ATTACHMENT usage
pub trait RenderSurface {
    /// Get rendering view of the surface
    fn view(&self) -> &types::TextureView;
}

/// Represents the canvas used for rendering.
#[derive(Debug, Component)]
pub struct Canvas {
    texture: wgpu::SurfaceTexture,
    view: wgpu::TextureView,
}

impl RenderSurface for Canvas {
    fn view(&self) -> &wgpu::TextureView {
        &self.view
    }
}

/// Trait for drawable objects.
pub trait Drawable {
    /// Retrieves the ID of the vertex buffer used by the drawable.
    fn vertex_buffer(&self) -> BufferHandle;

    fn index_buffer(&self) -> Option<BufferHandle>;

    fn indices(&self) -> u32;
}

/// Trait used to convert Rust data structures to GPU-friendly ones.
pub trait InstanceData {
    /// GPU-friendly equivalent type.
    type UniformData: Pod;

    /// Get uniform GPU data from current instance.
    fn uniform_data(&self) -> Self::UniformData;
}

impl<I: Pod> InstanceData for I {
    type UniformData = I;

    fn uniform_data(&self) -> Self::UniformData {
        *self
    }
}
