#![allow(clippy::disallowed_methods, reason = "build scripts are exempt")]

// PARAIGE PATCH (see PARAIGE_PATCH.md): the shaders are compiled at run time, from the source
// embedded in the binary (`directx_renderer.rs`, `shader_resources`); nothing to do here.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
}
