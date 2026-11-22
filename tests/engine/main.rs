mod math;
mod mesh;
mod task;
mod world;

#[cfg(feature = "render")]
mod render {
    mod lighting;
    mod texture;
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
