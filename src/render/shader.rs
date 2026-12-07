use std::borrow::Cow;

use super::types::*;

pub fn compose(label: &'static str, parts: &[&str]) -> ShaderModuleDescriptor<'static> {
    ShaderModuleDescriptor {
        label:  Some(label),
        source: ShaderSource::Wgsl(Cow::Owned(parts.join("\n"))),
    }
}
