mod math;
mod mesh;
mod task;
mod world;

#[cfg(feature = "render")]
mod render {
    mod atmosphere;
    mod camera;
    mod lighting;
    mod shaders;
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
