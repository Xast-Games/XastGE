mod math;
mod mesh;
mod task;
mod world;

#[cfg(all(feature = "app", feature = "scene", feature = "physics"))]
mod lightmap;

#[cfg(feature = "render")]
mod unwrap;

#[cfg(feature = "render")]
mod render {
    mod atmosphere;
    mod camera;
    mod lighting;
    mod shaders;
    mod temporal;
    mod texture;
    mod tonemap;
}

#[cfg(feature = "scene")]
mod scene {
    mod kebab;
}

mod terrain {
    mod anchor;
    mod config;
    mod erosion;
    mod mesh;
    mod road;
    mod shape;
    mod source;
    mod splat;
    mod tile;
}
