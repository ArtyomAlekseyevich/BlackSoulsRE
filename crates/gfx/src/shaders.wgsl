// Scene pass: textured quads in logical pixels.

struct Globals {
    size: vec4<f32>, // logical width, height, seconds of game time, unused
};

@group(0) @binding(0) var<uniform> g: Globals;
@group(1) @binding(0) var tex: texture_2d<f32>;
@group(1) @binding(1) var samp: sampler;

struct VIn {
    @location(0) pos: vec2<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) wrap: vec4<f32>,  // normalised rect to repeat; w = 0 means none
    @location(3) color: vec4<f32>,
    @location(4) tone: vec4<f32>,
    @location(5) misc: vec4<f32>,  // opacity, row within source, bush start row, bush opacity
    @location(6) fx: vec4<f32>,    // effect (0 none, 1 sway, 2 water, 3 blend), amount, map x, map y
    @location(7) aux: vec4<f32>,   // sway: foot y, top y / blend: neighbour dx, dy; then x, y inside the cell
    @location(8) src: vec4<f32>,   // source rectangle u0, v0, u1, v1
    @location(9) texel: vec2<f32>, // size of a texel in uv
};

struct VOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) wrap: vec4<f32>,
    @location(2) color: vec4<f32>,
    @location(3) tone: vec4<f32>,
    @location(4) misc: vec4<f32>,
    @location(5) fx: vec4<f32>,
    @location(6) aux: vec4<f32>,
    @location(7) @interpolate(flat) src: vec4<f32>,
    @location(8) @interpolate(flat) texel: vec2<f32>,
};

fn hash2(p: vec2<f32>) -> f32 {
    let q = fract(p * vec2<f32>(0.1031, 0.1030));
    let r = q + dot(q, q.yx + 33.33);
    return fract((r.x + r.y) * r.x);
}

// Smooth value noise, 0..1.
fn vnoise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = hash2(i);
    let b = hash2(i + vec2<f32>(1.0, 0.0));
    let c = hash2(i + vec2<f32>(0.0, 1.0));
    let d = hash2(i + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

// How far a leafy picture is pushed sideways by the wind at map point `w`,
// in pixels: a slow wave rolling across the map, with gusts, strongest at
// the top of the plant and nothing at its foot.
fn sway(w: vec2<f32>, foot: f32, top: f32, amount: f32) -> f32 {
    let t = g.size.z;
    let up = clamp((foot - w.y) / max(foot - top, 16.0), 0.0, 1.0);
    // Long waves: one plant moves as a whole, its neighbours a little
    // after it, as a breeze crosses the map.
    let gust = 0.55 + 0.45 * sin(t * 0.43 - w.x * 0.002 + 1.7 * sin(t * 0.13));
    let ph = t * 1.6 - w.x * 0.008 - w.y * 0.003;
    let lean = 0.35 * gust;
    return (lean + sin(ph) * 0.65 + 0.25 * sin(ph * 2.7 + 1.1)) * gust * 2.2 * amount * pow(up, 1.3);
}

// Whether a neighbour's floor reaches this point of the cell. The two
// floors of an edge share one ragged border: noise over the map pushes it
// up to a third of a tile into one cell or the other, and `sign` says
// which way this cell's side of it counts. Corners take the neighbour in a
// noisy blob around the shared corner point.
fn blend_reach(local: vec2<f32>, side: vec2<f32>, w: vec2<f32>, sign: f32) -> bool {
    let p = floor(local) + 0.5;
    let wp = floor(w) + 0.5;
    var dist = 0.0;
    if (side.x == 0.0) {
        dist = select(32.0 - p.y, p.y, side.y < 0.0);
    } else if (side.y == 0.0) {
        dist = select(32.0 - p.x, p.x, side.x < 0.0);
    } else {
        let c = vec2<f32>(select(32.0, 0.0, side.x < 0.0), select(32.0, 0.0, side.y < 0.0));
        dist = length(p - c);
    }
    let n = vnoise(wp * 0.09) * 0.7 + vnoise(wp * 0.31 + 17.0) * 0.3;
    // -1..1 along the border, the same seen from either cell.
    let f = (n * 2.0 - 1.0) * 1.5 + (hash2(wp) - 0.5) * 0.06;
    let reach = 10.0 * f * sign;
    if (side.x != 0.0 && side.y != 0.0) {
        // A corner where both edges are this cell's own floor: a small
        // rounded bite of the diagonal neighbour.
        return dist < 2.0 + 5.0 * n;
    }
    return dist < reach;
}

@vertex
fn vs(v: VIn) -> VOut {
    var o: VOut;
    o.clip = vec4<f32>(v.pos.x / g.size.x * 2.0 - 1.0, 1.0 - v.pos.y / g.size.y * 2.0, 0.0, 1.0);
    o.uv = v.uv;
    o.wrap = v.wrap;
    o.color = v.color;
    o.tone = v.tone;
    o.misc = v.misc;
    o.fx = v.fx;
    o.aux = v.aux;
    o.src = v.src;
    o.texel = v.texel;
    return o;
}

@fragment
fn fs(v: VOut) -> @location(0) vec4<f32> {
    var uv = v.uv;
    if (v.wrap.z > 0.0) {
        uv = v.wrap.xy + fract((uv - v.wrap.xy) / v.wrap.zw) * v.wrap.zw;
    }
    let mode = v.fx.x;
    if (mode > 0.5 && mode < 1.5) {
        uv.x = uv.x - sway(v.fx.zw, v.aux.x, v.aux.y, v.fx.y) * v.texel.x;
        uv = clamp(uv, v.src.xy + 0.5 * v.texel, v.src.zw - 0.5 * v.texel);
    }
    if (mode > 2.5 && !blend_reach(v.aux.zw, v.aux.xy, v.fx.zw, v.fx.y)) {
        discard;
    }
    var c = textureSampleLevel(tex, samp, uv, 0.0);
    if (mode > 1.5 && mode < 2.5) {
        // Glints: specks of sky caught by ripples, drifting with the water.
        let t = g.size.z;
        let q = floor((v.fx.zw + vec2<f32>(t * 2.6, t * 0.9)) / 3.0);
        let h = hash2(q);
        let glint = pow(max(0.0, sin(t * 2.2 + h * 47.0)), 24.0) * step(0.92, h);
        c = vec4<f32>(min(c.rgb + vec3<f32>(0.75, 0.8, 0.85) * glint * 0.6, vec3<f32>(1.0)), c.a);
    }
    let gray = dot(c.rgb, vec3<f32>(0.299, 0.587, 0.114));
    var rgb = mix(c.rgb, vec3<f32>(gray), v.tone.a) + v.tone.rgb;
    rgb = clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    rgb = mix(rgb, v.color.rgb, v.color.a);
    var a = c.a * v.misc.x;
    if (v.misc.y > v.misc.z && v.texel.x > 0.0) {
        // Standing in tall grass (the bush rows of a character): instead of
        // the bottom showing through at half strength, blades of the grass
        // behind stand in front of it. Each blade is a pointed spike a few
        // pixels wide; where one is, the character is not drawn and the
        // grass tile under it shows.
        let h_src = (v.src.w - v.src.y) / v.texel.y;
        let depth = h_src - v.misc.z;
        let up = h_src - floor(v.misc.y) - 0.5;
        let x = floor((uv.x - v.src.x) / v.texel.x) + 0.5;
        let t = g.size.z;
        let cell = floor(x / 3.0);
        var cover = 0.0;
        for (var i = -1; i <= 1; i = i + 1) {
            let ci = cell + f32(i);
            let hh = hash2(vec2<f32>(ci, 7.0));
            let centre = ci * 3.0 + 1.5 + (hash2(vec2<f32>(ci, 3.0)) - 0.5) * 1.5 + sin(t * 1.3 + ci * 0.9) * 0.6;
            let tall = depth * (0.5 + 0.6 * hh);
            cover = max(cover, tall - abs(x - centre) * 2.6);
        }
        if (up < cover) {
            discard;
        }
    }
    return vec4<f32>(rgb, a);
}

// Composite pass: the finished scene onto the output, blended with the
// frozen image during transitions and scaled by screen brightness.

struct Mix {
    v: vec4<f32>, // progress, brightness, use mask, edge softness
};

@group(0) @binding(0) var<uniform> m: Mix;
@group(2) @binding(0) var frozen_tex: texture_2d<f32>;
@group(2) @binding(1) var frozen_samp: sampler;
@group(3) @binding(0) var mask_tex: texture_2d<f32>;
@group(3) @binding(1) var mask_samp: sampler;

struct COut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn cvs(@builtin(vertex_index) i: u32) -> COut {
    var o: COut;
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    o.uv = vec2<f32>(p.x, 1.0 - p.y);
    o.clip = vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
    return o;
}

@fragment
fn cfs(v: COut) -> @location(0) vec4<f32> {
    let live = textureSampleLevel(tex, samp, v.uv, 0.0);
    let old = textureSampleLevel(frozen_tex, frozen_samp, v.uv, 0.0);
    var a = m.v.x;
    if (m.v.z > 0.5) {
        let level = textureSampleLevel(mask_tex, mask_samp, v.uv, 0.0).r;
        let soft = max(m.v.w, 0.001);
        a = clamp((m.v.x * (1.0 + soft) - level) / soft, 0.0, 1.0);
    }
    return vec4<f32>(mix(old.rgb, live.rgb, a) * m.v.y, 1.0);
}
