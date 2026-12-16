use std::sync::{
    Arc,
    atomic::{AtomicU8, Ordering},
};

use super::{RenderDevice, buffer::BufferStorage, draw_context::DrawContext, texture::Texture};

const COPIED: u8 = 0;
const MAPPING: u8 = 1;
const MAPPED: u8 = 2;
const FAILED: u8 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Rows {
    count: u32,
    padded: u32,
    packed: u32,
}

pub struct Readback {
    buffer: wgpu::Buffer,
    rows: Rows,
    state: Arc<AtomicU8>,
    bytes: Option<Vec<u8>>,
}

impl Readback {
    pub fn texture(render_device: &RenderDevice, ctx: &mut DrawContext, texture: &Texture, bytes_per_texel: u32) -> Readback {
        let descriptor = texture.descriptor();
        let packed = descriptor.width * bytes_per_texel;
        let rows = Rows {
            count:  descriptor.height,
            padded: packed.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT),
            packed,
        };
        let buffer = Readback::staging(render_device, rows.padded as u64 * rows.count as u64);
        ctx.encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture:   texture.texture(),
                mip_level: 0,
                origin:    wgpu::Origin3d::ZERO,
                aspect:    wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset:         0,
                    bytes_per_row:  Some(rows.padded),
                    rows_per_image: Some(rows.count),
                },
            },
            wgpu::Extent3d {
                width:                 descriptor.width,
                height:                descriptor.height,
                depth_or_array_layers: 1,
            },
        );
        Readback::new(buffer, rows)
    }

    pub fn buffer(render_device: &RenderDevice, ctx: &mut DrawContext, source: &BufferStorage) -> Readback {
        let size = source.inner().size();
        let buffer = Readback::staging(render_device, size);
        ctx.encoder.copy_buffer_to_buffer(source.inner(), 0, &buffer, 0, size);
        let rows = Rows {
            count:  1,
            padded: size as u32,
            packed: size as u32,
        };
        Readback::new(buffer, rows)
    }

    pub fn poll(&mut self, render_device: &RenderDevice) -> Option<Result<&[u8], String>> {
        if self.bytes.is_none() {
            match self.state.load(Ordering::Acquire) {
                COPIED => {
                    self.state.store(MAPPING, Ordering::Release);
                    let state = self.state.clone();
                    self.buffer.map_async(wgpu::MapMode::Read, .., move |result| {
                        state.store(if result.is_ok() { MAPPED } else { FAILED }, Ordering::Release);
                    });
                    let _ = render_device.device.poll(wgpu::PollType::Poll);
                    return None;
                }
                MAPPING => {
                    let _ = render_device.device.poll(wgpu::PollType::Poll);
                    return None;
                }
                MAPPED => {
                    let bytes = self.read();
                    self.buffer.unmap();
                    match bytes {
                        Ok(bytes) => self.bytes = Some(bytes),
                        Err(e) => return Some(Err(format!("GPU readback failed: {e}"))),
                    }
                }
                _ => return Some(Err("GPU readback failed".to_owned())),
            }
        }
        self.bytes.as_deref().map(Ok)
    }

    fn read(&self) -> Result<Vec<u8>, wgpu::MapRangeError> {
        let view = self.buffer.get_mapped_range(..)?;
        let mut bytes = Vec::with_capacity((self.rows.packed * self.rows.count) as usize);
        for row in view.chunks(self.rows.padded as usize).take(self.rows.count as usize) {
            bytes.extend_from_slice(&row[..self.rows.packed as usize]);
        }
        Ok(bytes)
    }

    fn new(buffer: wgpu::Buffer, rows: Rows) -> Readback {
        Readback {
            buffer,
            rows,
            state: Arc::new(AtomicU8::new(COPIED)),
            bytes: None,
        }
    }

    fn staging(render_device: &RenderDevice, size: u64) -> wgpu::Buffer {
        render_device.device.create_buffer(&wgpu::BufferDescriptor {
            label:              Some("Readback"),
            size,
            usage:              wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }
}
