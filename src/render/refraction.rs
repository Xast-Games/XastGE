use flecs_ecs::macros::Component;
use glam::UVec2;

use super::{
    RenderDevice, SCENE_FORMAT,
    draw_context::DrawContext,
    shader_resource::{ShaderResource, ShaderResourceLayout},
    texture::{Texture, TextureDescriptor, TextureResourceDescriptor, TextureResourceUsage},
    types::*,
};

#[cfg(feature = "app")]
pub use module::RefractionModule;

struct Behind {
    texture: Texture,
    resource: ShaderResource,
    size: UVec2,
}

impl Behind {
    fn new(render_device: &RenderDevice, layout: &ShaderResourceLayout, size: UVec2) -> Behind {
        let texture = Texture::new(render_device, TextureDescriptor {
            width:  size.x,
            height: size.y,
            format: SCENE_FORMAT,
            usage:  TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
            label:  "Behind glass".to_owned(),
            ..Default::default()
        });
        let resource = ShaderResource::builder()
            .with_texture(&texture, TextureResourceUsage::TEXTURE | TextureResourceUsage::SAMPLER)
            .build(render_device, layout);
        Behind { texture, resource, size }
    }
}

#[derive(Component)]
pub struct Refraction {
    layout: ShaderResourceLayout,
    behind: Option<Behind>,
}

impl Refraction {
    pub fn new(render_device: &RenderDevice) -> Refraction {
        Refraction {
            layout: Refraction::layout(render_device),
            behind: None,
        }
    }

    pub fn layout(render_device: &RenderDevice) -> ShaderResourceLayout {
        ShaderResourceLayout::builder()
            .with_label("Behind glass")
            .with_texture(&TextureResourceDescriptor {
                usage:                TextureResourceUsage::TEXTURE | TextureResourceUsage::SAMPLER,
                sample_type:          Some(TextureSampleType::Float { filterable: true }),
                sampler_binding_type: Some(SamplerBindingType::Filtering),
                dimension:            TextureDimension::D2,
                view_dimension:       TextureViewDimension::D2,
                format:               SCENE_FORMAT,
            })
            .build(render_device)
    }

    pub fn capture(&mut self, render_device: &RenderDevice, ctx: &mut DrawContext) -> &ShaderResource {
        let size = render_device.size();
        if self.behind.as_ref().is_some_and(|behind| behind.size != size) {
            self.behind = None;
        }
        let behind = self.behind.get_or_insert_with(|| Behind::new(render_device, &self.layout, size));
        ctx.copy_texture(render_device.scene_texture(), &behind.texture);
        &behind.resource
    }
}

#[cfg(feature = "app")]
mod module {
    use flecs_ecs::prelude::*;

    use crate::{Setup, app::RenderSlot};

    use super::*;

    #[derive(Component)]
    pub struct RefractionModule;

    impl Module for RefractionModule {
        fn module(world: &World) {
            world.component::<Refraction>().add_trait::<flecs::Singleton>();

            let w = world.clone();
            world.system_named::<&RenderSlot>("Create refraction")
                .kind(Setup)
                .each(move |slot| {
                    w.set(Refraction::new(slot.device()));
                });
        }
    }
}
