use wgpu::naga::{
    front::wgsl,
    valid::{Capabilities, ValidationFlags, Validator},
};
use xastge::render::{
    atmosphere::Sky,
    lighting::shadow_shader,
    material::{LitMaterial, Material, TerrainMaterial},
    temporal::Temporal,
    tonemap::Tonemap,
    types::{ShaderModuleDescriptor, ShaderSource},
};

fn validate(descriptor: ShaderModuleDescriptor<'static>) {
    let label = descriptor.label.unwrap_or("Unnamed");
    let ShaderSource::Wgsl(source) = descriptor.source else {
        panic!("{label} is not WGSL");
    };
    let module = wgsl::parse_str(&source).unwrap_or_else(|e| panic!("{label}:\n{}", e.emit_to_string(&source)));
    Validator::new(ValidationFlags::all(), Capabilities::PUSH_CONSTANT)
        .validate(&module)
        .unwrap_or_else(|e| panic!("{label}:\n{}", e.emit_to_string(&source)));
}

#[test]
fn lit_material_shader_is_valid() {
    validate(LitMaterial::shader());
}

#[test]
fn terrain_material_shader_is_valid() {
    validate(TerrainMaterial::shader());
}

#[test]
fn shadow_shader_is_valid() {
    validate(shadow_shader());
}

#[test]
fn sky_shaders_are_valid() {
    validate(Sky::view_shader());
    validate(Sky::environment_shader());
    validate(Sky::draw_shader());
}

#[test]
fn tonemap_shader_is_valid() {
    validate(Tonemap::shader());
}

#[test]
fn temporal_shaders_are_valid() {
    validate(Temporal::motion_shader());
    validate(Temporal::resolve_shader());
}
