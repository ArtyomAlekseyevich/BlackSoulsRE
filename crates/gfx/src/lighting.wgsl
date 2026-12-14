// Dynamic lighting, drawn in these steps when a frame has a Lighting command:
//
// 1. `sdf_*`: signed distance fields of the occluders at logical resolution
//    (min-blended boxes, each drawn only near itself): green holds the
//    walls, red the parts of them that are faces (the rest are tops).
// 2. `light_*`: each light additively into two half-float maps: the light
//    on surfaces and the light in the air, with the direction the light
//    comes from in their alpha channels. `pane_*` adds the glow of a
//    window's glass from its mask texture, and `cast_*` takes a light away
//    again in a soft contact shadow under each character's feet.
// 3. `bounce_*`: light times surface colour at a quarter of logical
//    resolution, spread widely with walls blocking it, added to the light
//    map as indirect light. It is worked out over the screen and a margin
//    around it, where the lights are drawn a second time at that low
//    resolution, so what a spot gets does not change as the view scrolls.
// 4. `bloom_*`: the over-bright part of the lit image, blurred over a chain
//    of halved targets.
// 5. `apply_fs`: the lit, graded image written back over the scene.
//
// `shade` is the one place the lit colour of a pixel is worked out; bloom
// and the final pass both call it.

struct Globals {
    size: vec4<f32>,    // logical width, height, shadow reach, distance-field range
    ambient: vec4<f32>, // ambient rgb, glow strength
    dest: vec4<f32>,    // output width, height, unused, time in frames
    field: vec4<f32>,   // distance-field margin, has occluders, number of walls, number of faces
    fx: vec4<f32>,      // bounce, bloom, relief, contact
    grade: vec4<f32>,   // exposure, saturation, contrast, unused
    clip: vec4<f32>,    // lit area in logical pixels: x0, y0, x1, y1
    sun: vec4<f32>,     // the light of all suns in full sunlight, rgb
    // The margin around the screen that this pass draws lights into, the
    // margin the bounce covers, unused, unused.
    wide: vec4<f32>,
    bounds: vec4<f32>,  // the map on screen: x0, y0, x1, y1
    amb: vec4<f32>,     // cloud shadow strength, motes (0 none, 1 pollen, 2 fireflies), wind, unused
    origin: vec4<f32>,  // the map's top-left corner on screen (logical pixels), unused, unused
    fog: vec4<f32>,     // fog colour rgb, density (0 = no fog)
    fog2: vec4<f32>,    // fog billow scale, drift speed, height of the top layer (px), glow
};

@group(0) @binding(0) var<uniform> g: Globals;
@group(1) @binding(0) var field_tex: texture_2d<f32>;
@group(1) @binding(1) var map_tex: texture_2d<f32>;
@group(1) @binding(2) var air_tex: texture_2d<f32>;
@group(1) @binding(3) var scene_tex: texture_2d<f32>;
// Whatever the pass at hand reads besides those: bounce or bloom.
@group(1) @binding(4) var aux_tex: texture_2d<f32>;
@group(1) @binding(5) var samp: sampler;
// The mask of the window pane being drawn.
@group(2) @binding(0) var pane_tex: texture_2d<f32>;
@group(2) @binding(1) var pane_samp: sampler;

const LUMA: vec3<f32> = vec3<f32>(0.299, 0.587, 0.114);
// Logical pixels per bounce texel.
const CELL: f32 = 4.0;
// How much of a wall's lower edge is taken to be its face.
const FACE: f32 = 32.0;
// A face takes the light that reaches the floor this far in front of it,
// so light that only grazes its plane still catches it.
const FOOT: f32 = 8.0;

fn to_clip(p: vec2<f32>) -> vec4<f32> {
    let uv = (p + vec2<f32>(g.wide.x)) / (g.size.xy + vec2<f32>(2.0 * g.wide.x));
    return vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
}

fn corner(i: u32) -> vec2<f32> {
    // Two triangles: (0,0) (1,0) (0,1) / (0,1) (1,0) (1,1).
    var c = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0),
        vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0),
    );
    return c[i];
}

fn hash(p: vec2<f32>) -> f32 {
    let q = fract(p * vec2<f32>(0.1031, 0.1030));
    let r = q + dot(q, q.yx + 33.33);
    return fract((r.x + r.y) * r.x);
}

fn vnoise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = hash(i);
    let b = hash(i + vec2<f32>(1.0, 0.0));
    let c = hash(i + vec2<f32>(0.0, 1.0));
    let d = hash(i + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

// Seconds of game time.
fn seconds() -> f32 {
    return (g.dest.w / 60.0) % 3600.0;
}

// How much of the sun a cloud takes away at map point `w`, 0..1: soft-edged
// blobs a few screens across, drifting with the wind.
fn cloud(w: vec2<f32>) -> f32 {
    let t = seconds();
    let drift = vec2<f32>(9.0, 3.5) * t * (0.4 + g.amb.z);
    let q = (w - drift) * 0.0035;
    let n = vnoise(q) * 0.62 + vnoise(q * 2.3 + 5.1) * 0.28 + vnoise(q * 5.1 + 9.7) * 0.1;
    return smoothstep(0.52, 0.72, n);
}

// Specks in the air at map point `w` (logical pixels), as light to add:
// pollen glinting where the sun falls (`sunlit` is the light there), or
// fireflies, which glow on their own.
fn motes(w: vec2<f32>, sunlit: f32) -> vec3<f32> {
    let t = seconds();
    if (g.amb.y > 1.5) {
        // Fireflies: one per 80 px cell at most, wandering slowly, each
        // pulsing on and off at its own pace.
        let cell = 80.0;
        var sum = vec3<f32>(0.0);
        let base = floor(w / cell);
        for (var dy = -1; dy <= 1; dy = dy + 1) {
            for (var dx = -1; dx <= 1; dx = dx + 1) {
                let c = base + vec2<f32>(f32(dx), f32(dy));
                let h = hash(c * 1.37 + 3.1);
                if (h < 0.45) {
                    continue;
                }
                let h2 = hash(c + 11.7);
                let at = (c + vec2<f32>(0.5)) * cell
                    + vec2<f32>(sin(t * 0.31 + h * 17.0), cos(t * 0.27 + h2 * 13.0)) * cell * 0.38
                    + vec2<f32>(sin(t * 1.3 + h2 * 9.0), cos(t * 1.1 + h * 7.0)) * 4.0;
                let on = smoothstep(0.35, 1.0, sin(t * (0.6 + h2) + h * 31.0));
                let d = length(w - at);
                let core = 1.0 - smoothstep(0.4, 1.6, d);
                let halo = exp(-d * d / 60.0) * 0.55;
                sum = sum + vec3<f32>(0.75, 1.0, 0.35) * (core * 1.8 + halo) * on;
            }
        }
        return sum;
    }
    if (g.amb.y > 0.5) {
        // Pollen: tiny specks drifting with the wind, glinting in the sun.
        let cell = 26.0;
        let drift = vec2<f32>(11.0, -3.0) * t * (0.4 + g.amb.z);
        let p = w - drift;
        let c = floor(p / cell);
        let h = hash(c * 1.91 + 7.3);
        if (h < 0.4) {
            return vec3<f32>(0.0);
        }
        let h2 = hash(c + 2.9);
        let at = (c + vec2<f32>(0.2 + 0.6 * h, 0.2 + 0.6 * h2)) * cell
            + vec2<f32>(sin(t * 1.7 + h * 20.0), sin(t * 1.3 + h2 * 20.0)) * 3.0;
        let d = length(p - at);
        let twinkle = 0.55 + 0.45 * sin(t * 3.0 + h2 * 40.0);
        let speck = (1.0 - smoothstep(0.5, 1.3, d)) * twinkle;
        return vec3<f32>(1.0, 0.95, 0.75) * speck * 0.8 * smoothstep(0.08, 0.5, sunlit);
    }
    return vec3<f32>(0.0);
}

// A triangle covering the target; `n` is the instance index, which passes
// use as a small integer parameter.
struct Full {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) n: u32,
};

@vertex
fn full_vs(@builtin(vertex_index) i: u32, @builtin(instance_index) n: u32) -> Full {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var o: Full;
    o.clip = vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
    o.uv = vec2<f32>(p.x, 1.0 - p.y);
    o.n = n;
    return o;
}

// ---- 1. occluder distance field -------------------------------------------

struct SdfOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) p: vec2<f32>,
    @location(1) @interpolate(flat) rect: vec4<f32>,
    @location(2) @interpolate(flat) wall: f32,
};

@vertex
fn sdf_vs(@builtin(vertex_index) i: u32, @builtin(instance_index) n: u32, @location(0) rect: vec4<f32>) -> SdfOut {
    let m = g.size.w;
    let lo = rect.xy - vec2<f32>(m);
    let hi = rect.xy + rect.zw + vec2<f32>(m);
    let p = mix(lo, hi, corner(i));
    // The field reaches `margin` pixels past every edge of the screen.
    let uv = (p + vec2<f32>(g.field.x)) / (g.size.xy + vec2<f32>(2.0 * g.field.x));
    var o: SdfOut;
    o.clip = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    o.p = p;
    o.rect = rect;
    // Walls come first in the buffer, their faces after them.
    o.wall = select(0.0, 1.0, f32(n) < g.field.z);
    return o;
}

@fragment
fn sdf_fs(v: SdfOut) -> @location(0) vec4<f32> {
    let d = box(v.p, v.rect);
    return vec4<f32>(select(d, g.size.w, v.wall > 0.5), select(g.size.w, d, v.wall > 0.5), 0.0, 1.0);
}

// Signed distance from `p` to the rectangle x, y, w, h; negative inside.
fn box(p: vec2<f32>, rect: vec4<f32>) -> f32 {
    let half = rect.zw * 0.5;
    let q = abs(p - (rect.xy + half)) - half;
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0);
}

// Distance to the nearest wall face (x) and the nearest wall (y); negative
// inside.
fn field(p: vec2<f32>) -> vec2<f32> {
    if (g.field.y < 0.5) {
        return vec2<f32>(g.size.w);
    }
    let uv = (p + vec2<f32>(g.field.x)) / (g.size.xy + vec2<f32>(2.0 * g.field.x));
    if (any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0))) {
        return vec2<f32>(g.size.w);
    }
    return textureSampleLevel(field_tex, samp, uv, 0.0).rg;
}

// ---- 2. lights ------------------------------------------------------------

struct LightIn {
    @location(0) a: vec4<f32>, // x, y, radius, intensity
    @location(1) b: vec4<f32>, // r, g, b, falloff
    // Point: cone direction x, y, cos of outer edge, cos of inner edge.
    // Shaft: travel direction x, y, half width, spread. Sun: travel direction.
    @location(2) c: vec4<f32>,
    @location(3) d: vec4<f32>, // casts shadows, source size, kind (0 point, 1 shaft, 2 sun), height
    @location(4) e: vec4<f32>, // the area it can light: x0, y0, x1, y1
    @location(5) f: vec4<f32>, // shaft: pane height, pane rise, pane width, whether a mask shapes the pane
};

struct LightOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) p: vec2<f32>,
    @location(1) @interpolate(flat) a: vec4<f32>,
    @location(2) @interpolate(flat) b: vec4<f32>,
    @location(3) @interpolate(flat) c: vec4<f32>,
    @location(4) @interpolate(flat) d: vec4<f32>,
    @location(5) @interpolate(flat) f: vec4<f32>,
    // Where a point light's shadows are cast from.
    @location(6) @interpolate(flat) source: vec2<f32>,
};

// A light inside a wall (a torch hung on it) shines out of it, as if it
// stood in front of the nearest face, clear of it by its own size. The
// nearest way out is looked for in eight directions, down first, since the
// face a torch hangs on is the wall's lower edge.
fn light_source(l: vec2<f32>, size: f32) -> vec2<f32> {
    let inside = field(l).y;
    if (inside >= 0.0) {
        return l;
    }
    var dirs = array<vec2<f32>, 8>(
        vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), vec2<f32>(-1.0, 0.0), vec2<f32>(0.0, -1.0),
        vec2<f32>(0.7071, 0.7071), vec2<f32>(-0.7071, 0.7071), vec2<f32>(0.7071, -0.7071), vec2<f32>(-0.7071, -0.7071),
    );
    var best = 1000.0;
    var out = l;
    for (var i = 0; i < 8; i = i + 1) {
        let depth = wall_exit(l, inside, dirs[i], 80.0);
        if (depth >= 0.0 && depth < best - 0.5) {
            best = depth;
            out = l + dirs[i] * (depth + size + 2.0);
        }
    }
    return out;
}

// Where a light's shadows are cast from (x, y), and whether it casts any.
fn light_origin(l: LightIn) -> vec3<f32> {
    if (l.d.z < 0.5 && l.d.x > 0.5) {
        let inside = field(l.a.xy).y;
        if (inside < 0.0) {
            let part = face_at(l.a.xy, inside);
            if (part.depth < 0.0) {
                // A light on top of a wall (on a roof, a plateau) is above
                // everything that could shade it: it fades with distance
                // alone.
                return vec3<f32>(l.a.xy, 0.0);
            }
            if (g.field.w > 0.5) {
                // A light hung on a face known to be one shines from in
                // front of that face, however near another way out of the
                // wall is.
                return vec3<f32>(l.a.xy + vec2<f32>(0.0, part.depth + max(l.d.y, FOOT) + 2.0), 1.0);
            }
        }
        return vec3<f32>(light_source(l.a.xy, l.d.y), 1.0);
    }
    return vec3<f32>(l.a.xy, l.d.x);
}

@vertex
fn light_vs(@builtin(vertex_index) i: u32, l: LightIn) -> LightOut {
    let p = mix(l.e.xy, l.e.zw, corner(i));
    let origin = light_origin(l);
    var o: LightOut;
    o.source = origin.xy;
    o.clip = to_clip(p);
    o.p = p;
    o.a = l.a;
    o.b = l.b;
    o.c = l.c;
    o.d = vec4<f32>(origin.z, l.d.yzw);
    o.f = l.f;
    return o;
}

// Must match `scene::attenuation`.
fn attenuation(t: f32, falloff: f32) -> f32 {
    if (t >= 1.0) {
        return 0.0;
    }
    let w = 1.0 - t * t;
    return pow(w * w, max(falloff, 0.05));
}

// For a pixel inside a wall (`inside` is the field there): how far along
// `dir` the wall's edge is, or -1 if that is further than `limit`.
fn wall_exit(p: vec2<f32>, inside: f32, dir: vec2<f32>, limit: f32) -> f32 {
    var t = 0.0;
    var h = inside;
    for (var i = 0; i < 40; i = i + 1) {
        t = t + max(-h, 2.0);
        if (t > limit) {
            return -1.0;
        }
        h = field(p + dir * t).y;
        // Clearly outside: where two rectangles of one wall meet, the
        // field touches zero without there being a way out.
        if (h > 0.6) {
            return t - h;
        }
    }
    return -1.0;
}

// What part of a wall a pixel inside it is.
struct Face {
    // On a face: how far below the pixel the floor at the wall's foot is.
    // On a top: -1.
    depth: f32,
    // 0 on a face, 1 on a top, between the two where they meet.
    top: f32,
};

// Walls are seen from above: a wall's top faces the camera, its face is
// the front that comes down to the floor. Which is which comes with the
// walls when the map knows it; otherwise the strip along a wall's lower
// edge is taken to be its face. `inside` is the field at `p`.
fn face_at(p: vec2<f32>, inside: f32) -> Face {
    var f: Face;
    f.depth = -1.0;
    f.top = 1.0;
    if (g.field.w > 0.5) {
        let d = field(p).x;
        if (d < 0.0) {
            // Faces are a few tiles tall at most.
            f.depth = wall_exit(p, inside, vec2<f32>(0.0, 1.0), 168.0);
            if (f.depth >= 0.0) {
                // Blend into the top only along the face's upper edge,
                // where the top is just above; at its sides and its foot
                // the face stays a face.
                let up = field(p - vec2<f32>(0.0, 3.0));
                let top_above = up.x >= 0.0 && up.y < 0.0;
                f.top = select(0.0, smoothstep(-2.0, 0.0, d), top_above);
            }
        }
        return f;
    }
    // A gap in a roof less than a tile or so deep is not floor, and what
    // is above it not a face.
    let depth = wall_exit(p, inside, vec2<f32>(0.0, 1.0), FACE + 8.0);
    if (depth >= 0.0 && field(p + vec2<f32>(0.0, depth + 40.0)).y >= 0.6) {
        f.depth = depth;
        f.top = smoothstep(FACE - 2.0, FACE + 6.0, depth);
    }
    return f;
}

// Where the shadow on a pixel is judged from.
struct Start {
    p: vec2<f32>,
    // How much of the pixel is lit whatever stands in the way.
    lit: f32,
};

// A wall's top stays lit; its face is lit like the floor just in front of
// its foot.
fn shadow_start(p: vec2<f32>) -> Start {
    let inside = field(p).y;
    var s: Start;
    s.p = p;
    s.lit = 0.0;
    if (inside < 0.0) {
        let f = face_at(p, inside);
        s.lit = f.top;
        if (f.depth >= 0.0) {
            s.p = p + vec2<f32>(0.0, f.depth + FOOT);
        }
    }
    return s;
}

// How much of a light of radius `size` shining from `l` reaches `p`, 0..1.
fn shadow(p: vec2<f32>, l: vec2<f32>, size: f32) -> f32 {
    let s = shadow_start(p);
    if (s.lit >= 1.0) {
        return 1.0;
    }
    let to = l - s.p;
    let dist = length(to);
    if (dist < 1.0) {
        return 1.0;
    }
    let dir = to / dist;
    // Nothing within the source itself shades it. A shadow cut short by
    // the shadow length fades out over its far part.
    let reach = min(dist * g.size.z, dist - 1.0 - size);
    let cut = select(0.0, 1.0, dist * g.size.z < dist - 1.0 - size);
    var t = 1.0;
    var res = 1.0;
    for (var i = 0; i < 40; i = i + 1) {
        if (t >= reach) {
            break;
        }
        let h = field(s.p + dir * t).y;
        // The gap seen from `p` compared with the light's apparent size.
        let fade = cut * clamp(t / reach * 2.5 - 1.5, 0.0, 1.0);
        res = min(res, max(h, 0.0) * dist / (max(size, 0.5) * t) + fade);
        if (res <= 0.0) {
            res = 0.0;
            break;
        }
        t = t + clamp(h, 1.0, 24.0);
    }
    return mix(smoothstep(0.0, 1.0, res), 1.0, s.lit);
}

// How much light travelling along `dir` reaches `p`, looking `reach` pixels
// back along the rays. Shadow edges widen by `spread` per pixel behind the
// occluder; with `tip` 1 the shadow also fades out over its far half.
fn parallel_shadow(p: vec2<f32>, dir: vec2<f32>, reach: f32, spread: f32, tip: f32) -> f32 {
    let s = shadow_start(p);
    if (s.lit >= 1.0) {
        return 1.0;
    }
    var t = 1.0;
    var res = 1.0;
    for (var i = 0; i < 48; i = i + 1) {
        if (t >= reach) {
            break;
        }
        let h = field(s.p - dir * t).y;
        let fade = tip * clamp(t / reach * 2.0 - 1.0, 0.0, 1.0);
        res = min(res, max(h, 0.0) / (spread * t + 0.75) + fade);
        if (res <= 0.0) {
            res = 0.0;
            break;
        }
        t = t + clamp(h, 1.0, 24.0);
    }
    return mix(smoothstep(0.0, 1.0, res), 1.0, s.lit);
}

struct LightFrag {
    @location(0) map: vec4<f32>, // light on surfaces; alpha: where it comes from, x
    @location(1) air: vec4<f32>, // light in the air; alpha: where it comes from, y
};

// One light at a pixel.
struct Lit {
    k: f32,          // on surfaces
    haze: f32,       // in the air
    aim: vec2<f32>,  // see below
};

fn light_at(v: LightOut) -> Lit {
    let kind = v.d.z;
    let shadows = v.d.x > 0.5 && g.field.y > 0.5;
    var k = 0.0;
    var haze = 0.0;
    // Horizontal part of the unit vector from the surface to the source
    // (long for a low, raking light and short for a high one), times the
    // light that comes from there.
    var aim = vec2<f32>(0.0);
    if (kind < 0.5) {
        let center = v.a.xy;
        let off = v.p - center;
        let dist = length(off);
        let att = attenuation(dist / max(v.a.z, 0.001), v.b.w);
        if (att <= 0.0) {
            return Lit(0.0, 0.0, vec2<f32>(0.0));
        }
        k = att * v.a.w;
        if (v.c.z > -1.5 && dist > 0.001) {
            let cosang = dot(off / dist, v.c.xy);
            // Fades in over the first few pixels so the apex is not a hard point.
            let apex = smoothstep(0.0, 6.0, dist);
            k = k * mix(1.0, smoothstep(v.c.z, v.c.w, cosang), apex);
        }
        if (shadows && k > 0.0005) {
            k = k * shadow(v.p, v.source, v.d.y);
        }
        aim = -off / sqrt(dist * dist + v.d.w * v.d.w + 1.0) * k;
    } else if (kind < 1.5) {
        let dir = v.c.xy;
        let len = max(v.a.z, 1.0);
        let half_width = v.c.z;
        let o = v.p - v.a.xy;
        // The sill lies along the screen axis the rays cross most squarely.
        // `t` is how far a ray has travelled past it, `a` where along the
        // sill it entered.
        let flat_sill = abs(dir.y) >= abs(dir.x);
        var t = 0.0;
        var a = 0.0;
        var square = 1.0;
        if (flat_sill) {
            t = o.y / dir.y;
            a = o.x - max(t, 0.0) * dir.x;
            square = abs(dir.y);
        } else {
            t = o.x / dir.x;
            a = o.y - max(t, 0.0) * dir.y;
            square = abs(dir.x);
        }
        // Light through a window high in its wall comes down into the room
        // and lands further out the higher the window is: the patch starts
        // `gap` pixels past the sill. Nothing between the pane and there is
        // lit directly.
        let gap = min(v.f.y * 0.5, len * 0.5);
        let soft = 1.5 + v.c.w * max(t, 0.0);
        let across = smoothstep(-soft, soft, (half_width - abs(a)) * square);
        let edge = 1.25 + v.c.w * gap;
        var beam = 0.0;
        if (t > gap - edge) {
            beam = across * attenuation(max(t - gap, 0.0) / (len - gap), v.b.w) * smoothstep(gap - edge, gap + edge, t);
            if (shadows && beam > 0.0005 && t > 1.0) {
                // Back to the sill, stopping short of the wall the window
                // is in by the width of a shadow edge there, so that wall
                // does not shade the beam it lets in.
                let spread = max(v.c.w, 0.02);
                let own = max(-field(v.p - dir * t).y, 0.0);
                let reach = t - own - 1.0 - (spread * t + 0.75) / square;
                beam = beam * parallel_shadow(v.p, dir, reach, spread, 0.0);
            }
        }
        // Light through a window comes down into the room: it lands on
        // floors and wall faces, never on the top of a wall (that is
        // above the room, out of its reach), however it lines up on screen.
        var open = 1.0;
        let in_wall = field(v.p).y;
        if (in_wall < 0.0) {
            open = 1.0 - face_at(v.p, in_wall).top;
        }
        k = beam * open;
        // The pane itself, on the wall above the sill, when no mask gives
        // its shape.
        let glass = v.f.x;
        if (glass > 0.0 && v.f.w < 0.5) {
            let mid = vec2<f32>(0.0, -(v.f.y + glass * 0.5));
            let q = abs(o - mid) - vec2<f32>(half_width, glass * 0.5);
            k = max(k, clamp(0.5 - max(q.x, q.y), 0.0, 1.0));
        }
        // The air is lit along the beam, and faintly on its way from the
        // pane down to where the beam lands.
        haze = beam;
        if (t < gap + 12.0 && (t > 0.0 || flat_sill)) {
            let wide = smoothstep(-6.0, 6.0, (half_width - abs(a)) * square);
            var faint = 0.4 * wide * (1.0 - smoothstep(gap, gap + 12.0, t));
            if (flat_sill) {
                let top = -(v.f.y + glass);
                faint = faint * smoothstep(top - 3.0, top + 5.0, o.y);
            }
            haze = max(haze, faint);
        }
        k = k * v.a.w;
        haze = haze * v.a.w;
        aim = -dir * (len / sqrt(len * len + v.d.w * v.d.w + 1.0)) * k;
        // Besides the beam, the opening lets the sky's diffuse light into
        // the room: a broad glow into the half-space in front of the wall,
        // strongest at the sill and gone at nearly twice the beam's length.
        var normal = vec2<f32>(0.0, sign(dir.y));
        var along = vec2<f32>(1.0, 0.0);
        if (!flat_sill) {
            normal = vec2<f32>(sign(dir.x), 0.0);
            along = vec2<f32>(0.0, 1.0);
        }
        let nearest = v.a.xy + along * clamp(dot(o, along), -half_width, half_width);
        let away = v.p - nearest;
        let d = length(away);
        let front = dot(o, normal);
        var spill = attenuation(d / (len * 1.8), 2.0) * 0.36 * v.a.w;
        // Floor straight ahead of the opening sees more sky than floor
        // along the wall.
        spill = spill * smoothstep(-2.0, 4.0, front) * (0.4 + 0.6 * clamp(front / max(d, 1.0), 0.0, 1.0));
        if (shadows && spill > 0.0005) {
            // Seen from the sill, a source as wide as the opening.
            spill = spill * shadow(v.p, v.a.xy + normal * 4.0, max(half_width, 4.0));
        }
        if (flat_sill && front <= 0.0) {
            // The wall around the window catches a little of it too.
            let mid_w = vec2<f32>(0.0, -(v.f.y + glass) * 0.5);
            let q_w = abs(o - mid_w) - vec2<f32>(half_width, (v.f.y + glass) * 0.5);
            let d_w = length(max(q_w, vec2<f32>(0.0)));
            spill = attenuation(d_w / 72.0, 1.0) * 0.12 * v.a.w;
        }
        spill = spill * open;
        k = k + spill;
        aim = aim - away / sqrt(d * d + v.d.w * v.d.w + 1.0) * spill;
    } else {
        let dir = v.c.xy;
        let len = max(v.a.z, 1.0);
        k = v.a.w;
        if (shadows) {
            // Shade is still under the open sky, which gives it a good
            // part of the light the sun would.
            k = k * mix(0.42, 1.0, parallel_shadow(v.p, dir, len, max(v.d.y, 0.5) / 48.0, 1.0));
        }
        if (g.amb.x > 0.0) {
            k = k * (1.0 - g.amb.x * cloud(v.p - g.origin.xy));
        }
        aim = -dir * (len / sqrt(len * len + v.d.w * v.d.w + 1.0)) * k;
    }
    return Lit(k, haze, aim);
}

@fragment
fn light_fs(v: LightOut) -> LightFrag {
    let l = light_at(v);
    if (l.k <= 0.0 && l.haze <= 0.0) {
        discard;
    }
    let lum = dot(v.b.rgb, LUMA);
    var o: LightFrag;
    o.map = vec4<f32>(v.b.rgb * l.k, lum * l.aim.x);
    o.air = vec4<f32>(v.b.rgb * l.haze, lum * l.aim.y);
    return o;
}

// The glow of a window's glass: the mask stretched over the pane, lit like
// the pane of a shaft without one.
struct PaneIn {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(2) @interpolate(flat) light: vec4<f32>,
};

@vertex
fn pane_vs(@builtin(vertex_index) i: u32, l: LightIn) -> PaneIn {
    let c = corner(i);
    let lo = vec2<f32>(l.a.x - l.f.z * 0.5, l.a.y - l.f.y - l.f.x);
    var o: PaneIn;
    o.clip = to_clip(lo + c * vec2<f32>(l.f.z, l.f.x));
    o.uv = c;
    o.light = vec4<f32>(l.b.rgb * l.a.w, 0.0);
    return o;
}

@fragment
fn pane_fs(v: PaneIn) -> LightFrag {
    let m = textureSampleLevel(pane_tex, pane_samp, v.uv, 0.0).a;
    var o: LightFrag;
    o.map = vec4<f32>(v.light.rgb * m, 0.0);
    o.air = vec4<f32>(0.0);
    return o;
}

// A light on surfaces alone, for the low-resolution copy over the screen
// and its margin that the bounce reads.
@fragment
fn wide_fs(v: LightOut) -> @location(0) vec4<f32> {
    return vec4<f32>(v.b.rgb * light_at(v).k, 1.0);
}

// The shadow a character casts in one light: its picture laid on the ground
// from its feet, pointing away from the light. Where the shadow falls, that
// light is taken away again.
struct CastIn {
    @location(6) feet: vec4<f32>,  // feet x, y; width and height of the picture on screen
    @location(7) lay: vec4<f32>,   // from feet to the shadow's tip x, y; strength; unused
    @location(8) src: vec4<f32>,   // the picture in its texture: u, v, width, height
};

struct CastOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) p: vec2<f32>,
    @location(1) @interpolate(flat) a: vec4<f32>,
    @location(2) @interpolate(flat) b: vec4<f32>,
    @location(3) @interpolate(flat) c: vec4<f32>,
    @location(4) @interpolate(flat) d: vec4<f32>,
    @location(5) @interpolate(flat) f: vec4<f32>,
    @location(6) @interpolate(flat) source: vec2<f32>,
    @location(7) @interpolate(flat) feet: vec4<f32>,
    @location(8) @interpolate(flat) lay: vec4<f32>,
    @location(9) @interpolate(flat) src: vec4<f32>,
    // Across the picture (0..1 left to right) and along the shadow (0 at
    // the feet, 1 at the tip).
    @location(10) at: vec2<f32>,
};


// A character's shadow is a soft contact shadow: an ellipse on the ground
// under its feet, nudged a little away from the light. (Silhouettes laid
// out along the ground read as dark patches beside small sprites.)
fn contact_centre(k: CastIn) -> vec2<f32> {
    let len = length(k.lay.xy);
    let dir = select(vec2<f32>(0.0), k.lay.xy / max(len, 0.0001), len > 0.001);
    return k.feet.xy + vec2<f32>(0.0, -5.0) + dir * min(len * 0.12, 3.5);
}

fn contact_radii(k: CastIn) -> vec2<f32> {
    return vec2<f32>(max(k.feet.z * 0.4, 6.0), 4.0);
}

@vertex
fn cast_vs(@builtin(vertex_index) i: u32, l: LightIn, k: CastIn) -> CastOut {
    let at = mix(vec2<f32>(-1.3), vec2<f32>(1.3), corner(i));
    let p = contact_centre(k) + at * contact_radii(k);
    let origin = light_origin(l);
    var o: CastOut;
    o.clip = to_clip(p);
    o.p = p;
    o.a = l.a;
    o.b = l.b;
    o.c = l.c;
    o.d = vec4<f32>(origin.z, l.d.yzw);
    o.f = l.f;
    o.source = origin.xy;
    o.feet = k.feet;
    o.lay = k.lay;
    o.src = k.src;
    o.at = at;
    return o;
}

@fragment
fn cast_fs(v: CastOut) -> LightFrag {
    let r = length(v.at);
    var m = (1.0 - smoothstep(0.3, 1.2, r)) * v.lay.z * 0.9;
    if (m <= 0.002) {
        discard;
    }
    if (g.field.y > 0.5) {
        // It lies on the floor the caster stands on: not on walls, and
        // not beyond one.
        m = m * smoothstep(0.0, 1.5, field(v.p).y);
        let stand = v.feet.xy - vec2<f32>(0.0, 3.0);
        for (var i = 1; i < 5; i = i + 1) {
            m = m * step(0.0, field(mix(stand, v.p, f32(i) / 5.0)).y);
        }
    }
    var lv: LightOut;
    lv.p = v.p;
    lv.a = v.a;
    lv.b = v.b;
    lv.c = v.c;
    lv.d = v.d;
    lv.f = v.f;
    lv.source = v.source;
    let l = light_at(lv);
    if (v.d.z > 1.5) {
        // Right under the feet the sun and much of the open sky are
        // blocked; in shade, where only the sky's light is left, less so.
        let sky = 0.42 * v.a.w;
        let direct = clamp((l.k - sky) / max(v.a.w - sky, 0.0001), 0.0, 1.0);
        m = m * mix(0.3, 0.8, direct);
    }
    let lum = dot(v.b.rgb, LUMA);
    var o: LightFrag;
    o.map = vec4<f32>(v.b.rgb * l.k, lum * l.aim.x) * -m;
    o.air = vec4<f32>(0.0, 0.0, 0.0, lum * l.aim.y * -m);
    return o;
}

// ---- 3. bounce ------------------------------------------------------------

// 1 on open floor, 0 inside a wall.
fn open(p: vec2<f32>) -> f32 {
    return clamp(field(p).y + 0.5, 0.0, 1.0);
}

// How open the straight line from `a` to `b` is to light: 0 if a wall is in
// the way or `b` is inside one.
fn segment_open(a: vec2<f32>, b: vec2<f32>) -> f32 {
    let d = b - a;
    let len = length(d);
    let dir = d / max(len, 0.001);
    var t = 0.0;
    var low = g.size.w;
    for (var i = 0; i < 64; i = i + 1) {
        let h = field(a + dir * min(t, len)).y;
        low = min(low, h);
        if (low <= -0.5) {
            break;
        }
        if (t >= len) {
            return clamp(low + 0.5, 0.0, 1.0);
        }
        t = t + max(h, 4.0);
    }
    // Blocked, or too cluttered a way to be sure of: no light.
    return 0.0;
}

struct BounceSrc {
    @location(0) floor: vec4<f32>, // what the floor gives off
    @location(1) all: vec4<f32>,   // what floor and wall tops give off
};

// The colour of the scene around `p`, which is on screen.
fn albedo_near(p: vec2<f32>) -> vec3<f32> {
    var sum = vec3<f32>(0.0);
    for (var i = 0; i < 4; i = i + 1) {
        let q = clamp(p + (corner(u32(i) + 1u) - vec2<f32>(0.5)) * 8.0, g.clip.xy + vec2<f32>(0.5), g.clip.zw - vec2<f32>(0.5));
        sum = sum + textureSampleLevel(scene_tex, samp, q / g.size.xy, 0.0).rgb;
    }
    return sum * 0.25;
}

// What each bounce texel's patch gives off: the light on it times its own
// colour, averaged over its logical pixels. Bounce texels cover the screen
// and a margin around it. Off screen, the light is that of the lights
// drawn into the margin (`aux_tex`) and the colour that of the nearest
// part of the screen; beyond the map there is nothing.
@fragment
fn bounce_src_fs(v: Full) -> BounceSrc {
    let c = v.clip.xy * CELL - vec2<f32>(g.wide.y);
    var sum = vec3<f32>(0.0);
    var all = vec3<f32>(0.0);
    var n = 0.0;
    for (var j = 0; j < 4; j = j + 1) {
        for (var i = 0; i < 4; i = i + 1) {
            let q = c + vec2<f32>(f32(i), f32(j)) - vec2<f32>(1.5);
            if (any(q < g.clip.xy) || any(q > g.clip.zw)) {
                continue;
            }
            let uv = q / g.size.xy;
            let light = max(textureSampleLevel(map_tex, samp, uv, 0.0).rgb, vec3<f32>(0.0));
            let albedo = textureSampleLevel(scene_tex, samp, uv, 0.0).rgb;
            sum = sum + light * albedo * open(q);
            all = all + light * albedo;
            n = n + 1.0;
        }
    }
    var o: BounceSrc;
    if (n > 0.0) {
        o.floor = vec4<f32>(sum / n, 1.0);
        o.all = vec4<f32>(all / n, 1.0);
        return o;
    }
    o.floor = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    o.all = o.floor;
    if (any(c < g.bounds.xy) || any(c > g.bounds.zw)) {
        return o;
    }
    let dims = vec2<f32>(textureDimensions(aux_tex));
    let light = max(textureSampleLevel(aux_tex, samp, v.clip.xy / dims, 0.0).rgb, vec3<f32>(0.0));
    let given = light * albedo_near(clamp(c, g.clip.xy, g.clip.zw));
    o.floor = vec4<f32>(given * open(c), 1.0);
    o.all = vec4<f32>(given, 1.0);
    return o;
}

// One step of spreading: a 5x5 smooth kernel with its taps `n` texels
// apart. Run from wide to narrow, the steps add up to one wide smooth blur.
// A tap only counts if the floor here can see it, so light goes round
// walls and through doorways but not through walls, and a closed room
// keeps its light to itself.
@fragment
fn bounce_blur_fs(v: Full) -> @location(0) vec4<f32> {
    var w = array<f32, 5>(0.0625, 0.25, 0.375, 0.25, 0.0625);
    let c = v.clip.xy * CELL - vec2<f32>(g.wide.y);
    let spacing = f32(v.n & 255u) * CELL;
    let dims = vec2<f32>(textureDimensions(aux_tex)) * CELL;
    // The light that wall tops take is spread with nothing in its way: a
    // top is above the walls and looks down on both sides of them.
    let walls = g.field.y > 0.5 && v.n < 256u;
    // A texel at a wall's edge stands for the floor next to it.
    var eye = c;
    if (walls) {
        let f = field(c).y;
        if (f < -CELL) {
            return vec4<f32>(0.0, 0.0, 0.0, 1.0);
        }
        if (f < 1.0) {
            let grad = vec2<f32>(
                field(c + vec2<f32>(1.0, 0.0)).y - field(c - vec2<f32>(1.0, 0.0)).y,
                field(c + vec2<f32>(0.0, 1.0)).y - field(c - vec2<f32>(0.0, 1.0)).y,
            );
            eye = c + grad / max(length(grad), 0.5) * (1.0 - f);
        }
    }
    var sum = vec3<f32>(0.0);
    var total = 0.0;
    for (var j = 0; j < 5; j = j + 1) {
        for (var i = 0; i < 5; i = i + 1) {
            let q = c + vec2<f32>(f32(i - 2), f32(j - 2)) * spacing;
            // Nothing is known of what lies beyond the margin: no light.
            let uv = (q + vec2<f32>(g.wide.y)) / dims;
            var value = vec3<f32>(0.0);
            if (all(uv >= vec2<f32>(0.0)) && all(uv <= vec2<f32>(1.0))) {
                value = textureSampleLevel(aux_tex, samp, uv, 0.0).rgb;
            }
            var seen = 1.0;
            if (walls) {
                seen = segment_open(eye, q);
            }
            sum = sum + value * (w[i] * w[j] * seen);
            total = total + w[i] * w[j] * seen;
        }
    }
    // Shared out over what can be seen: light that would have gone into a
    // wall stays in the room, as if the wall had thrown it back.
    return vec4<f32>(sum / max(total, 0.1), 1.0);
}

// A lit patch fills a dark room far more than its share of one bounce off
// the floor would (walls, ceiling and further bounces all help), so the
// spread light is boosted; it then levels off so that a scene lit
// everywhere does not double its light.
fn bounce_light(spread: vec3<f32>) -> vec3<f32> {
    let v = spread * 20.0;
    return v / (1.0 + dot(v, LUMA) / 0.3) * g.fx.x;
}

// Adds the spread light to the light map: `aux_tex` holds what was spread
// over the floor and, for this pass alone, `map_tex` what was spread over
// the wall tops. Floor takes it from the bounce texels it can see, so the
// floor on one side of a wall never shows the light of the other side.
@fragment
fn bounce_add_fs(v: Full) -> @location(0) vec4<f32> {
    let p = v.uv * g.size.xy;
    let dims = vec2<f32>(textureDimensions(aux_tex));
    let f = field(p).y;
    if (g.field.y < 0.5) {
        return vec4<f32>(bounce_light(textureSampleLevel(aux_tex, samp, (p + vec2<f32>(g.wide.y)) / (dims * CELL), 0.0).rgb), 0.0);
    }
    if (f < 0.0) {
        // A face is lit like the floor at its foot. A top takes the light
        // spread over the walls, which is smooth however the wall is cut
        // into rectangles and however large it is.
        let scale = 1.0 / (dims * CELL);
        let m = vec2<f32>(g.wide.y);
        var value = textureSampleLevel(map_tex, samp, (p + m) * scale, 0.0).rgb * 0.75;
        let part = face_at(p, f);
        if (part.depth >= 0.0) {
            let face = textureSampleLevel(aux_tex, samp, (p + m + vec2<f32>(0.0, part.depth + 2.0)) * scale, 0.0).rgb;
            value = mix(face, value, part.top);
        }
        return vec4<f32>(bounce_light(value), 0.0);
    }
    // The four texels around `p`, each weighed by how well `p` sees it.
    let at = (p + vec2<f32>(g.wide.y)) / CELL - vec2<f32>(0.5);
    let base = floor(at);
    let fr = at - base;
    var sum = vec3<f32>(0.0);
    var total = 0.0;
    for (var j = 0; j < 2; j = j + 1) {
        for (var i = 0; i < 2; i = i + 1) {
            let cell = base + vec2<f32>(f32(i), f32(j));
            let q = (cell + vec2<f32>(0.5)) * CELL - vec2<f32>(g.wide.y);
            let bil = mix(1.0 - fr.x, fr.x, f32(i)) * mix(1.0 - fr.y, fr.y, f32(j));
            let seen = clamp(field(q).y + 1.5, 0.0, 1.0) * open((p + q) * 0.5);
            let wt = bil * seen;
            let coord = clamp(vec2<i32>(cell), vec2<i32>(0), vec2<i32>(dims) - vec2<i32>(1));
            sum = sum + textureLoad(aux_tex, coord, 0).rgb * wt;
            total = total + wt;
        }
    }
    return vec4<f32>(bounce_light(sum / max(total, 0.2)), 0.0);
}

// ---- lit colour of a pixel ------------------------------------------------

// Sparse specks of dust, one logical pixel each, drifting and twinkling.
fn dust(p: vec2<f32>, time: f32) -> f32 {
    var sum = 0.0;
    for (var layer = 0; layer < 2; layer = layer + 1) {
        let fl = f32(layer);
        let speed = vec2<f32>(0.045 - 0.075 * fl, 0.02 + 0.016 * fl);
        // Wrapped so the hash keeps its precision however long the game runs.
        let drift = fract(speed * time / 1024.0) * 1024.0;
        let q = floor(p - drift) + vec2<f32>(57.0, 113.0) * fl;
        if (hash(q) > 0.988) {
            let phase = hash(q + vec2<f32>(11.0, 5.0)) * 6.2832;
            sum = sum + 0.5 + 0.5 * sin(time * (0.035 + 0.02 * fl) + phase);
        }
    }
    return sum;
}

struct Shaded {
    base: vec4<f32>,    // the scene as drawn
    display: vec3<f32>, // lit, with over-exposure eased
    hdr: vec3<f32>,     // lit, with over-exposure kept
};

// `px`: the centre of an output pixel.
fn shade(px: vec2<f32>) -> Shaded {
    let base = textureLoad(scene_tex, vec2<i32>(px), 0);
    let uv = px / g.dest.xy;
    let p = uv * g.size.xy;
    let m4 = textureSampleLevel(map_tex, samp, uv, 0.0);
    let a4 = textureSampleLevel(air_tex, samp, uv, 0.0);
    var light = max(m4.rgb, vec3<f32>(0.0));
    if (g.fx.z > 0.0) {
        // Brighter art is taken to be higher; slopes facing the light catch
        // more of it and slopes facing away less.
        let one = 1.0 / g.size.xy;
        let l = dot(textureSampleLevel(scene_tex, samp, uv - vec2<f32>(one.x, 0.0), 0.0).rgb, LUMA);
        let r = dot(textureSampleLevel(scene_tex, samp, uv + vec2<f32>(one.x, 0.0), 0.0).rgb, LUMA);
        let u = dot(textureSampleLevel(scene_tex, samp, uv - vec2<f32>(0.0, one.y), 0.0).rgb, LUMA);
        let d = dot(textureSampleLevel(scene_tex, samp, uv + vec2<f32>(0.0, one.y), 0.0).rgb, LUMA);
        let downhill = vec2<f32>(l - r, u - d);
        let source = vec2<f32>(m4.a, a4.a) / max(dot(light, LUMA), 0.0001);
        light = light * clamp(1.0 + g.fx.z * 2.5 * dot(downhill, source), 0.4, 1.6);
    }
    if (g.fx.w > 0.0) {
        // Floor right next to a wall is in its corner and gets less light.
        let d = field(p).y;
        if (d >= 0.0) {
            let near = 1.0 - clamp(d / 12.0, 0.0, 1.0);
            light = light * (1.0 - g.fx.w * near * near);
        }
    }
    light = light * g.grade.x;
    // Overlapping lights over-expose a little, then saturate smoothly
    // instead of blowing the art out to flat colour.
    let m = g.ambient.rgb + light;
    let over = 0.35;
    let eased = vec3<f32>(1.0) + over * (vec3<f32>(1.0) - exp(-(m - vec3<f32>(1.0)) / over));
    // Bright light also shows in the air around it, not only on surfaces,
    // and a shaft lights the dust along its whole length.
    // The sun does not, nor the most that bounce can add: daylight and
    // its fill are everywhere, and an evenly lit map must not look foggy.
    let everywhere = (g.sun.rgb + vec3<f32>(0.45 * g.fx.x)) * g.grade.x;
    let l2 = clamp(light - everywhere, vec3<f32>(0.0), vec3<f32>(2.0));
    var air = l2 * l2 * 0.25;
    let beam = max(a4.rgb, vec3<f32>(0.0)) * g.grade.x;
    if (g.ambient.a > 0.0 && dot(beam, LUMA) > 0.0005) {
        air = air + beam * (0.16 + 0.7 * dust(p, g.dest.w));
    }
    air = air * g.ambient.a;
    var s: Shaded;
    s.base = base;
    s.display = base.rgb * select(m, eased, m > vec3<f32>(1.0)) + air;
    s.hdr = base.rgb * m + air;
    return s;
}

// ---- 4. bloom -------------------------------------------------------------

// The over-bright part of the lit image, at logical resolution. In full
// ambient light or sunlight only what is brighter than white counts, so a
// day map is left alone; in the dark the eye is wider open and flames, panes and
// over-lit spots bloom sooner.
@fragment
fn bloom_pre_fs(v: Full) -> @location(0) vec4<f32> {
    let px = floor(v.clip.xy * g.dest.xy / g.size.xy) + vec2<f32>(0.5);
    let hdr = shade(px).hdr;
    let top = max(hdr.r, max(hdr.g, hdr.b));
    let threshold = mix(0.8, 1.0, smoothstep(0.3, 1.0, dot(g.ambient.rgb + g.sun.rgb * g.grade.x, LUMA)));
    let over = max(top - threshold, 0.0);
    // Eases in, so nothing pops as it crosses the threshold.
    let amount = over * over / (over + 0.3);
    return vec4<f32>(hdr * (amount / max(top, 0.0001)), 1.0);
}

@fragment
fn bloom_down_fs(v: Full) -> @location(0) vec4<f32> {
    let t = 1.0 / vec2<f32>(textureDimensions(aux_tex));
    var sum = textureSampleLevel(aux_tex, samp, v.uv, 0.0).rgb * 4.0;
    sum = sum + textureSampleLevel(aux_tex, samp, v.uv + vec2<f32>(-t.x, -t.y), 0.0).rgb;
    sum = sum + textureSampleLevel(aux_tex, samp, v.uv + vec2<f32>(t.x, -t.y), 0.0).rgb;
    sum = sum + textureSampleLevel(aux_tex, samp, v.uv + vec2<f32>(-t.x, t.y), 0.0).rgb;
    sum = sum + textureSampleLevel(aux_tex, samp, v.uv + vec2<f32>(t.x, t.y), 0.0).rgb;
    return vec4<f32>(sum / 8.0, 1.0);
}

// A 3x3 tent over the smaller level, added to the level being drawn to.
@fragment
fn bloom_up_fs(v: Full) -> @location(0) vec4<f32> {
    let t = 1.0 / vec2<f32>(textureDimensions(aux_tex));
    var sum = vec3<f32>(0.0);
    for (var j = -1; j <= 1; j = j + 1) {
        for (var i = -1; i <= 1; i = i + 1) {
            let wt = f32((2 - abs(i)) * (2 - abs(j))) / 16.0;
            sum = sum + textureSampleLevel(aux_tex, samp, v.uv + vec2<f32>(f32(i), f32(j)) * t, 0.0).rgb * wt;
        }
    }
    return vec4<f32>(sum, 1.0);
}

// ---- fog -------------------------------------------------------------------

// Billowing fog thickness at map point `q` (in billow units), 0..1.
fn billows(q: vec2<f32>, t: f32) -> f32 {
    // Warped by a slower field that drifts on its own, so the billows
    // churn and change shape instead of sliding past as a picture.
    let warp = vec2<f32>(vnoise(q * 0.6 + vec2<f32>(t * 0.05, 3.7)), vnoise(q * 0.6 + vec2<f32>(8.1, -t * 0.04)));
    let r = q + (warp - 0.5) * 1.6;
    var n = vnoise(r) * 0.5;
    n = n + vnoise(r * 2.03 + vec2<f32>(1.7, 9.2) - t * 0.03) * 0.27;
    n = n + vnoise(r * 4.11 + vec2<f32>(7.3, 2.8) + t * 0.05) * 0.15;
    n = n + vnoise(r * 8.37 + vec2<f32>(4.1, 5.9)) * 0.08;
    return n;
}

// The light reaching the ground around logical point `p`, softened over a
// few pixels: what fog hanging above `p` is lit by.
fn fog_light(p: vec2<f32>, r: f32) -> vec3<f32> {
    let uv = p / g.size.xy;
    let o = vec2<f32>(r) / g.size.xy;
    var sum = textureSampleLevel(map_tex, samp, uv, 0.0).rgb * 2.0;
    sum = sum + textureSampleLevel(map_tex, samp, uv + vec2<f32>(o.x, 0.0), 0.0).rgb;
    sum = sum + textureSampleLevel(map_tex, samp, uv - vec2<f32>(o.x, 0.0), 0.0).rgb;
    sum = sum + textureSampleLevel(map_tex, samp, uv + vec2<f32>(0.0, o.y), 0.0).rgb;
    sum = sum + textureSampleLevel(map_tex, samp, uv - vec2<f32>(0.0, o.y), 0.0).rgb;
    var light = max(sum / 6.0, vec3<f32>(0.0));
    // Beams through windows light the fog along their whole length.
    light = light + max(textureSampleLevel(air_tex, samp, uv, 0.0).rgb, vec3<f32>(0.0)) * 1.5;
    return light * g.grade.x;
}

// `x` seen through the map's fog at logical point `lp`. Three layers, the
// lowest on the ground and the highest `fog2.z` pixels up: a layer at
// height h over a spot on the ground is drawn h pixels above it, so it is
// lit by the light on the ground h pixels below where it shows. Lamps glow
// in it, shadows show as darker fog and sunbeams as bright shafts. Higher
// layers also scroll a little faster than the map, which gives them depth.
fn fogged(x: vec3<f32>, lp: vec2<f32>) -> vec3<f32> {
    let t = seconds();
    let w = lp - g.origin.xy;
    let wind = 0.35 + g.amb.z;
    // Daylight and its fill are everywhere; only light above that makes the
    // fog glow around its source.
    let everywhere = (g.sun.rgb + vec3<f32>(0.45 * g.fx.x)) * g.grade.x;
    var out = x;
    for (var i = 0; i < 3; i = i + 1) {
        let fi = f32(i);
        let h = g.fog2.z * fi * 0.5;
        let wl = w - g.origin.xy * (0.1 * fi);
        let drift = vec2<f32>(14.0, 5.0) * t * g.fog2.y * wind * (1.0 + 0.35 * fi);
        let q = (wl - drift) / (150.0 * g.fog2.x) + vec2<f32>(fi * 17.3, fi * 5.1);
        let n = billows(q, t * g.fog2.y);
        // Thin haze everywhere, thick where the billows are.
        let thick = 0.1 + 0.9 * smoothstep(0.4, 0.72, n);
        let a = clamp(g.fog.w * thick * (0.62 - 0.12 * fi), 0.0, 0.95);
        let at = lp + vec2<f32>(0.0, h);
        let near = fog_light(at, 3.0 + fi * 2.0);
        let wide = fog_light(at, 28.0 + fi * 8.0);
        let lit = g.ambient.rgb + (near * 0.6 + wide * 0.4) * g.fog2.w;
        out = mix(out, g.fog.rgb * lit, a);
        // Light scattered towards the eye: a halo around lamps and fires
        // that follows the billows, brightest where the fog is thick.
        let hot = max(wide - everywhere, vec3<f32>(0.0));
        let scatter = (hot * 0.12 + hot * hot * 0.12) * g.fog2.w * g.fog.w * (0.25 + thick);
        out = out + mix(g.fog.rgb, vec3<f32>(1.0), 0.5) * scatter * (0.7 - 0.15 * fi);
    }
    return out;
}

// ---- 5. apply -------------------------------------------------------------

// Identity below the knee, then eases towards 1 instead of clipping.
fn soft_clip(x: vec3<f32>) -> vec3<f32> {
    let knee = 0.8;
    let over = max(x - vec3<f32>(knee), vec3<f32>(0.0));
    let eased = vec3<f32>(knee) + (1.0 - knee) * (vec3<f32>(1.0) - exp(-over / (1.0 - knee)));
    return select(x, eased, x > vec3<f32>(knee));
}

@fragment
fn apply_fs(v: Full) -> @location(0) vec4<f32> {
    let px = v.clip.xy;
    let s = shade(px);
    var x = s.display;
    if (g.amb.y > 0.5) {
        // Logical position on the map, snapped to logical pixels so the
        // specks are as crisp as the art.
        let lp = floor(px / g.dest.xy * g.size.xy) + 0.5;
        let inside = all(lp >= g.clip.xy) && all(lp < g.clip.zw) && all(lp >= g.bounds.xy) && all(lp < g.bounds.zw);
        if (inside) {
            let lit = dot(textureSampleLevel(map_tex, samp, px / g.dest.xy, 0.0).rgb, LUMA);
            x = x + motes(lp - g.origin.xy, lit);
        }
    }
    if (g.fog.w > 0.0) {
        let lp = px / g.dest.xy * g.size.xy;
        if (all(lp >= g.clip.xy) && all(lp < g.clip.zw) && all(lp >= g.bounds.xy) && all(lp < g.bounds.zw)) {
            x = fogged(x, lp);
        }
    }
    if (g.fx.y > 0.0) {
        // The bloom chain holds the sum of five levels.
        x = x + textureSampleLevel(aux_tex, samp, px / g.dest.xy, 0.0).rgb * (g.fx.y * 2.0);
    }
    // Both grades add nothing at 1, so an ungraded pixel is left exact.
    x = x + (x - vec3<f32>(dot(x, LUMA))) * (g.grade.y - 1.0);
    x = max(x + (x - vec3<f32>(0.5)) * (g.grade.z - 1.0), vec3<f32>(0.0));
    let dither = (hash(px) - 0.5) / 255.0;
    // Only light that brightens past the original is eased; darkening and
    // unchanged pixels pass through exactly.
    let y = min(x, max(s.base.rgb, soft_clip(x)));
    // Dither hides banding in gradients. A pixel that came through
    // unchanged is written back as it was, bit for bit.
    let changed = any(y != s.base.rgb);
    return vec4<f32>(y + vec3<f32>(select(0.0, dither, changed)), s.base.a);
}
