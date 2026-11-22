pub mod anchor;
pub mod config;
pub mod erosion;
pub mod mesh;
#[cfg(feature = "app")]
pub mod module;
pub mod road;
pub mod settings;
pub mod shape;
pub mod source;
pub mod splat;
pub mod tile;

pub use anchor::{Anchor, Footprint, TerrainAnchor};
pub use config::{ConfigError, TerrainConfig};
pub use erosion::{BaseMap, BaseRegion, ErodedSource, ErosionSettings};
pub use mesh::tile_mesh;
#[cfg(feature = "app")]
pub use module::{TerrainBase, TerrainError, TerrainModule, TerrainUnload};
pub use settings::{BaseSettings, TerrainLayer, TerrainPalette, TerrainSettings};
pub use shape::{AuthoredSource, ShapeSettings};
pub use road::{ClosestPoint, RoadFrame, RoadProfile, RoadSpline};
pub use source::{FlatSource, HeightSource, LandscapeSettings, LandscapeSource, NoiseSource, SurfaceHints};
pub use splat::{Band, LAYERS, SplatRules, SplatWeights};
pub use tile::{Edge, HeightBounds, TileCoord, TileData};
