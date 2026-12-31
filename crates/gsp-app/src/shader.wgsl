struct Scene {
    view_proj: mat4x4f,
    light_proj: mat4x4f,
    eye: vec4f,        // xyz position, w = 1 for perspective
    light: vec4f,      // xyz direction towards the light, w = intensity
    ambient: vec4f,    // x = intensity
};
struct Material {
    color: vec4f,      // linear rgb, opacity
    params: vec4f,     // roughness, metallic, sheen, relief
    pattern: vec4f,    // weave kind, texture repeats per mm, has texture, has normal map
};
@group(0) @binding(0) var<uniform> scene: Scene;
@group(0) @binding(1) var shadow_map: texture_depth_2d;
@group(0) @binding(2) var shadow_cmp: sampler_comparison;
@group(1) @binding(0) var<uniform> mat: Material;
@group(1) @binding(1) var color_tex: texture_2d<f32>;
@group(1) @binding(2) var normal_tex: texture_2d<f32>;
@group(1) @binding(3) var tex_samp: sampler;

struct VIn {
    @location(0) pos: vec3f,
    @location(1) normal: vec3f,
    @location(2) uv: vec2f,       // pattern millimetres
    @location(3) glow: f32,       // selection highlight
    @location(4) tint: vec4f,     // measured colour, used where w = 1
};
struct VOut {
    @builtin(position) clip: vec4f,
    @location(0) world: vec3f,
    @location(1) normal: vec3f,
    @location(2) uv: vec2f,
    @location(3) glow: f32,
    @location(4) tint: vec4f,
};

@vertex fn vs(v: VIn) -> VOut {
    return VOut(scene.view_proj * vec4f(v.pos, 1.0), v.pos, v.normal, v.uv, v.glow, v.tint);
}
@vertex fn vs_shadow(v: VIn) -> @builtin(position) vec4f {
    return scene.light_proj * vec4f(v.pos, 1.0);
}

const PI = 3.14159265;

// Soft edges come from a 5x5 tent of hardware comparisons.
fn shadow(world: vec3f, n: vec3f) -> f32 {
    let p = scene.light_proj * vec4f(world + n * 0.004, 1.0);
    let uv = p.xy * vec2f(0.5, -0.5) + 0.5;
    let inside = all(uv > vec2f(0.0)) && all(uv < vec2f(1.0));
    let texel = 1.6 / vec2f(textureDimensions(shadow_map));
    var sum = 0.0;
    var weight = 0.0;
    for (var y = -2; y <= 2; y++) {
        for (var x = -2; x <= 2; x++) {
            let w = (3.0 - abs(f32(x))) * (3.0 - abs(f32(y)));
            sum += w * textureSampleCompareLevel(shadow_map, shadow_cmp, uv + vec2f(f32(x), f32(y)) * texel, p.z - 0.0012);
            weight += w;
        }
    }
    return select(1.0, sum / weight, inside);
}

// A studio: bright softbox overhead, neutral walls, darker floor.
fn studio(d: vec3f, rough: f32) -> vec3f {
    let up = d.y * 0.5 + 0.5;
    let base = mix(vec3f(0.30, 0.29, 0.28), vec3f(0.95, 0.97, 1.0), smoothstep(0.05, 0.95, up));
    let box = smoothstep(0.80 - rough * 0.5, 0.98, dot(d, normalize(vec3f(-0.4, 0.75, 0.55))));
    return base + box * mix(1.6, 0.25, rough);
}

struct Weave { height: f32, hole: f32 };

// Relief of the yarns at a point in millimetres.
fn weave(kind: i32, uv: vec2f) -> Weave {
    let t = uv * 2.0 * PI;
    switch kind {
        case 0: { // plain, 0.9 mm repeat
            let q = t / 0.9;
            return Weave(sin(q.x) * sin(q.y) * 0.5 + 0.25 * cos(2.0 * q.x) + 0.25 * cos(2.0 * q.y), 0.0);
        }
        case 1: { // twill diagonals
            let q = t / 1.5;
            return Weave(sin(q.x + q.y) * 0.8 + 0.2 * sin(q.x * 3.0), 0.0);
        }
        case 2: { // knit: columns of chevrons
            let x = uv.x / 1.3;
            let c = abs(fract(x) - 0.5) * 2.0;
            return Weave(sin((uv.y / 1.1 + c * 0.45) * 2.0 * PI) * 0.45 + c * 0.8 - 0.4, 0.0);
        }
        case 3: { // open mesh, 2.6 mm hexagon-like holes
            let row = floor(uv.y / 2.25);
            let c = vec2f(fract(uv.x / 2.6 + 0.5 * (row - 2.0 * floor(row / 2.0))) - 0.5, fract(uv.y / 2.25) - 0.5) * vec2f(2.6, 2.25);
            let d = length(c);
            return Weave(-smoothstep(1.1, 0.5, d), smoothstep(0.82, 0.70, d));
        }
        case 5: { // leather grain
            let q = uv / 1.7;
            return Weave(sin(q.x * 3.1 + 2.0 * sin(q.y * 1.7)) * sin(q.y * 2.7 + 2.0 * sin(q.x * 1.3)) * 0.8, 0.0);
        }
        default: { return Weave(0.0, 0.0); }
    }
}

struct Surface { n: vec3f, albedo: vec3f, alpha: f32 };

// Tangent frame from screen derivatives, so meshes carry no tangents.
fn bend(n: vec3f, world: vec3f, uv: vec2f, slope: vec2f) -> vec3f {
    let dp1 = dpdx(world);
    let dp2 = dpdy(world);
    let d1 = dpdx(uv);
    let d2 = dpdy(uv);
    let a = cross(dp2, n);
    let b = cross(n, dp1);
    let t = a * d1.x + b * d2.x;
    let s = a * d1.y + b * d2.y;
    let scale = inverseSqrt(max(max(dot(t, t), dot(s, s)), 1e-20));
    return normalize(n + (t * slope.x + s * slope.y) * scale);
}

fn light_surface(s: Surface, world: vec3f, geo: vec3f, rough_in: f32, metal: f32, sheen: f32) -> vec3f {
    let v = normalize(scene.eye.xyz - world * scene.eye.w);
    let l = scene.light.xyz;
    let h = normalize(v + l);
    let rough = clamp(rough_in, 0.08, 1.0);
    let nl = max(dot(s.n, l), 0.0);
    let nv = max(dot(s.n, v), 0.02);
    let nh = max(dot(s.n, h), 0.0);
    let vh = max(dot(v, h), 0.0);
    let f0 = mix(vec3f(0.04), s.albedo, metal);
    let a2 = pow(rough, 4.0);
    let dd = nh * nh * (a2 - 1.0) + 1.0;
    let ggx = a2 / (PI * dd * dd);
    let k = (rough + 1.0) * (rough + 1.0) / 8.0;
    let vis = 1.0 / (4.0 * (nl * (1.0 - k) + k) * (nv * (1.0 - k) + k));
    let f = f0 + (1.0 - f0) * pow(1.0 - vh, 5.0);
    // Cloth scatters light through its fibres, which wraps the terminator slightly.
    let wrap = max((dot(s.n, l) + 0.25 * sheen) / (1.0 + 0.25 * sheen), 0.0);
    let diffuse = s.albedo * (1.0 - metal) / PI;
    let lit = shadow(world, geo) * scene.light.w;
    var c = (diffuse * wrap + ggx * vis * f * nl) * lit * PI;
    let edge = pow(1.0 - nv, 3.0);
    c += s.albedo * edge * sheen * 0.35 * (0.4 + 0.6 * lit * wrap);
    // Fill light from the camera's side keeps folds readable in shadow.
    c += diffuse * max(dot(s.n, normalize(v + vec3f(0.6, 0.2, 0.0))), 0.0) * 0.35;
    let amb = scene.ambient.x;
    let fenv = f0 + (max(vec3f(1.0 - rough), f0) - f0) * pow(1.0 - nv, 5.0);
    c += (s.albedo * (1.0 - metal) * studio(s.n, 1.0) * 0.55 + fenv * studio(reflect(-v, s.n), rough) * 0.6) * amb;
    return c;
}

fn film(c: vec3f) -> vec3f {
    let x = c * 0.62;
    let m = clamp((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14), vec3f(0.0), vec3f(1.0));
    return select(1.055 * pow(m, vec3f(1.0 / 2.4)) - 0.055, m * 12.92, m <= vec3f(0.0031308));
}

@fragment fn fs_cloth(v: VOut, @builtin(front_facing) front: bool) -> @location(0) vec4f {
    var geo = normalize(v.normal);
    if (!front) { geo = -geo; }
    let st = vec2f(v.uv.x, -v.uv.y) * mat.pattern.y;
    let tex = textureSample(color_tex, tex_samp, st);
    let nmap = textureSample(normal_tex, tex_samp, st).xyz * 2.0 - 1.0;
    // The weave fades to flat once a yarn is smaller than a pixel.
    let px = max(length(dpdx(v.uv)), length(dpdy(v.uv)));
    let near = smoothstep(0.55, 0.12, px);
    let kind = i32(mat.pattern.x);
    let e = 0.06;
    let w = weave(kind, v.uv);
    let slope = vec2f(weave(kind, v.uv + vec2f(e, 0.0)).height - w.height, weave(kind, v.uv + vec2f(0.0, e)).height - w.height) / e;
    var total = -slope * 0.10 * mat.params.w * near;
    if (mat.pattern.w > 0.5) { total += vec2f(nmap.x, -nmap.y) / max(nmap.z, 0.2); }
    let n = bend(geo, v.world, v.uv, total);
    var albedo = mat.color.rgb;
    if (mat.pattern.z > 0.5) { albedo = mix(albedo, tex.rgb, tex.a); }
    albedo *= 1.0 + w.height * 0.10 * mat.params.w * near;
    if (!front) { albedo *= 0.72; }
    let alpha = mat.color.a * (1.0 - w.hole * 0.85 * near);
    var c = light_surface(Surface(n, albedo, alpha), v.world, geo, mat.params.x, mat.params.y, mat.params.z);
    c = mix(c, vec3f(0.10, 0.36, 0.95), v.glow * (0.18 + 0.5 * pow(1.0 - abs(dot(geo, normalize(scene.eye.xyz - v.world * scene.eye.w))), 2.0)));
    // Measured colours keep their hue so that they match the key; only a little shading shows the shape.
    let shade = 0.78 + 0.22 * abs(dot(geo, normalize(scene.eye.xyz - v.world * scene.eye.w)));
    return mix(vec4f(film(c), alpha), vec4f(v.tint.rgb * shade, 1.0), step(0.5, v.tint.w));
}

@fragment fn fs_body(v: VOut) -> @location(0) vec4f {
    let n = normalize(v.normal);
    return vec4f(film(light_surface(Surface(n, vec3f(0.56, 0.52, 0.48), 1.0), v.world, n, 0.55, 0.0, 0.15)), 1.0);
}

// The floor only darkens where a shadow falls, and fades out into the background.
@fragment fn fs_floor(v: VOut) -> @location(0) vec4f {
    let s = shadow(v.world, vec3f(0.0, 1.0, 0.0));
    let fade = 1.0 - smoothstep(0.5, 2.2, length(v.world.xz));
    let contact = exp(-dot(v.world.xz, v.world.xz) * 14.0) * 0.35;
    return vec4f(0.05, 0.06, 0.08, fade * max((1.0 - s) * 0.30, contact));
}

struct LOut { @builtin(position) clip: vec4f, @location(0) color: vec4f };
@vertex fn vs_line(@location(0) pos: vec3f, @location(1) color: vec4f) -> LOut {
    var clip = scene.view_proj * vec4f(pos, 1.0);
    clip.z -= 0.00025 * clip.w;
    return LOut(clip, color);
}
@fragment fn fs_line(v: LOut) -> @location(0) vec4f { return v.color; }
