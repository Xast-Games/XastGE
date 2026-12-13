use glam::{Mat4, Vec2, Vec3};

use crate::mesh::{Mesh, Vertex};

use super::{
    builtin::Decal,
    document::{Greybox, GreyboxFace, GreyboxShape},
};

pub const DECAL_LIFT: f32 = 0.003;
pub const DECAL_REACH: f32 = 0.1;
const DECAL_FACING: f32 = 0.95;
const DECAL_SLACK: f32 = 1e-3;

#[derive(Debug, Clone)]
pub struct DecalFit {
    pub face: GreyboxFace,
    pub gap: f32,
    pub mesh: Mesh<Vertex>,
}

pub fn decal_mesh(decal: &Decal) -> Mesh<Vertex> {
    quad(decal, |corner| corner, Vec3::Z)
}

pub fn decal_on(decal: &Decal, placement: Mat4, greybox: &Greybox, wall: Mat4) -> Option<DecalFit> {
    if greybox.shape != GreyboxShape::Box {
        return None;
    }
    let inverse = wall.inverse();
    let normals = inverse.transpose();
    let facing = placement.transform_vector3(Vec3::Z).normalize_or_zero();
    let centre = placement.transform_point3(Vec3::ZERO);
    let local = inverse.transform_point3(centre);
    let half = greybox.size * 0.5;

    GreyboxFace::ALL
        .into_iter()
        .filter_map(|face| {
            let normal = face.normal();
            let outward = normals.transform_vector3(normal).normalize_or_zero();
            let anchor = wall.transform_point3(normal * half);
            let gap = (centre - anchor).dot(outward);
            let across = (local * (Vec3::ONE - normal.abs())).abs() - half;
            if outward.dot(facing) < DECAL_FACING || gap.abs() > DECAL_REACH || across.max_element() > DECAL_SLACK {
                return None;
            }
            let lay = |corner: Vec3| {
                let point = placement.transform_point3(corner);
                inverse.transform_point3(point - outward * ((point - anchor).dot(outward) - DECAL_LIFT))
            };
            Some(DecalFit {
                face,
                gap:  gap.abs(),
                mesh: quad(decal, lay, normal),
            })
        })
        .min_by(|a, b| a.gap.total_cmp(&b.gap))
}

fn quad(decal: &Decal, place: impl Fn(Vec3) -> Vec3, normal: Vec3) -> Mesh<Vertex> {
    let half = Vec2::new(decal.width, decal.height) * 0.5;
    let corner = |x: f32, y: f32| Vertex {
        position: place(Vec3::new(x * half.x, y * half.y, 0.0)),
        normal,
        texcoord: Vec2::new(x * 0.5 + 0.5, 0.5 - y * 0.5),
        lightmap: Vec2::ZERO,
    };
    Mesh {
        vertices: vec![corner(-1.0, -1.0), corner(1.0, -1.0), corner(1.0, 1.0), corner(-1.0, 1.0)],
        indices:  vec![0, 1, 2, 0, 2, 3],
    }
}
