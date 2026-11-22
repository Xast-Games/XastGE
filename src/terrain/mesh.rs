use glam::Vec3;
use rayon::prelude::*;

use crate::mesh::{Mesh, TerrainVertex};

use super::{config::TerrainConfig, tile::TileData};

pub fn tile_mesh(config: &TerrainConfig, tile: &TileData) -> Mesh<TerrainVertex> {
    let n = tile.samples;
    let last = n - 1;
    let cell = config.cell_size();

    let vertices: Vec<TerrainVertex> = (0..n * n)
        .into_par_iter()
        .map(|k| {
            let (i, j) = (k % n, k / n);
            TerrainVertex {
                position: Vec3::new(i as f32 * cell, tile.height(config, i, j), j as f32 * cell),
                normal: tile.normals[k],
                splat: tile.splat[k],
                hints: [tile.hints[k][0], tile.hints[k][1], 0, 0],
            }
        })
        .collect();

    let stride = n as u32;
    let mut indices = Vec::with_capacity(last * last * 6);
    for j in 0..last as u32 {
        for i in 0..last as u32 {
            let i00 = j * stride + i;
            let i10 = i00 + 1;
            let i01 = i00 + stride;
            let i11 = i01 + 1;
            indices.extend_from_slice(&[i00, i01, i10, i10, i01, i11]);
        }
    }

    Mesh::new(vertices, indices)
}
