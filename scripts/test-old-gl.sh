#!/usr/bin/env bash
# Runs the renderer's tests on Mesa dressed up as an OpenGL 4.0 and a 3.3
# driver without compute shaders, like Intel HD Graphics of 2012-2013 on
# Windows, and on current OpenGL. Linux with Mesa only.
set -euo pipefail
cd "$(dirname "$0")/.."

off="-GL_ARB_compute_shader -GL_ARB_shader_storage_buffer_object -GL_ARB_shading_language_420pack"
off+=" -GL_ARB_multi_draw_indirect -GL_ARB_buffer_storage -GL_ARB_shader_image_load_store"
off+=" -GL_ARB_base_instance -GL_ARB_shader_draw_parameters"

export WGPU_BACKEND=gl
echo "== current OpenGL"
cargo test --locked -p rgx-gfx
for v in 4.0 3.3; do
    echo "== OpenGL $v"
    MESA_GL_VERSION_OVERRIDE=$v MESA_GLSL_VERSION_OVERRIDE=${v/./}0 MESA_EXTENSION_OVERRIDE=$off \
        cargo test --locked -p rgx-gfx
done
