use std::{
    collections::HashMap,
    fmt,
    path::{Path, PathBuf},
    sync::Arc,
};

use flecs_ecs::prelude::*;
use glam::{Mat4, Vec3};
use serde::de::DeserializeOwned;

use crate::math::{GlobalTransform, Transform, TransformModule};

#[cfg(feature = "physics")]
use crate::{
    mesh::Mesh,
    physics::components::{ColliderDescriptor, ColliderKind, ColliderMeshType, RigidBodyDescriptor, RigidBodyKind},
};

#[cfg(feature = "physics")]
use super::document::{Greybox, GreyboxShape};
use super::{
    builtin::{self, KebabNodeInfo, KebabSceneRoot, NO_VOLUME, PREFAB_REF},
    document::{ArchetypeInstance, KebabNode, KebabScene},
    surfaces::{self, SceneSurfaces, SurfaceLibrary},
    value::ArchetypeError,
};

pub struct SpawnContext<'a> {
    /// Scene file being spawned: the top-level scene or the prefab currently being expanded.
    pub scene: &'a KebabScene,
    /// Node whose archetype is being handled.
    pub node: &'a KebabNode,
    /// Position of `node` in `scene.nodes`.
    pub index: usize,
    /// World transform of `node`, including the spawn root and enclosing prefab nodes.
    pub global: GlobalTransform,
    /// World transform of this scene's origin.
    root: Mat4,
    /// Node id to spawned entity, for nodes of this scene only.
    entities: &'a HashMap<String, Entity>,
    /// Surfaces of the project the scene belongs to.
    pub surfaces: &'a SurfaceLibrary,
}

impl SpawnContext<'_> {
    pub fn global_of(&self, node: &KebabNode) -> GlobalTransform {
        GlobalTransform(self.root * node.world)
    }

    pub fn path(&self, relative: &str) -> PathBuf {
        self.scene.resolve(relative)
    }

    pub fn entity(&self, node_id: &str) -> Option<Entity> {
        self.entities.get(node_id).copied()
    }
}

type SpawnFn = dyn Fn(&SpawnContext<'_>, EntityView<'_>, &ArchetypeInstance) -> Result<(), ArchetypeError> + Send + Sync;

fn spawn_fn<F>(spawn: F) -> Arc<SpawnFn>
where
    F: Fn(&SpawnContext<'_>, EntityView<'_>, &ArchetypeInstance) -> Result<(), ArchetypeError> + Send + Sync + 'static,
{
    Arc::new(spawn)
}

#[derive(Clone)]
enum Entry {
    Spawn(Arc<SpawnFn>),
    Ignored,
}

#[derive(Component, Clone, Default)]
pub struct Archetypes {
    entries: HashMap<String, Entry>,
}

impl Archetypes {
    pub fn new() -> Archetypes {
        Archetypes::default()
    }

    pub fn with_builtins() -> Archetypes {
        let mut archetypes = Archetypes::new();
        builtin::register(&mut archetypes);
        archetypes
    }

    pub fn handler<F>(&mut self, id: impl Into<String>, spawn: F) -> &mut Archetypes
    where
        F: Fn(&SpawnContext<'_>, EntityView<'_>, &ArchetypeInstance) -> Result<(), ArchetypeError> + Send + Sync + 'static,
    {
        self.entries.insert(id.into(), Entry::Spawn(spawn_fn(spawn)));
        self
    }

    pub fn component<T>(&mut self, id: impl Into<String>) -> &mut Archetypes
    where
        T: ComponentId + DeserializeOwned + 'static,
    {
        self.handler(id, |_, entity, instance| {
            entity.set(instance.params::<T>()?);
            Ok(())
        })
    }

    pub fn ignore(&mut self, id: impl Into<String>) -> &mut Archetypes {
        self.entries.insert(id.into(), Entry::Ignored);
        self
    }

    pub fn contains(&self, id: &str) -> bool {
        id == PREFAB_REF || self.entries.contains_key(id)
    }
}

#[derive(Component)]
pub struct KebabModule;

impl Module for KebabModule {
    fn module(world: &World) {
        world.import::<TransformModule>();

        world.component::<Archetypes>().add_trait::<flecs::Singleton>();
        world.set(Archetypes::with_builtins());
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SpawnIssue {
    pub scene: PathBuf,
    pub node: String,
    pub message: String,
}

impl fmt::Display for SpawnIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.node.is_empty() {
            true => write!(f, "{}: {}", self.scene.display(), self.message),
            false => write!(f, "{}: {}: {}", self.scene.display(), self.node, self.message),
        }
    }
}

#[derive(Component, Debug, Clone, Default, PartialEq)]
pub struct SceneIssues(pub Vec<SpawnIssue>);

#[derive(Debug, Clone, PartialEq)]
pub struct SpawnReport {
    pub root: Entity,
    pub entities: Vec<Entity>,
    pub issues: Vec<SpawnIssue>,
}

const MAX_PREFAB_DEPTH: usize = 16;

fn canonical(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_owned())
}

fn local(node: &KebabNode) -> Transform {
    Transform { translation: node.translation, rotation: node.rotation, scale: Vec3::splat(node.scale) }
}

struct Spawner<'w> {
    world: &'w World,
    archetypes: Archetypes,
    surfaces: Arc<SurfaceLibrary>,
    stack: Vec<PathBuf>,
    entities: Vec<Entity>,
    issues: Vec<SpawnIssue>,
}

impl Spawner<'_> {
    fn issue(&mut self, scene: &KebabScene, node: &KebabNode, message: impl Into<String>) {
        self.issues.push(SpawnIssue { scene: scene.path.clone(), node: node.label(), message: message.into() });
    }

    fn spawn(&mut self, scene: &KebabScene, root: Mat4, parent: Entity) {
        let world = self.world;
        let mut created: Vec<Entity> = Vec::with_capacity(scene.nodes.len());
        let mut ids = HashMap::new();

        for node in &scene.nodes {
            let parent = node.parent.map_or(parent, |p| created[p]);
            let entity = world
                .entity()
                .child_of(parent)
                .set(local(node))
                .set(KebabNodeInfo { id: node.id.clone(), name: node.name.clone() });
            if let Some(issue) = &node.greybox_issue {
                self.issue(scene, node, issue.clone());
            }
            let unknown: Vec<String> = surfaces::referenced(node)
                .into_iter()
                .filter(|id| self.surfaces.get(id).is_none())
                .collect();
            for id in unknown {
                self.issue(scene, node, format!("unknown surface `{id}`"));
            }
            if let Some(greybox) = node.greybox.as_ref().filter(|_| node.archetype(NO_VOLUME).is_none()) {
                entity.set(greybox.clone());
                #[cfg(feature = "physics")]
                solid(entity, greybox, GlobalTransform(root * node.world).scale());
            }
            if let Some(id) = &node.id {
                ids.insert(id.clone(), entity.id());
            }
            created.push(entity.id());
            self.entities.push(entity.id());
        }

        let library = self.surfaces.clone();
        for (index, node) in scene.nodes.iter().enumerate() {
            let context = SpawnContext {
                scene,
                node,
                index,
                global: GlobalTransform(root * node.world),
                root,
                entities: &ids,
                surfaces: &library,
            };

            for instance in &node.archetypes {
                if instance.id == PREFAB_REF {
                    self.prefab(scene, node, instance, root * node.world, created[index]);
                    continue;
                }

                let entry = self.archetypes.entries.get(&instance.id).cloned();
                match entry {
                    None => self.issue(scene, node, format!("unknown archetype `{}`", instance.id)),
                    Some(Entry::Ignored) => {}
                    Some(Entry::Spawn(spawn)) => {
                        if let Err(e) = spawn(&context, world.entity_from_id(created[index]), instance) {
                            self.issue(scene, node, format!("`{}`: {e}", instance.id));
                        }
                    }
                }
            }
        }
    }

    fn prefab(&mut self, scene: &KebabScene, node: &KebabNode, instance: &ArchetypeInstance, root: Mat4, entity: Entity) {
        let path = match instance.params::<builtin::RefPath>() {
            Ok(prefab) if !prefab.path.is_empty() => scene.resolve(&prefab.path),
            Ok(_) => return self.issue(scene, node, "prefab_ref has no path"),
            Err(e) => return self.issue(scene, node, e.to_string()),
        };

        let key = canonical(&path);
        if self.stack.contains(&key) {
            return self.issue(scene, node, format!("prefab refers back to itself: {}", path.display()));
        }
        if self.stack.len() >= MAX_PREFAB_DEPTH {
            return self.issue(scene, node, format!("prefabs are nested deeper than {MAX_PREFAB_DEPTH}"));
        }

        match KebabScene::load(&path) {
            Err(e) => self.issue(scene, node, e.to_string()),
            Ok(prefab) => {
                self.stack.push(key);
                self.spawn(&prefab, root, entity);
                self.stack.pop();
            }
        }
    }
}

pub fn spawn_scene(world: &World, scene: &KebabScene, root: Transform) -> SpawnReport {
    let archetypes = world.try_cloned::<&Archetypes>().unwrap_or_else(Archetypes::with_builtins);
    let mut issues = Vec::new();
    let surfaces = Arc::new(SurfaceLibrary::for_scene(&scene.path).unwrap_or_else(|message| {
        issues.push(SpawnIssue { scene: scene.path.clone(), node: String::new(), message });
        SurfaceLibrary::default()
    }));
    let root_entity = world
        .entity()
        .set(root)
        .set(KebabSceneRoot { path: scene.path.clone() })
        .set(SceneSurfaces(surfaces.clone()))
        .id();

    let mut spawner = Spawner {
        world,
        archetypes,
        surfaces,
        stack: vec![canonical(&scene.path)],
        entities: Vec::new(),
        issues,
    };
    spawner.spawn(scene, root.to_matrix(), root_entity);
    world.entity_from_id(root_entity).set(SceneIssues(spawner.issues.clone()));

    SpawnReport { root: root_entity, entities: spawner.entities, issues: spawner.issues }
}

#[cfg(feature = "physics")]
fn solid(entity: EntityView<'_>, greybox: &Greybox, scale: f32) {
    let size = greybox.size * scale;
    let kind = match greybox.shape {
        GreyboxShape::Box => {
            let half = size * 0.5;
            ColliderKind::Cuboid { width: half.x, height: half.y, depth: half.z }
        }
        GreyboxShape::Sphere if size.x == size.y && size.y == size.z => ColliderKind::Ball { radius: size.x * 0.5 },
        GreyboxShape::Sphere => {
            entity.set(Mesh::ellipsoid(size, 16, 12));
            ColliderKind::Mesh { mesh_type: ColliderMeshType::Convex }
        }
    };
    entity
        .set(ColliderDescriptor { kind })
        .set(RigidBodyDescriptor { kind: RigidBodyKind::Static });
}
