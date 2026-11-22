use bytemuck::{Pod, Zeroable};
use flecs_ecs::macros::Component;

use super::{
    config::TerrainConfig,
    erosion::ErosionSettings,
    shape::ShapeSettings,
    source::LandscapeSettings,
    splat::SplatRules,
};

#[derive(Debug, Clone, PartialEq)]
pub struct BaseSettings {
    pub spacing: f32,
    pub margin: f32,
    pub detail_amplitude: f32,
    pub detail_wavelength: f32,
}

impl Default for BaseSettings {
    fn default() -> Self {
        BaseSettings {
            spacing: 8.0,
            margin: 512.0,
            detail_amplitude: 3.0,
            detail_wavelength: 60.0,
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct TerrainPalette {
    pub grass: [f32; 4],
    pub soil: [f32; 4],
    pub rocky: [f32; 4],
    pub cliff: [f32; 4],
    pub sharpness: f32,
    pub macro_strength: f32,
    pub macro_wavelength: f32,
    pub texture_scale: f32,
    pub border_noise: f32,
    pub height_blend: f32,
    pub detail_distance: f32,
    pub far_distance: f32,
    pub specular: f32,
    pub stochastic: f32,
    pub moisture_strength: f32,
    padding: f32,
}

impl Default for TerrainPalette {
    fn default() -> Self {
        TerrainPalette {
            grass: [1.0; 4],
            soil: [1.0; 4],
            rocky: [1.0; 4],
            cliff: [1.0; 4],
            sharpness: 1.5,
            macro_strength: 0.25,
            macro_wavelength: 300.0,
            texture_scale: 4.0,
            border_noise: 0.4,
            height_blend: 0.25,
            detail_distance: 150.0,
            far_distance: 2500.0,
            specular: 0.5,
            stochastic: 1.0,
            moisture_strength: 0.5,
            padding: 0.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TerrainLayer {
    pub color: String,
    pub normal: String,
    pub height: String,
    pub occlusion: String,
    pub roughness: String,
}

#[derive(Component, Debug, Clone, PartialEq)]
pub struct TerrainSettings {
    pub tiles: TerrainConfig,
    pub world_radius: u32,
    pub baseline: f32,
    pub base: BaseSettings,
    pub landscape: LandscapeSettings,
    pub shape: ShapeSettings,
    pub erosion: ErosionSettings,
    pub splat: SplatRules,
    pub palette: TerrainPalette,
    pub layers: Vec<TerrainLayer>,
}

impl Default for TerrainSettings {
    fn default() -> Self {
        TerrainSettings {
            tiles: TerrainConfig::default(),
            world_radius: 2,
            baseline: 100.0,
            base: BaseSettings::default(),
            landscape: LandscapeSettings::default(),
            shape: ShapeSettings::default(),
            erosion: ErosionSettings::default(),
            splat: SplatRules::default(),
            palette: TerrainPalette::default(),
            layers: Vec::new(),
        }
    }
}
