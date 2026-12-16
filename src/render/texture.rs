//! Texture module contains types and utilities for managing textures,
//! including texture creation, resource descriptors, and usage flags.

use bitflags::bitflags;
use glam::UVec2;
use image::{ImageBuffer, Pixel, Rgba, Rgba32FImage, RgbaImage, imageops::FilterType};
use slotmap::new_key_type;
use wgpu::TextureViewDimension;
use crate::render::registry::RenderRegistry;

use super::types::*;
use super::{RenderSurface, RenderDevice};

new_key_type! {
    pub struct TextureHandle;
}

impl TextureHandle {
    pub fn and_then_mut<F>(
        self,
        registry: &mut RenderRegistry,
        mut f: F,
    ) -> TextureHandle
    where
        F: FnMut(&mut Texture),
    {
        if let Some(tex) = registry.get_texture_mut(self) {
            f(tex);
        }

        self
    }

    pub fn and_then<F, R>(
        self,
        registry: &RenderRegistry,
        mut f: F,
    ) -> TextureHandle
    where
        F: FnMut(&Texture) -> R,
    {
        if let Some(tex) = registry.get_texture(self) {
            f(tex);
        }

        self
    }
}

/// Describes a texture, including its size, format, usage, and filtering mode.
#[derive(Debug, Clone)]
pub struct TextureDescriptor {
    /// Width of the texture in pixels.
    pub width: u32,
    /// Height of the texture in pixels.
    pub height: u32,
    /// Optional depth value (for 3D textures).
    pub depth: Option<u32>,
    /// Filtering mode used for sampling the texture.
    pub filter: FilterMode,
    /// Dimensionality of the texture (1D, 2D, or 3D).
    pub dimension: TextureDimension,
    /// Usage flags specifying how the texture will be used.
    pub usage: TextureUsages,
    /// Format of the texture
    pub format: TextureFormat,
    /// Number of mip levels for the texture.
    pub mip_level_count: u32,
    pub view_dimension: TextureViewDimension,
    pub address_mode_u: wgpu::AddressMode,
    pub address_mode_v: wgpu::AddressMode,
    pub mipmap_filter: wgpu::MipmapFilterMode,
    pub anisotropy: u16,
    /// A human-readable label for debugging purposes. Displayed, when
    /// error affiliated with the texture occures
    pub label: String,
}

impl Default for TextureDescriptor {
    fn default() -> Self {
        TextureDescriptor {
            width: 1,
            height: 1,
            depth: None,
            filter: wgpu::FilterMode::Linear,
            dimension: wgpu::TextureDimension::D2,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_dimension: TextureViewDimension::D2,
            format: Texture::DEFAULT_FORMAT,
            mip_level_count: 1,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            anisotropy: 1,
            label: "Unnamed Texture".to_string(),
        }
    }
}

bitflags! {
    /// Flags indicating how a texture resource will be used in shaders.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct TextureResourceUsage: u8 {
        /// The texture will be used as a sampled texture.
        const TEXTURE = 1;
        /// The texture will be used with a sampler.
        const SAMPLER = 1 << 1;
        /// The texture will be used as a storage texture.
        const STORAGE = 1 << 2;
    }
}

/// Describes a texture resource, defining how it will be accessed in a shader.
pub struct TextureResourceDescriptor {
    /// The intended usage of the texture resource.
    pub usage: TextureResourceUsage,
    /// The expected sample type when used as a sampled texture.
    pub sample_type: Option<TextureSampleType>,
    /// The type of sampler binding when used as a sampler.
    pub sampler_binding_type: Option<SamplerBindingType>,
    pub dimension: TextureDimension,
    pub view_dimension: TextureViewDimension,
    pub format: TextureFormat,
}

/// A structure representing a GPU texture, including its view and sampler.
#[derive(Debug)]
pub struct Texture {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    sampler: wgpu::Sampler,
    descriptor: TextureDescriptor,
}

impl RenderSurface for Texture {
    fn view(&self) -> &TextureView {
        if !self.descriptor.usage.contains(wgpu::TextureUsages::RENDER_ATTACHMENT) {
            panic!("Texture, used as render surface, must have RENDER_ATTACHMENT usage");
        }

        &self.view
    }
}

impl Texture {
    pub const DEFAULT_FORMAT: TextureFormat = TextureFormat::Rgba8UnormSrgb;

    /// Creates a new texture with the specified descriptor.
    pub fn new(
        render_device: &RenderDevice, 
        descriptor: TextureDescriptor,
    ) -> Texture {
        let size = wgpu::Extent3d {
            width: descriptor.width,
            height: descriptor.height,
            depth_or_array_layers: descriptor.depth.unwrap_or(1),
        };

        let texture = render_device.device.create_texture(&wgpu::TextureDescriptor {
            label: Some(format!("{} Texture", descriptor.label).as_str()),
            size,
            mip_level_count: descriptor.mip_level_count,
            sample_count: 1,
            dimension: descriptor.dimension,
            format: descriptor.format,
            usage: descriptor.usage,
            view_formats: &[],
        });

        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(descriptor.view_dimension),
            ..Default::default()
        });

        let sampler = render_device.device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some(format!("{} Texture Sampler", descriptor.label).as_str()),
            address_mode_u: descriptor.address_mode_u,
            address_mode_v: descriptor.address_mode_v,
            address_mode_w: descriptor.address_mode_u,
            mag_filter: descriptor.filter,
            min_filter: descriptor.filter,
            mipmap_filter: descriptor.mipmap_filter,
            lod_min_clamp: 0.0,
            lod_max_clamp: 100.0,
            anisotropy_clamp: descriptor.anisotropy.max(1),
            ..Default::default()
        });

        Texture { 
            texture, 
            view, 
            sampler,
            descriptor,
        }
    }

    pub fn fill<P: Pixel<Subpixel = u8>>(
        &self, 
        render_device: &RenderDevice,
        image: &ImageBuffer<P, Vec<P::Subpixel>>,
    ) {
        let bytes_per_pixel = std::mem::size_of::<P>();
        let bytes_per_row = bytes_per_pixel * image.width() as usize;

        render_device.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: self.texture(),
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            image.as_raw(),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bytes_per_row as u32),
                rows_per_image: Some(image.height()),
            },
            wgpu::Extent3d {
                width: image.width(),
                height: image.height(),
                depth_or_array_layers: 1,
            }
        );
    }

    pub fn fill_layer_rgba8(
        &self,
        render_device: &RenderDevice,
        layer: u32,
        width: u32,
        height: u32,
        data: &[u8],
    ) {
        self.fill_layer_mip_rgba8(render_device, layer, 0, width, height, data);
    }

    pub fn fill_layer_mip_rgba8(
        &self,
        render_device: &RenderDevice,
        layer: u32,
        mip_level: u32,
        width: u32,
        height: u32,
        data: &[u8],
    ) {
        render_device.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: self.texture(),
                mip_level,
                origin: wgpu::Origin3d {
                    x: 0,
                    y: 0,
                    z: layer,
                },
                aspect: wgpu::TextureAspect::All,
            },
            data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * width),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
    }

    pub fn with_comparison(mut self, render_device: &RenderDevice, compare: wgpu::CompareFunction) -> Texture {
        self.sampler = render_device.device.create_sampler(&wgpu::SamplerDescriptor {
            label:          Some(format!("{} Comparison Sampler", self.descriptor.label).as_str()),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter:     wgpu::FilterMode::Linear,
            min_filter:     wgpu::FilterMode::Linear,
            compare:        Some(compare),
            ..Default::default()
        });
        self
    }

    pub fn write_bytes(&self, render_device: &RenderDevice, data: &[u8], bytes_per_texel: u32) {
        render_device.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture:   self.texture(),
                mip_level: 0,
                origin:    wgpu::Origin3d::ZERO,
                aspect:    wgpu::TextureAspect::All,
            },
            data,
            wgpu::TexelCopyBufferLayout {
                offset:         0,
                bytes_per_row:  Some(bytes_per_texel * self.descriptor.width),
                rows_per_image: Some(self.descriptor.height),
            },
            wgpu::Extent3d {
                width:                 self.descriptor.width,
                height:                self.descriptor.height,
                depth_or_array_layers: 1,
            },
        );
    }

    /// Resizes the texture to match a new surface size.
    pub fn resize(&mut self, render_device: &RenderDevice, size: UVec2) {
        let mut descr = self.descriptor.clone();
        descr.width = size.x;
        descr.height = size.y;
        *self = Texture::new(render_device, descr);
    }
    
    pub fn layer(&self, layer: u32) -> Texture {
        let view = self.texture.create_view(&wgpu::TextureViewDescriptor {
            dimension:         Some(TextureViewDimension::D2),
            base_array_layer:  layer,
            array_layer_count: Some(1),
            ..Default::default()
        });

        Texture {
            texture:    self.texture.clone(),
            view,
            sampler:    self.sampler.clone(),
            descriptor: TextureDescriptor {
                depth:          None,
                view_dimension: TextureViewDimension::D2,
                ..self.descriptor.clone()
            },
        }
    }

    pub fn texture(&self) -> &wgpu::Texture {
        &self.texture
    }
    
    pub fn view(&self) -> &wgpu::TextureView {
        &self.view
    }
    
    pub fn sampler(&self) -> &wgpu::Sampler {
        &self.sampler
    }
    
    pub fn descriptor(&self) -> &TextureDescriptor {
        &self.descriptor
    }
}

pub fn mip_chain(image: &RgbaImage, srgb: bool) -> Vec<RgbaImage> {
    let mut levels = vec![image.clone()];
    let mut linear = srgb.then(|| decode_srgb(image));
    while let Some(last) = levels.last() {
        if last.width() <= 1 && last.height() <= 1 {
            break;
        }
        let (w, h) = ((last.width() / 2).max(1), (last.height() / 2).max(1));
        let next = match &mut linear {
            Some(linear) => {
                *linear = image::imageops::resize(&*linear, w, h, FilterType::Triangle);
                encode_srgb(linear)
            }
            None => image::imageops::resize(last, w, h, FilterType::Triangle),
        };
        levels.push(next);
    }
    levels
}

fn decode_srgb(image: &RgbaImage) -> Rgba32FImage {
    let decode = |c: u8| {
        let c = c as f32 / 255.0;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    Rgba32FImage::from_fn(image.width(), image.height(), |x, y| {
        let [r, g, b, a] = image.get_pixel(x, y).0;
        Rgba([decode(r), decode(g), decode(b), a as f32 / 255.0])
    })
}

fn encode_srgb(image: &Rgba32FImage) -> RgbaImage {
    let byte = |c: f32| (c.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    let encode = |c: f32| {
        let c = c.clamp(0.0, 1.0);
        byte(if c <= 0.0031308 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 })
    };
    RgbaImage::from_fn(image.width(), image.height(), |x, y| {
        let [r, g, b, a] = image.get_pixel(x, y).0;
        Rgba([encode(r), encode(g), encode(b), byte(a)])
    })
}
