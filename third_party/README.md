# Patched dependencies

Copies of `wgpu-hal` 22.0.0 and `naga` 22.1.0 (MIT or Apache-2.0) with fixes
for OpenGL drivers older than 4.2, such as Intel HD Graphics of 2012-2013 on
Windows, which has neither a DirectX 12 nor a Vulkan driver. Each change is
marked `rgx:` in the source.

- `wgpu-hal/src/gles/device.rs`: textures were allocated `width` x `width`
  instead of `width` x `height`.
- `wgpu-hal/src/gles/adapter.rs`: shader bindings were taken to be in the
  shader whenever compute was supported, even where GLSL is too old for them.
- `naga/src/back/glsl/mod.rs`: uniform blocks had no `std140` layout below
  GLSL 4.20, so uniforms could be read from the wrong places.

The first and last are fixed in later wgpu releases. Drop this folder and the
`[patch.crates-io]` section when upgrading wgpu.
