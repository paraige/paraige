# Patched copy of gpui-pre-windows 0.3.15

Used through `[patch.crates-io]` in `paraige-rs/Cargo.toml`. Lets Paraige be built **for Windows from
macOS** (`build.sh`, cargo-zigbuild). Remove this folder and its patch line if Paraige is ever built for
Windows on Windows only (CI on a Windows machine), or if upstream offers the same fallback.

## Change: shaders compiled at run time, in every build

Upstream compiles the HLSL shaders (`src/shaders.hlsl`, which includes `src/alpha_correction.hlsl`) in
`build.rs` with `fxc.exe` for release builds, and includes the bytes with
`include!(concat!(env!("OUT_DIR"), "/shaders_bytes.rs"))`. That code only runs when the **build machine**
is Windows: built from a Mac, `shaders_bytes.rs` is never written and the release build fails. There is no
`fxc` for macOS (the shaders target Shader Model 4.1, which DXC cannot produce).

The patch:

- `src/directx_renderer.rs`, module `shader_resources` (marked `PARAIGE PATCH`): the shaders are always
  compiled when the renderer starts, with `D3DCompile` (in `d3dcompiler_47.dll`, part of Windows 10/11),
  from the source embedded with `include_str!`, `alpha_correction.hlsl` inlined in place of its
  `#include`. Debug builds keep upstream's flags (`D3DCOMPILE_DEBUG | D3DCOMPILE_SKIP_OPTIMIZATION`);
  release builds use `D3DCOMPILE_OPTIMIZATION_LEVEL3`. Upstream's debug path read the shader file from the
  build machine's path (`CARGO_MANIFEST_DIR`), which does not exist on a user's computer.
- `build.rs`: does nothing any more.

Cost: the 16 shaders are compiled once at start (a fraction of a second). Not tested on a real Windows
machine yet (2026-12-03): first thing to check when trying the Windows build.

When updating gpui-pre: copy the new version here, then apply the same change again (the module is small).
