use flecs_ecs::core::component_registration::ComponentId;

use crate::render::{RenderDevice, registry::RenderRegistry, shader_resource::{ShaderResource, ShaderResourceLayout}, types::*};

pub mod color;
pub mod lit;
pub mod skybox;
pub mod terrain;
pub mod tinted;

pub use color::ColorMaterial;
pub use lit::{BlendedLitMaterial, GlassMaterial, LitMaps, LitMaterial, LitParams};
pub use skybox::{SkyParams, SkyboxMaterial};
pub use terrain::{TerrainMaterial, TerrainTextureError, TerrainTextures};
pub use tinted::TintedTextureMaterial;

#[cfg(feature = "app")]
pub use draw::draw_material;

pub trait Material: ComponentId {
    const LIT: bool = false;
    const CASTS_SHADOWS: bool = true;
    const DEPTH_FRAGMENT: Option<&'static str> = None;
    const FRAGMENT: &'static str = "fragment";
    const REFRACTS: bool = false;

    fn shader() -> ShaderModuleDescriptor<'static>;

    fn vertex_layout() -> Option<VertexBufferLayout<'static>>;

    fn shader_resource_layout(render_device: &RenderDevice) -> ShaderResourceLayout;

    fn shader_resource(
        &self,
        render_device: &RenderDevice,
        registry: &RenderRegistry,
    ) -> &ShaderResource;

    fn blend_state() -> BlendState {
        BlendState::ALPHA_BLENDING
    }

    fn depth_write_enabled() -> bool {
        true
    }

    fn depth_compare() -> CompareFunction {
        CompareFunction::Less
    }

    fn front_face() -> FrontFace {
        FrontFace::Ccw
    }

    fn cull_mode() -> Option<Face> {
        Some(Face::Back)
    }

    fn topology() -> PrimitiveTopology {
        PrimitiveTopology::TriangleList
    }

    fn load_op() -> LoadOp<GpuColor> {
        LoadOp::Load
    }

    fn store_op() -> StoreOp {
        StoreOp::Store
    }
}

#[macro_export]
macro_rules! material_module {
    ($module:ident, $material:ty, $vertex:ty) => {
        #[derive(::flecs_ecs::macros::Component)]
        pub struct $module;

        impl ::flecs_ecs::addons::Module for $module {
            fn module(world: &::flecs_ecs::core::World) {
                $crate::render::material::draw_material::<$material, $vertex>(world);
            }
        }
    };
}

#[cfg(feature = "app")]
pub use modules::*;

#[cfg(feature = "app")]
mod modules {
    use crate::mesh::{TerrainVertex, Vertex};

    use super::*;

    crate::material_module!(ColorMaterialModule,         ColorMaterial,         Vertex);
    crate::material_module!(SkyboxMaterialModule,        SkyboxMaterial,        Vertex);
    crate::material_module!(TintedTextureMaterialModule, TintedTextureMaterial, Vertex);
    crate::material_module!(LitMaterialModule,           LitMaterial,           Vertex);
    crate::material_module!(BlendedLitMaterialModule,    BlendedLitMaterial,    Vertex);
    crate::material_module!(GlassMaterialModule,         GlassMaterial,         Vertex);
    crate::material_module!(TerrainMaterialModule,       TerrainMaterial,       TerrainVertex);
}

#[cfg(feature = "app")]
mod draw {
    use flecs_ecs::prelude::*;

    use crate::{
        Render, RenderDepth, RenderTranslucent, Setup,
        app::RenderSlot,
        math::GlobalTransform,
        mesh::MeshHandle,
        render::{
            RenderModule, RenderSurface,
            camera::{CameraBuffer, PerspectiveCamera},
            lighting::{InstanceUniform, Lighting, LightmapSlot, cast_shadows},
            pass::DrawDescriptor,
            refraction::Refraction,
            registry::RenderRegistry,
            temporal::write_motion,
            types::*,
        },
    };

    use pretty_type_name::pretty_type_name;

    use super::Material;

    pub fn draw_material<M, V>(world: &World)
    where
        M: Material + 'static,
        V: Send + Sync + 'static,
    {
        world.import::<RenderModule>();
        let material = pretty_type_name::<M>();

        world.system_named::<(
            &mut RenderRegistry,
            &RenderSlot,
        )>(&format!("Register {material}"))
            .kind(Setup)
            .each(|(registry, slot)| {
                let device = slot.device();
                let camera = CameraBuffer::layout(device);
                let light = Lighting::layout(device);
                let shadow = Lighting::shadow_layout(device);
                let behind = Refraction::layout(device);
                let globals = [&camera, &light, &shadow, &behind];
                registry.register_material::<M>(device, &globals[..global_count::<M>()]);
            });

        if M::LIT && M::CASTS_SHADOWS {
            cast_shadows::<M, V>(world);
        }

        if M::REFRACTS {
            draw_refracting::<M, V>(world);
            return;
        }

        if M::depth_write_enabled() {
            draw_depth::<M, V>(world);
        }

        let cameras = world.query::<&CameraBuffer>()
            .with(PerspectiveCamera::id())
            .build();
        let mut drawables = world.query::<(&MeshHandle<V>, &M, &GlobalTransform, Option<&LightmapSlot>)>().build();

        world.system_named::<(
            &mut RenderSlot,
            &RenderRegistry,
            &Lighting,
        )>(&format!("Draw {material}"))
            .kind(Render)
            .each(move |(slot, registry, lighting)| {
                if matches!(M::load_op(), LoadOp::Load) && !drawables.is_true() {
                    return;
                }
                let (device, _, ctx) = slot.parts_mut();
                let canvases: &[&dyn RenderSurface] = &[device.scene_texture()];
                let mut pass = ctx.render_pass(canvases, device.depth_texture(), Operations {
                    load:  M::load_op(),
                    store: M::store_op(),
                });

                cameras.each(|camera| {
                    let lit = [camera.resource(), lighting.resource(), lighting.shadow_resource()];
                    let globals = if M::LIT { &lit[..] } else { &lit[..1] };

                    drawables.each(|(mesh, material, transform, slot)| {
                        let instance = InstanceUniform::new(transform, slot);
                        pass.draw(device, registry, DrawDescriptor {
                            drawable:                Some(mesh),
                            instance_data:           Some(&instance),
                            global_shader_resources: globals,
                            material,
                        });
                    });
                });
            });

        if M::depth_write_enabled() {
            write_motion::<M, V>(world);
        }
    }

    fn global_count<M: Material>() -> usize {
        if M::REFRACTS {
            4
        } else if M::LIT {
            3
        } else {
            1
        }
    }

    fn draw_refracting<M, V>(world: &World)
    where
        M: Material + 'static,
        V: Send + Sync + 'static,
    {
        let cameras = world.query::<&CameraBuffer>()
            .with(PerspectiveCamera::id())
            .build();
        let mut drawables = world.query::<(&MeshHandle<V>, &M, &GlobalTransform, Option<&LightmapSlot>)>().build();

        world.system_named::<(
            &mut RenderSlot,
            &RenderRegistry,
            &Lighting,
            &mut Refraction,
        )>(&format!("Draw {}", pretty_type_name::<M>()))
            .kind(RenderTranslucent)
            .each(move |(slot, registry, lighting, refraction)| {
                if !drawables.is_true() {
                    return;
                }
                let (device, _, ctx) = slot.parts_mut();
                let behind = refraction.capture(device, ctx);
                let canvases: &[&dyn RenderSurface] = &[device.scene_texture()];
                let mut pass = ctx.render_pass(canvases, device.depth_texture(), Operations {
                    load:  LoadOp::Load,
                    store: StoreOp::Store,
                });

                cameras.each(|camera| {
                    let globals = [camera.resource(), lighting.resource(), lighting.shadow_resource(), behind];

                    drawables.each(|(mesh, material, transform, slot)| {
                        let instance = InstanceUniform::new(transform, slot);
                        pass.draw(device, registry, DrawDescriptor {
                            drawable:                Some(mesh),
                            instance_data:           Some(&instance),
                            global_shader_resources: &globals,
                            material,
                        });
                    });
                });
            });
    }

    fn draw_depth<M, V>(world: &World)
    where
        M: Material + 'static,
        V: Send + Sync + 'static,
    {
        let cameras = world.query::<&CameraBuffer>()
            .with(PerspectiveCamera::id())
            .build();
        let mut drawables = world.query::<(&MeshHandle<V>, &M, &GlobalTransform, Option<&LightmapSlot>)>().build();

        world.system_named::<(
            &mut RenderSlot,
            &RenderRegistry,
            &Lighting,
        )>(&format!("Draw {} depth", pretty_type_name::<M>()))
            .kind(RenderDepth)
            .each(move |(slot, registry, lighting)| {
                if !drawables.is_true() {
                    return;
                }
                let (device, _, ctx) = slot.parts_mut();
                let no_color: &[&dyn RenderSurface] = &[];
                let mut pass = ctx.render_pass(no_color, device.depth_texture(), Operations {
                    load:  LoadOp::Load,
                    store: StoreOp::Store,
                });

                cameras.each(|camera| {
                    let lit = [camera.resource(), lighting.resource(), lighting.shadow_resource()];
                    let globals = if M::LIT { &lit[..] } else { &lit[..1] };

                    drawables.each(|(mesh, material, transform, slot)| {
                        let instance = InstanceUniform::new(transform, slot);
                        pass.draw_depth(device, registry, DrawDescriptor {
                            drawable:                Some(mesh),
                            instance_data:           Some(&instance),
                            global_shader_resources: globals,
                            material,
                        });
                    });
                });
            });
    }
}
