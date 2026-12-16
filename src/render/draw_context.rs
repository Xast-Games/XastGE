use std::sync::Arc;

use flecs_ecs::macros::Component;
use parking_lot::Mutex;
use wgpu::Color;
use wgpu_profiler::GpuProfiler;

use super::*;
use super::pass::*;
use crate::profile;

/// Represents a drawing context used for issuing draw commands.
#[derive(Component)]
pub struct DrawContext {
    pub(super) encoder:  wgpu::CommandEncoder,
    pub(super) profiler: Option<Arc<Mutex<GpuProfiler>>>,
}

impl DrawContext {
    /// Begins a new render pass with the specified canvas and depth texture
    /// for initializing draw process.
    pub fn render_pass<'a>(
        &'a mut self,
        canvases: &'a [&'a dyn RenderSurface],
        depth_texture: &'a Texture,
        ops: Operations<Color>,
    ) -> RenderPass<'a> {
        self.begin(canvases, depth_texture, ops, wgpu::LoadOp::Load)
    }

    pub fn clear(&mut self, surface: &dyn RenderSurface, depth_texture: &Texture, color: Color) {
        let _ = self.begin(&[surface], depth_texture, Operations {
            load:  wgpu::LoadOp::Clear(color),
            store: wgpu::StoreOp::Store,
        }, wgpu::LoadOp::Clear(1.0));
    }

    pub fn clear_depth(&mut self, depth_texture: &Texture) {
        let _ = self.begin(&[], depth_texture, Operations {
            load:  wgpu::LoadOp::Load,
            store: wgpu::StoreOp::Store,
        }, wgpu::LoadOp::Clear(1.0));
    }

    /// Begins a new compute pass with the specified canvas and depth texture
    /// for initializing compute process.
    pub fn compute_pass(&mut self) -> ComputePass<'_> {
        let label = profile::system_name().unwrap_or_else(|| "Compute pass".to_owned());
        let query = self.profiler.as_ref().map(|profiler| profiler.lock().begin_pass_query(label.as_str(), &mut self.encoder));
        let mut pass = self.encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some(&label),
            timestamp_writes: query.as_ref().and_then(|query| query.compute_pass_timestamp_writes()),
        });
        if let (Some(profiler), Some(query)) = (&self.profiler, query) {
            profiler.lock().end_query(&mut pass, query);
        }

        ComputePass { pass }
    }

    /// Clear given buffer to zeros
    pub fn clear_buffer<T: Pod>(&mut self, buffer: &BufferStorage) {
        self.encoder.clear_buffer(buffer.inner(), 0, None);
    }

    /// Copy data from one buffer to another. Offsets and copy size are given in
    /// number of elements of `T`, not in bytes
    pub fn copy_buffer<T: Pod>(
        &mut self,
        from: &BufferStorage,
        from_offset: u64,
        to: &BufferStorage,
        to_offset: u64,
        copy_size: u64,
    ) {
        self.encoder.copy_buffer_to_buffer(
            from.inner(), 
            from_offset * size_of::<T>() as u64, 
            to.inner(), 
            to_offset * size_of::<T>() as u64, 
            copy_size * size_of::<T>() as u64,
        );
    }

    /// Copy data from one texture to another
    pub fn copy_texture(&mut self, from: &Texture, to: &Texture) {
        self.encoder.copy_texture_to_texture(
            wgpu::TexelCopyTextureInfo {
                texture: from.texture(),
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyTextureInfo {
                texture: to.texture(),
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::Extent3d {
                width: to.descriptor().width,
                height: to.descriptor().height,
                depth_or_array_layers: 1,
            }
        );
    }

    pub fn submit(&mut self, render_device: &RenderDevice) {
        let fresh = render_device.device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let mut encoder = std::mem::replace(&mut self.encoder, fresh);
        if let Some(profiler) = &self.profiler {
            profiler.lock().resolve_queries(&mut encoder);
        }
        let _zone = tracy_client::span!("Submit");
        render_device.queue.submit(std::iter::once(encoder.finish()));
    }

    /// Applies the drawing commands and presents the canvas.
    pub fn apply(mut self, canvas: Canvas, render_device: &RenderDevice) {
        self.submit(render_device);
        {
            let _zone = tracy_client::span!("Present");
            render_device.queue.present(canvas.texture);
        }
        if let Some(profiler) = &self.profiler {
            let mut profiler = profiler.lock();
            if let Err(e) = profiler.end_frame() {
                log::warn!("GPU profiler frame: {e}");
            }
            let _ = render_device.device.poll(wgpu::PollType::Poll);
            while profiler.process_finished_frame(render_device.queue.get_timestamp_period()).is_some() {}
        }
    }

    fn begin<'a>(
        &'a mut self,
        canvases: &'a [&'a dyn RenderSurface],
        depth_texture: &'a Texture,
        ops: Operations<Color>,
        depth_load: wgpu::LoadOp<f32>,
    ) -> RenderPass<'a> {
        let label = profile::system_name().unwrap_or_else(|| "Render pass".to_owned());
        let query = self.profiler.as_ref().map(|profiler| profiler.lock().begin_pass_query(label.as_str(), &mut self.encoder));
        let mut pass = self.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(&label),
            color_attachments: &canvases
                .iter()
                .map(|canvas| {
                    Some(wgpu::RenderPassColorAttachment {
                        view: canvas.view(),
                        resolve_target: None,
                        ops,
                        depth_slice: None,
                    })
                })
                .collect::<Vec<_>>(),
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth_texture.view(),
                depth_ops: Some(wgpu::Operations {
                    load: depth_load,
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            occlusion_query_set: None,
            timestamp_writes: query.as_ref().and_then(|query| query.render_pass_timestamp_writes()),
            multiview_mask: None,
        });
        if let (Some(profiler), Some(query)) = (&self.profiler, query) {
            profiler.lock().end_query(&mut pass, query);
        }

        RenderPass { pass }
    }
}