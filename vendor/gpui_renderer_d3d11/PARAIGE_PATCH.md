# Patched copy of gpui_renderer_d3d11 0.3.0

Used through `[patch.crates-io]` in `paraige-rs/Cargo.toml`. Lets Paraige be built **for Windows from
macOS** (`build.sh`, cargo-zigbuild). Remove this folder and its patch line if Paraige is ever built for
Windows on Windows only (CI on a Windows machine), or if upstream compiles the shaders without `fxc.exe`.

Until gpui-kit 0.13 the same patch was applied to `gpui-pre-windows`; since gpui-kit 1.0 (official GPUI
0.3.0) the Direct3D renderer is this crate.

## Change: shaders compiled at run time, in every build

Upstream compiles the HLSL shaders (`src/shaders.hlsl`) in `build.rs` with `fxc.exe` and embeds the
`.cso` files with `include_bytes!`. `fxc.exe` only runs on Windows: built from a Mac, a release build
panics (or needs `GPUI_SHADERS_DIR`, `.cso` files produced on a Windows machine), and a debug build gets
empty placeholders and cannot render.

The patch:

- `src/directx_renderer.rs`, module `shader_resources` (marked `PARAIGE PATCH`): `shader_bytes` compiles
  the requested shader with `D3DCompile` (in `d3dcompiler_47.dll`, part of Windows 10/11) from the source
  embedded with `include_str!`, the first time it is needed, and keeps it for the life of the process.
  Debug builds use `D3DCOMPILE_DEBUG | D3DCOMPILE_SKIP_OPTIMIZATION`, release builds
  `D3DCOMPILE_OPTIMIZATION_LEVEL3` (upstream's `/Od /Zi` and `/O3`).
- `Cargo.toml`: the `Win32_Graphics_Direct3D_Fxc` feature of `windows`, for `D3DCompile`.
- `build.rs`: does nothing any more.

Cost: the 16 shaders are compiled once at start (a fraction of a second).

When updating gpui_renderer_d3d11: copy the new version here, then apply the same change again (only
`shader_bytes` and its macro are replaced).
