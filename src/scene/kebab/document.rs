use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

use flecs_ecs::prelude::*;
use glam::{Mat4, Quat, Vec3, Vec4};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use thiserror::Error;

use super::value::ArchetypeError;

#[derive(Debug, Clone, PartialEq)]
pub struct ArchetypeInstance {
    pub id: String,
    pub params: Map<String, Value>,
}

impl ArchetypeInstance {
    pub fn new(id: impl Into<String>) -> ArchetypeInstance {
        ArchetypeInstance { id: id.into(), params: Map::new() }
    }

    pub fn with(mut self, name: impl Into<String>, value: impl Into<Value>) -> ArchetypeInstance {
        self.params.insert(name.into(), value.into());
        self
    }

    pub fn params<T: DeserializeOwned>(&self) -> Result<T, ArchetypeError> {
        Ok(serde_json::from_value(Value::Object(self.params.clone()))?)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GreyboxShape {
    Box,
    Sphere,
}

#[derive(Component, Debug, Clone, PartialEq)]
pub struct Greybox {
    pub shape: GreyboxShape,
    pub size: Vec3,
    pub color: GreyboxColor,
    pub surface: Option<String>,
    pub faces: [Option<String>; 6],
}

impl Greybox {
    pub fn face_surface(&self, face: GreyboxFace) -> Option<&str> {
        self.faces[face as usize].as_deref()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GreyboxFace {
    PosX,
    NegX,
    PosY,
    NegY,
    PosZ,
    NegZ,
}

impl GreyboxFace {
    pub const ALL: [GreyboxFace; 6] = [
        GreyboxFace::PosX,
        GreyboxFace::NegX,
        GreyboxFace::PosY,
        GreyboxFace::NegY,
        GreyboxFace::PosZ,
        GreyboxFace::NegZ,
    ];

    pub fn from_name(name: &str) -> Option<GreyboxFace> {
        GreyboxFace::ALL.into_iter().find(|face| face.name() == name)
    }

    pub fn name(self) -> &'static str {
        match self {
            GreyboxFace::PosX => "+x",
            GreyboxFace::NegX => "-x",
            GreyboxFace::PosY => "+y",
            GreyboxFace::NegY => "-y",
            GreyboxFace::PosZ => "+z",
            GreyboxFace::NegZ => "-z",
        }
    }

    pub fn normal(self) -> Vec3 {
        match self {
            GreyboxFace::PosX => Vec3::X,
            GreyboxFace::NegX => Vec3::NEG_X,
            GreyboxFace::PosY => Vec3::Y,
            GreyboxFace::NegY => Vec3::NEG_Y,
            GreyboxFace::PosZ => Vec3::Z,
            GreyboxFace::NegZ => Vec3::NEG_Z,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum GreyboxColor {
    Dark,
    Light,
    Green,
    #[default]
    Orange,
    Purple,
    Red,
}

impl GreyboxColor {
    pub const ALL: [GreyboxColor; 6] = [
        GreyboxColor::Dark,
        GreyboxColor::Light,
        GreyboxColor::Green,
        GreyboxColor::Orange,
        GreyboxColor::Purple,
        GreyboxColor::Red,
    ];

    pub fn from_name(name: &str) -> Option<GreyboxColor> {
        GreyboxColor::ALL.into_iter().find(|color| color.name() == name)
    }

    pub fn nearest(rgb: Vec3) -> GreyboxColor {
        GreyboxColor::ALL
            .into_iter()
            .min_by(|a, b| a.swatch().truncate().distance_squared(rgb).total_cmp(&b.swatch().truncate().distance_squared(rgb)))
            .unwrap_or_default()
    }

    pub fn name(self) -> &'static str {
        match self {
            GreyboxColor::Dark => "dark",
            GreyboxColor::Light => "light",
            GreyboxColor::Green => "green",
            GreyboxColor::Orange => "orange",
            GreyboxColor::Purple => "purple",
            GreyboxColor::Red => "red",
        }
    }

    pub fn swatch(self) -> Vec4 {
        let [r, g, b] = match self {
            GreyboxColor::Dark => [51, 51, 53],
            GreyboxColor::Light => [211, 214, 217],
            GreyboxColor::Green => [27, 217, 119],
            GreyboxColor::Orange => [255, 140, 0],
            GreyboxColor::Purple => [157, 34, 250],
            GreyboxColor::Red => [255, 0, 56],
        };
        Vec4::new(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct KebabNode {
    pub id: Option<String>,
    pub name: Option<String>,
    pub translation: Vec3,
    pub rotation: Quat,
    pub scale: f32,
    pub world: Mat4,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
    pub greybox: Option<Greybox>,
    pub greybox_issue: Option<String>,
    pub archetypes: Vec<ArchetypeInstance>,
}

impl KebabNode {
    pub fn local(&self) -> Mat4 {
        Mat4::from_scale_rotation_translation(Vec3::splat(self.scale), self.rotation, self.translation)
    }

    pub fn archetype(&self, id: &str) -> Option<&ArchetypeInstance> {
        self.archetypes.iter().find(|a| a.id == id)
    }

    pub fn label(&self) -> String {
        self.name.clone().or_else(|| self.id.clone()).unwrap_or_else(|| "<unnamed>".to_owned())
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct KebabScene {
    pub path: PathBuf,
    pub nodes: Vec<KebabNode>,
    pub roots: Vec<usize>,
}

#[derive(Debug, Error)]
pub enum SceneError {
    #[error("cannot read {path}: {source}")]
    Io { path: PathBuf, source: std::io::Error },
    #[error("{path} is not valid JSON: {source}")]
    Json { path: PathBuf, source: serde_json::Error },
    #[error("{path}: {message}")]
    Format { path: PathBuf, message: String },
}

const UNIFORM_EPSILON: f32 = 1e-6;

struct Reader<'a> {
    path: &'a Path,
    json: &'a [Value],
    visited: HashSet<usize>,
    nodes: Vec<KebabNode>,
}

fn numbers<const N: usize>(value: Option<&Value>, fallback: [f32; N]) -> Option<[f32; N]> {
    let Some(value) = value else {
        return Some(fallback);
    };
    let array = value.as_array().filter(|a| a.len() == N)?;
    let mut out = [0.0; N];
    for (slot, item) in out.iter_mut().zip(array) {
        *slot = item.as_f64()? as f32;
    }
    Some(out)
}

fn greybox(kebab: &Value) -> Result<Option<Greybox>, String> {
    let Some(json) = kebab.get("greybox") else {
        return Ok(None);
    };
    let json = json.as_object().ok_or("greybox is not an object")?;
    let shape = match json.get("shape").and_then(Value::as_str) {
        Some("box") => GreyboxShape::Box,
        Some("sphere") => GreyboxShape::Sphere,
        other => return Err(format!("greybox shape {other:?} is not `box` or `sphere`")),
    };
    let size = numbers(json.get("size"), [1.0; 3]).ok_or("greybox size must be 3 numbers")?;
    let color = match json.get("color") {
        None => GreyboxColor::default(),
        Some(Value::String(name)) => GreyboxColor::from_name(name).ok_or_else(|| {
            let names: Vec<&str> = GreyboxColor::ALL.iter().map(|color| color.name()).collect();
            format!("greybox color `{name}` is not one of {}", names.join(", "))
        })?,
        Some(rgba) => {
            let rgba = numbers(Some(rgba), [0.0; 4]).ok_or("greybox color must be a name or 4 numbers")?;
            GreyboxColor::nearest(Vec4::from_array(rgba).truncate())
        }
    };
    let surface = match json.get("surface") {
        None | Some(Value::Null) => None,
        Some(Value::String(id)) => (!id.is_empty()).then(|| id.clone()),
        Some(other) => return Err(format!("greybox surface {other} is not a string")),
    };
    let mut faces: [Option<String>; 6] = Default::default();
    if let Some(map) = json.get("faces") {
        let map = map.as_object().ok_or("greybox faces is not an object")?;
        for (key, value) in map {
            let face = GreyboxFace::from_name(key)
                .ok_or_else(|| format!("greybox face `{key}` is not one of +x, -x, +y, -y, +z, -z"))?;
            let id = value.as_str().ok_or_else(|| format!("greybox face `{key}` must name a surface"))?;
            faces[face as usize] = (!id.is_empty()).then(|| id.to_owned());
        }
    }
    Ok(Some(Greybox { shape, size: Vec3::from_array(size), color, surface, faces }))
}

impl Reader<'_> {
    fn error(&self, message: impl Into<String>) -> SceneError {
        SceneError::Format { path: self.path.to_owned(), message: message.into() }
    }

    fn floats<const N: usize>(&self, json: &Map<String, Value>, key: &str, fallback: [f32; N], index: usize) -> Result<[f32; N], SceneError> {
        numbers(json.get(key), fallback).ok_or_else(|| self.error(format!("node {index}: `{key}` must have {N} numbers")))
    }

    fn archetypes(&self, kebab: &Value, index: usize) -> Result<Vec<ArchetypeInstance>, SceneError> {
        let Some(list) = kebab.get("archetypes").and_then(Value::as_array) else {
            return Ok(Vec::new());
        };
        list.iter()
            .map(|archetype| {
                let id = archetype
                    .get("id")
                    .and_then(Value::as_str)
                    .ok_or_else(|| self.error(format!("node {index} has an archetype without an id")))?;
                let params = archetype
                    .get("params")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                Ok(ArchetypeInstance { id: id.to_owned(), params })
            })
            .collect()
    }

    fn load(&mut self, index_json: &Value, parent: Option<usize>, parent_world: Mat4) -> Result<usize, SceneError> {
        let index = index_json
            .as_u64()
            .map(|i| i as usize)
            .filter(|i| *i < self.json.len())
            .ok_or_else(|| self.error(format!("invalid node index: {index_json}")))?;

        if !self.visited.insert(index) {
            return Err(self.error(format!("node {index} is referenced more than once")));
        }

        let nodes = self.json;
        let json = nodes[index].as_object().ok_or_else(|| self.error(format!("node {index} is not an object")))?;

        if json.contains_key("matrix") {
            return Err(self.error(format!("node {index} uses a matrix; only translation/rotation/scale are supported")));
        }

        let t = self.floats(json, "translation", [0.0; 3], index)?;
        let r = self.floats(json, "rotation", [0.0, 0.0, 0.0, 1.0], index)?;
        let s = self.floats(json, "scale", [1.0; 3], index)?;
        if (s[0] - s[1]).abs() > UNIFORM_EPSILON || (s[0] - s[2]).abs() > UNIFORM_EPSILON {
            return Err(self.error(format!("node {index} has a non-uniform scale")));
        }

        let kebab = json.get("extras").and_then(|e| e.get("kebab")).cloned().unwrap_or(Value::Null);
        let id = match kebab.get("id") {
            None => None,
            Some(Value::String(id)) if !id.is_empty() => Some(id.clone()),
            Some(other) => return Err(self.error(format!("node {index} has an invalid id: {other}"))),
        };

        let mut node = KebabNode {
            id,
            name: json.get("name").and_then(Value::as_str).map(str::to_owned),
            translation: Vec3::from_array(t),
            rotation: Quat::from_array(r).normalize(),
            scale: s[0],
            world: Mat4::IDENTITY,
            parent,
            children: Vec::new(),
            greybox: None,
            greybox_issue: None,
            archetypes: self.archetypes(&kebab, index)?,
        };
        node.world = parent_world * node.local();
        match greybox(&kebab) {
            Ok(greybox) => node.greybox = greybox,
            Err(issue) => node.greybox_issue = Some(issue),
        }

        let world = node.world;
        let slot = self.nodes.len();
        self.nodes.push(node);

        if let Some(children) = json.get("children").and_then(Value::as_array) {
            for child in children {
                let child = self.load(child, Some(slot), world)?;
                self.nodes[slot].children.push(child);
            }
        }

        Ok(slot)
    }
}

impl KebabScene {
    pub fn load(path: impl AsRef<Path>) -> Result<KebabScene, SceneError> {
        let path = path.as_ref();
        let text = std::fs::read_to_string(path).map_err(|source| SceneError::Io { path: path.to_owned(), source })?;
        KebabScene::parse(&text, path)
    }

    pub fn parse(json: &str, path: impl Into<PathBuf>) -> Result<KebabScene, SceneError> {
        let path = path.into();
        let document: Value = serde_json::from_str(json).map_err(|source| SceneError::Json { path: path.clone(), source })?;

        let mut scene = KebabScene { path, nodes: Vec::new(), roots: Vec::new() };
        let Some(scenes) = document.get("scenes").and_then(Value::as_array).filter(|s| !s.is_empty()) else {
            return Ok(scene);
        };

        let scene_index = document.get("scene").and_then(Value::as_u64).unwrap_or(0) as usize;
        let empty = Vec::new();
        let nodes = document.get("nodes").and_then(Value::as_array).unwrap_or(&empty);

        let mut reader = Reader { path: &scene.path, json: nodes, visited: HashSet::new(), nodes: Vec::new() };
        let Some(selected) = scenes.get(scene_index) else {
            return Err(reader.error(format!("scene {scene_index} does not exist")));
        };

        let mut roots = Vec::new();
        if let Some(indices) = selected.get("nodes").and_then(Value::as_array) {
            for index in indices {
                roots.push(reader.load(index, None, Mat4::IDENTITY)?);
            }
        }

        scene.nodes = reader.nodes;
        scene.roots = roots;
        Ok(scene)
    }

    pub fn directory(&self) -> &Path {
        self.path.parent().unwrap_or(Path::new("."))
    }

    pub fn resolve(&self, relative: &str) -> PathBuf {
        self.directory().join(relative)
    }

    pub fn find(&self, id: &str) -> Option<usize> {
        self.nodes.iter().position(|n| n.id.as_deref() == Some(id))
    }
}
