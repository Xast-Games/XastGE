use flecs_ecs::{core::flecs::Singleton, prelude::*};
use glam::{Mat4, Vec3};
use rapier3d::{
    control::{CharacterAutostep, CharacterLength, KinematicCharacterController},
    dynamics::RigidBodyBuilder,
    geometry::{Capsule, ColliderBuilder},
};

use crate::{
    Update, math::{GlobalTransform, Transform, TransformModule}, mesh::{Mesh, Vertex}, physics::{
        character::{Character, CharacterInput, CharacterState},
        components::{ColliderDescriptor, ColliderKind, ColliderMeshType, RigidBody, RigidBodyDescriptor, RigidBodyKind}, handler::PhysicsHandler,
    },
};

#[cfg(feature = "render")]
use crate::physics::render_debug::PhysicsRenderDebugModule;

#[derive(Component)]
pub struct PhysicsModule<const DEBUG: bool>;

impl<const DEBUG: bool> Module for PhysicsModule<DEBUG> {
    fn module(world: &World) {
        world.import::<TransformModule>();

        world.component::<PhysicsHandler>().add_trait::<Singleton>();
        world.set(PhysicsHandler::new());

        // Setup physics entities
        world.system_named::<(
            // Resource
            &mut PhysicsHandler,
            // Entity
            &GlobalTransform, Option<&Mesh<Vertex>>, &ColliderDescriptor, &RigidBodyDescriptor,
        )>("Create physics bodies")
            .kind(Update)
            .each_entity(|e, (handler, global, mesh, col_desc, rb_desc)| {
                let (_, rotation, translation) = global.matrix().to_scale_rotation_translation();
                let mut rb_builder = rigid_body_builder_helper(rb_desc.clone()).build();
                rb_builder.set_translation(translation, false);
                rb_builder.set_rotation(rotation, false);
                
                e.remove(ColliderDescriptor::id());
                e.remove(RigidBodyDescriptor::id());

                let Some(col_builder) = collider_builder_helper(col_desc.clone(), mesh) else {
                    return;
                };
                let rb = handler.new_rigid_body(rb_builder);
                let col = handler.new_collider(col_builder, rb);

                e.set(rb);
                e.set(col);
            });

        // Run physics pipeline
        world.system_named::<&mut PhysicsHandler>("Step physics")
            .kind(Update)
            .each_iter(|it, _, handler| handler.step(it.delta_time()));

        // Synchronize physics
        world.system_named::<(
            // Resource
            &mut PhysicsHandler,
            // Entity
            &mut Transform, &RigidBody, Option<&GlobalTransform>,
        )>("Sync transforms from physics")
            .kind(Update)
            .term_at(3).parent()
            .each(|(handler, t, rb, parent)| {
                let Some(rb) = handler.get_rigid_body(*rb) else {
                    return
                };

                let world = Mat4::from_rotation_translation(*rb.rotation(), rb.translation());
                let local = match parent {
                    Some(parent) => parent.matrix().inverse() * world,
                    None => world,
                };
                let (_, rotation, translation) = local.to_scale_rotation_translation();
                t.translation = translation;
                t.rotation = rotation;
            });

        let w = world.clone();
        world.observer_named::<flecs::OnRemove, &RigidBody>("Remove physics bodies")
            .each(move |body| {
                w.try_get::<&mut PhysicsHandler>(|handler| {
                    handler.remove_rigid_body(*body);
                });
            });

        world.system_named::<(
            &PhysicsHandler,
            &Character,
            &CharacterInput,
            &mut CharacterState,
            &mut Transform,
        )>("Move characters")
            .kind(Update)
            .each_iter(move |it, _, (handler, character, input, state, transform)| {
                let dt = it.delta_time();
                if state.grounded && input.jump {
                    state.vertical_speed = character.jump_speed();
                }
                state.vertical_speed -= character.gravity * dt;

                let controller = KinematicCharacterController {
                    autostep: Some(CharacterAutostep {
                        max_height:             CharacterLength::Absolute(character.step_height),
                        min_width:              CharacterLength::Absolute(character.radius * 0.5),
                        include_dynamic_bodies: false,
                    }),
                    snap_to_ground: Some(CharacterLength::Absolute(character.step_height)),
                    ..Default::default()
                };
                let shape = Capsule::new_y((character.height * 0.5 - character.radius).max(0.0), character.radius);
                let center = transform.translation + Vec3::Y * character.height * 0.5;
                let desired = (input.walk + Vec3::Y * state.vertical_speed) * dt;
                let movement = handler.move_character(&controller, &shape, center, desired, dt);

                transform.translation += movement.translation;
                state.grounded = movement.grounded;
                if state.grounded && state.vertical_speed < 0.0 {
                    state.vertical_speed = 0.0;
                }
            });

        if DEBUG {
            #[cfg(feature = "render")]
            world.import::<PhysicsRenderDebugModule>();

            #[cfg(not(feature = "render"))]
            log::warn!("Physics debug rendering requested, but the `render` feature is disabled");
        }
    }
}

fn rigid_body_builder_helper(
    rb_desc: RigidBodyDescriptor,
) -> RigidBodyBuilder {
    use RigidBodyKind::*;

    match rb_desc.kind {
        Static => RigidBodyBuilder::fixed(),
        Dynamic => RigidBodyBuilder::dynamic(),
    }
}

fn collider_builder_helper(
    col_desc: ColliderDescriptor, 
    mesh: Option<&Mesh<Vertex>>,
) -> Option<ColliderBuilder> {
    use ColliderKind::*;
    use ColliderMeshType::*;

    match col_desc.kind {
        Ball { radius } => 
            Some(ColliderBuilder::ball(radius)),
        Cuboid { width, height, depth } => 
            Some(ColliderBuilder::cuboid(width, height, depth)),
        Pill { half_height, radius } =>
            Some(ColliderBuilder::capsule_y(half_height, radius)),
        Mesh { .. } if mesh.is_none() => {
            log::warn!("Mesh collider needs a `Mesh<Vertex>` on the entity");
            None
        }
        Mesh { mesh_type: Convex } => {
            let mesh = mesh?;
            ColliderBuilder::convex_mesh(
                mesh.vertices
                    .iter()
                    .map(|v| v.position)
                    .collect(), 
                mesh.indices
                    .as_slice()
                    .as_chunks::<3>().0,
            )
        }
        Mesh { mesh_type: Concave } => {
            let mesh = mesh?;
            ColliderBuilder::trimesh(
                mesh.vertices
                    .iter()
                    .map(|v| v.position)
                    .collect(), 
                mesh.indices
                    .as_slice()
                    .as_chunks::<3>().0
                    .to_vec(),
            ).ok()
        }
        Combined { colliders } =>
            Some(ColliderBuilder::compound(
                colliders
                    .into_iter()
                    .filter_map(|col| collider_builder_helper(col, mesh))
                    .map(|c| (c.position, c.shape))
                    .collect()
            )),
    }
}