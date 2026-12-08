use std::{
    ffi::{CStr, c_char, c_void},
    mem::MaybeUninit,
    slice,
    sync::Arc,
};

use flecs_ecs::macros::Component;
use glam::{UVec2, Vec2, Vec3};

use crate::mesh::{Mesh, Vertex};

pub const UNWRAP_TEXELS_PER_METRE: f32 = 10.0;
pub const UNWRAP_PADDING: u32 = 2;

#[derive(Debug, Clone)]
pub struct Unwrapped {
    pub mesh: Mesh<Vertex>,
    pub size: UVec2,
}

#[derive(Component, Debug, Clone)]
pub struct LightmapMesh {
    pub unwrapped: Arc<Unwrapped>,
    pub albedo: Vec3,
}

pub fn unwrap(mesh: &Mesh<Vertex>, texels_per_unit: f32, padding: u32) -> Result<Unwrapped, String> {
    if mesh.indices.is_empty() || mesh.indices.len() % 3 != 0 {
        return Err("Mesh has no whole triangles to unwrap".to_owned());
    }
    let positions: Vec<f32> = mesh.vertices.iter().flat_map(|vertex| vertex.position.to_array()).collect();
    let normals: Vec<f32> = mesh.vertices.iter().flat_map(|vertex| vertex.normal.to_array()).collect();

    unsafe {
        let atlas = Atlas { raw: xatlasCreate() };

        let mut decl = init(xatlasMeshDeclInit);
        decl.vertex_position_data = positions.as_ptr().cast();
        decl.vertex_position_stride = 12;
        decl.vertex_normal_data = normals.as_ptr().cast();
        decl.vertex_normal_stride = 12;
        decl.vertex_count = mesh.vertices.len() as u32;
        decl.index_data = mesh.indices.as_ptr().cast();
        decl.index_count = mesh.indices.len() as u32;
        decl.index_format = INDEX_FORMAT_UINT32;
        let error = xatlasAddMesh(atlas.raw, &decl, 1);
        if error != ADD_MESH_SUCCESS {
            return Err(CStr::from_ptr(xatlasAddMeshErrorString(error)).to_string_lossy().into_owned());
        }

        let charts = init(xatlasChartOptionsInit);
        let mut pack = init(xatlasPackOptionsInit);
        pack.texels_per_unit = texels_per_unit;
        pack.padding = padding;
        pack.bilinear = true;
        xatlasGenerate(atlas.raw, &charts, &pack);

        let result = &*atlas.raw;
        if result.mesh_count != 1 || result.meshes.is_null() || result.width == 0 || result.height == 0 {
            return Err("xatlas produced no atlas".to_owned());
        }
        let size = UVec2::new(result.width, result.height);
        let output = &*result.meshes;
        let vertices = slice::from_raw_parts(output.vertex_array, output.vertex_count as usize)
            .iter()
            .map(|vertex| Vertex {
                lightmap: Vec2::from_array(vertex.uv) / size.as_vec2(),
                ..mesh.vertices[vertex.xref as usize]
            })
            .collect();
        let indices = slice::from_raw_parts(output.index_array, output.index_count as usize).to_vec();

        Ok(Unwrapped {
            mesh: Mesh { vertices, indices },
            size,
        })
    }
}

unsafe fn init<T>(initialise: unsafe extern "C" fn(*mut T)) -> T {
    let mut value = MaybeUninit::<T>::uninit();
    unsafe {
        initialise(value.as_mut_ptr());
        value.assume_init()
    }
}

struct Atlas {
    raw: *mut XatlasAtlas,
}

impl Drop for Atlas {
    fn drop(&mut self) {
        unsafe { xatlasDestroy(self.raw) }
    }
}

const ADD_MESH_SUCCESS: u32 = 0;
const INDEX_FORMAT_UINT32: u32 = 1;

#[repr(C)]
#[allow(dead_code)]
struct XatlasChart {
    face_array: *mut u32,
    atlas_index: u32,
    face_count: u32,
    kind: u32,
    material: u32,
}

#[repr(C)]
#[allow(dead_code)]
struct XatlasVertex {
    atlas_index: i32,
    chart_index: i32,
    uv: [f32; 2],
    xref: u32,
}

#[repr(C)]
#[allow(dead_code)]
struct XatlasMesh {
    chart_array: *mut XatlasChart,
    index_array: *mut u32,
    vertex_array: *mut XatlasVertex,
    chart_count: u32,
    index_count: u32,
    vertex_count: u32,
}

#[repr(C)]
#[allow(dead_code)]
struct XatlasAtlas {
    image: *mut u32,
    meshes: *mut XatlasMesh,
    utilization: *mut f32,
    width: u32,
    height: u32,
    atlas_count: u32,
    chart_count: u32,
    mesh_count: u32,
    texels_per_unit: f32,
}

#[repr(C)]
#[allow(dead_code)]
struct XatlasMeshDecl {
    vertex_position_data: *const c_void,
    vertex_normal_data: *const c_void,
    vertex_uv_data: *const c_void,
    index_data: *const c_void,
    face_ignore_data: *const bool,
    face_material_data: *const u32,
    face_vertex_count: *const u8,
    vertex_count: u32,
    vertex_position_stride: u32,
    vertex_normal_stride: u32,
    vertex_uv_stride: u32,
    index_count: u32,
    index_offset: i32,
    face_count: u32,
    index_format: u32,
    epsilon: f32,
}

type ParameterizeFunc = unsafe extern "C" fn(*const f32, *mut f32, u32, *const u32, u32);

#[repr(C)]
#[allow(dead_code)]
struct XatlasChartOptions {
    param_func: Option<ParameterizeFunc>,
    max_chart_area: f32,
    max_boundary_length: f32,
    normal_deviation_weight: f32,
    roundness_weight: f32,
    straightness_weight: f32,
    normal_seam_weight: f32,
    texture_seam_weight: f32,
    max_cost: f32,
    max_iterations: u32,
    use_input_mesh_uvs: bool,
    fix_winding: bool,
}

#[repr(C)]
#[allow(dead_code)]
struct XatlasPackOptions {
    max_chart_size: u32,
    padding: u32,
    texels_per_unit: f32,
    resolution: u32,
    bilinear: bool,
    block_align: bool,
    brute_force: bool,
    create_image: bool,
    rotate_charts_to_axis: bool,
    rotate_charts: bool,
}

unsafe extern "C" {
    fn xatlasCreate() -> *mut XatlasAtlas;
    fn xatlasDestroy(atlas: *mut XatlasAtlas);
    fn xatlasAddMesh(atlas: *mut XatlasAtlas, decl: *const XatlasMeshDecl, mesh_count_hint: u32) -> u32;
    fn xatlasGenerate(atlas: *mut XatlasAtlas, charts: *const XatlasChartOptions, pack: *const XatlasPackOptions);
    fn xatlasAddMeshErrorString(error: u32) -> *const c_char;
    fn xatlasMeshDeclInit(decl: *mut XatlasMeshDecl);
    fn xatlasChartOptionsInit(options: *mut XatlasChartOptions);
    fn xatlasPackOptionsInit(options: *mut XatlasPackOptions);
}
