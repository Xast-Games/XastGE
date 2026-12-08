use glam::{Vec2, Vec3};
use xastge::{
    mesh::{Mesh, Vertex},
    unwrap::{UNWRAP_PADDING, UNWRAP_TEXELS_PER_METRE, unwrap},
};

#[test]
fn boxes_unwrap_into_one_atlas() {
    let block = Mesh::cuboid_faces(Vec3::new(2.0, 1.0, 0.5), [true; 6]);
    let unwrapped = unwrap(&block, UNWRAP_TEXELS_PER_METRE, UNWRAP_PADDING).expect("A box unwraps");

    assert!(unwrapped.size.x > 0 && unwrapped.size.y > 0);
    assert_eq!(unwrapped.mesh.indices.len(), block.indices.len());
    for vertex in &unwrapped.mesh.vertices {
        assert!(vertex.lightmap.cmpge(Vec2::ZERO).all() && vertex.lightmap.cmple(Vec2::ONE).all(), "{}", vertex.lightmap);
        assert!(block.vertices.iter().any(|source| source.position == vertex.position && source.normal == vertex.normal));
    }
}

#[test]
fn denser_texels_make_bigger_atlases() {
    let block = Mesh::cuboid_faces(Vec3::ONE, [true; 6]);
    let coarse = unwrap(&block, 10.0, UNWRAP_PADDING).expect("A box unwraps");
    let fine = unwrap(&block, 20.0, UNWRAP_PADDING).expect("A box unwraps");

    assert!(fine.size.element_product() > 2 * coarse.size.element_product(), "{} vs {}", fine.size, coarse.size);
}

#[test]
fn broken_meshes_do_not_unwrap() {
    let broken = Mesh::<Vertex> { vertices: Vec::new(), indices: vec![0, 1] };

    assert!(unwrap(&broken, UNWRAP_TEXELS_PER_METRE, UNWRAP_PADDING).is_err());
}
