// The viewport is drawn in four steps:
//   1. the shape as seen from the key light (`vs_light`), for shadows
//   2. depth and surface direction as seen by the camera (`fs_surface`)
//   3. for each pixel of that, how much key light and how much sky reaches it
//      (`fs_reach`), then a small blur (`fs_smooth`)
//   4. the picture itself, using the result of 3 (`fs_mesh`, `fs_ground`...)
// Depths are plain distances in mm. They're kept as the raw bits of a float in
// integer textures, because older OpenGL can't draw to float ones or read depth
// buffers.

struct Uniforms {
    view_proj: mat4x4<f32>,
    // World to light: x, y in -1..1 across the shadow map, z in mm from the light.
    light: mat4x4<f32>,
    eye: vec4<f32>,
    // From the eye through a pixel: forward + right * x + up * y.
    forward: vec4<f32>,
    right: vec4<f32>,
    up: vec4<f32>,
    // Towards the key light; w: radius of the shadow map's view in mm.
    key: vec4<f32>,
    // Centre and radius of the shape.
    ball: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: Uniforms;

const PI = 3.14159265;
const FAR = 1e6;

// ---- 1. Shadow map ----

struct LightOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) depth: f32,
};

@vertex
fn vs_light(@location(0) pos: vec3<f32>) -> LightOut {
    let p = u.light * vec4<f32>(pos, 1.0);
    var out: LightOut;
    out.clip = vec4<f32>(p.xy, p.z / (2.0 * u.key.w), 1.0);
    out.depth = p.z;
    return out;
}

@fragment
fn fs_light(in: LightOut) -> @location(0) u32 {
    return bitcast<u32>(in.depth);
}

// ---- 2. Surfaces the camera sees ----

// "centroid": along an outline, take values from inside the triangle rather
// than from just past its edge.
struct MeshOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) @interpolate(perspective, centroid) world: vec3<f32>,
    @location(1) @interpolate(perspective, centroid) normal: vec3<f32>,
};

fn seen(pos: vec3<f32>, normal: vec3<f32>) -> MeshOut {
    var out: MeshOut;
    out.clip = u.view_proj * vec4<f32>(pos, 1.0);
    out.world = pos;
    out.normal = normal;
    return out;
}

@vertex
fn vs_mesh(@location(0) pos: vec3<f32>, @location(1) normal: vec3<f32>) -> MeshOut {
    return seen(pos, normal);
}

// The floor: a big square just under the shape.
@vertex
fn vs_ground(@builtin(vertex_index) i: u32) -> MeshOut {
    let corner = vec2<f32>(f32(i & 1u), f32(i >> 1u)) * 2.0 - 1.0;
    let pos = vec3<f32>(u.ball.xy + corner * ground_reach(), -0.1);
    return seen(pos, vec3<f32>(0.0, 0.0, 1.0));
}

fn ground_reach() -> f32 {
    return u.ball.w * 4.0;
}

struct Surface {
    @location(0) depth: u32,
    @location(1) normal: vec4<f32>,
};

@fragment
fn fs_surface(in: MeshOut) -> Surface {
    var out: Surface;
    out.depth = bitcast<u32>(dot(in.world - u.eye.xyz, u.forward.xyz));
    out.normal = vec4<f32>(normalize(in.normal) * 0.5 + 0.5, 1.0);
    return out;
}

// ---- 3. How much light reaches each pixel ----

@group(1) @binding(0) var depths: texture_2d<u32>;
@group(1) @binding(1) var normals: texture_2d<f32>;
@group(1) @binding(2) var shadow_map: texture_2d<u32>;

struct ScreenOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) at: vec2<f32>,
};

@vertex
fn vs_screen(@builtin(vertex_index) i: u32) -> ScreenOut {
    var out: ScreenOut;
    out.at = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u)) * 2.0 - 1.0;
    out.clip = vec4<f32>(out.at, 0.0, 1.0);
    return out;
}

fn depth_at(px: vec2<i32>) -> f32 {
    return bitcast<f32>(textureLoad(depths, px, 0).x);
}

fn world_at(px: vec2<i32>, size: vec2<f32>, depth: f32) -> vec3<f32> {
    let at = (vec2<f32>(px) + 0.5) / size * 2.0 - 1.0;
    return u.eye.xyz + (u.forward.xyz + u.right.xyz * at.x - u.up.xyz * at.y) * depth;
}

// A different value for each pixel of a 4 x 4 tile; `fs_smooth` averages
// exactly one tile, which leaves no visible noise.
fn tile(px: vec2<i32>) -> f32 {
    let x = u32(px.x);
    let y = u32(px.y);
    let a = (x ^ y) & 3u;
    let b = y & 3u;
    let order = ((a & 1u) << 3u) | ((b & 1u) << 2u) | (a & 2u) | (b >> 1u);
    return (f32(order) + 0.5) / 16.0;
}

// Points spread evenly over a disc.
fn disc(i: i32, count: i32, turn: f32) -> vec2<f32> {
    let r = sqrt((f32(i) + fract(turn * 7.0)) / f32(count));
    let a = f32(i) * 2.39996323 + turn * 2.0 * PI;
    return vec2<f32>(cos(a), sin(a)) * r;
}

fn light_depth(at: vec2<f32>) -> f32 {
    let size = vec2<i32>(textureDimensions(shadow_map));
    let px = vec2<i32>(floor(vec2<f32>(at.x * 0.5 + 0.5, 0.5 - at.y * 0.5) * vec2<f32>(size)));
    if any(px < vec2<i32>(0)) || any(px >= size) {
        return FAR;
    }
    return bitcast<f32>(textureLoad(shadow_map, px, 0).x);
}

// 0 in shadow, 1 lit. Like a real lamp, the edge is sharp where the shape
// touches what it shades and softens with distance.
fn key_reach(world: vec3<f32>, n: vec3<f32>, turn: f32) -> f32 {
    let facing = dot(n, u.key.xyz);
    if facing <= 0.0 {
        return 0.0;
    }
    let span = u.key.w;
    let texel = 2.0 * span / f32(textureDimensions(shadow_map).x);
    let p = (u.light * vec4<f32>(world + n * texel * 2.0, 1.0)).xyz;
    // Sampling to the side on a slope finds the slope itself, so allow for it.
    let slope = min(sqrt(max(1.0 - facing * facing, 0.0)) / facing, 4.0);
    let lamp = 0.16;
    let search = span * 0.09;
    var blockers = 0.0;
    var gap = 0.0;
    for (var i = 0; i < 12; i++) {
        let d = disc(i, 12, turn) * search;
        let z = light_depth(p.xy + d / span);
        if z < p.z - texel - length(d) * slope {
            blockers += 1.0;
            gap += p.z - z;
        }
    }
    if blockers == 0.0 {
        // Nothing near; still check straight up, for thin or close parts.
        return select(1.0, 0.0, light_depth(p.xy) < p.z - texel * 2.0);
    }
    let blur = clamp(gap / blockers * lamp, texel * 1.5, search);
    var lit = 0.0;
    for (var i = 0; i < 16; i++) {
        let d = disc(i, 16, turn) * blur;
        lit += select(1.0, 0.0, light_depth(p.xy + d / span) < p.z - texel - length(d) * slope);
    }
    return lit / 16.0;
}

// 1 in the open, falling towards 0 in cracks and hollows.
fn sky_reach(
    px: vec2<i32>, size: vec2<f32>, depth: f32, world: vec3<f32>, n: vec3<f32>, turn: f32,
) -> f32 {
    let radius = u.ball.w * 0.28;
    // Size on screen, in pixels, of `radius` at this depth.
    let reach = min(radius / (depth * length(u.up.xyz)) * size.y * 0.5, size.y * 0.3);
    var blocked = 0.0;
    let count = 20;
    for (var i = 0; i < count; i++) {
        // Squared, so that more of the samples are close by.
        let d = disc(i, count, turn);
        let q = px + vec2<i32>(round(d * length(d) * reach));
        if any(q < vec2<i32>(0)) || any(q >= vec2<i32>(size)) {
            continue;
        }
        let z = depth_at(q);
        let to = world_at(q, size, z) - world;
        let far = length(to);
        let near = max(1.0 - far / radius, 0.0);
        blocked += max(dot(to, n) / max(far, 1e-3) - 0.08, 0.0) * near;
    }
    return clamp(1.0 - blocked / f32(count) * 3.2, 0.0, 1.0);
}

@fragment
fn fs_reach(in: ScreenOut) -> @location(0) vec4<f32> {
    let px = vec2<i32>(in.clip.xy);
    let depth = depth_at(px);
    if depth >= FAR * 0.5 {
        return vec4<f32>(1.0);
    }
    let size = vec2<f32>(textureDimensions(depths));
    let n = normalize(textureLoad(normals, px, 0).xyz * 2.0 - 1.0);
    let world = world_at(px, size, depth);
    let turn = tile(px);
    return vec4<f32>(
        key_reach(world, n, turn),
        sky_reach(px, size, depth, world, n, turn),
        1.0, 1.0,
    );
}

@group(2) @binding(0) var reach: texture_2d<f32>;

// Average over one 4 x 4 tile, leaving out pixels on other surfaces.
@fragment
fn fs_smooth(in: ScreenOut) -> @location(0) vec4<f32> {
    let px = vec2<i32>(in.clip.xy);
    let size = vec2<i32>(textureDimensions(depths));
    let depth = depth_at(px);
    if depth >= FAR * 0.5 {
        return vec4<f32>(1.0);
    }
    let n = normalize(textureLoad(normals, px, 0).xyz * 2.0 - 1.0);
    let world = world_at(px, vec2<f32>(size), depth);
    let pixel = depth * length(u.up.xyz) * 2.0 / f32(size.y);
    var sum = vec2<f32>(0.0);
    var total = 0.0;
    for (var y = -2; y < 2; y++) {
        for (var x = -2; x < 2; x++) {
            let q = clamp(px + vec2<i32>(x, y), vec2<i32>(0), size - 1);
            let there = world_at(q, vec2<f32>(size), depth_at(q));
            let m = textureLoad(normals, q, 0).xyz * 2.0 - 1.0;
            // How far off this pixel's own flat surface the other one is.
            let off = abs(dot(there - world, n)) / (pixel * 2.0);
            let w = max(1.0 - off, 0.0) * smoothstep(0.6, 0.9, dot(n, m)) + 1e-4;
            sum += textureLoad(reach, q, 0).xy * w;
            total += w;
        }
    }
    return vec4<f32>(sum / total, 1.0, 1.0);
}

// ---- 4. The picture ----

// Read the result of step 3 for a point on a surface. The picture has smoothed
// edges (and may be larger), so mix only the neighbours on the same surface.
fn light_reaching(world: vec3<f32>, n: vec3<f32>) -> vec2<f32> {
    let size = vec2<i32>(textureDimensions(depths));
    let c = u.view_proj * vec4<f32>(world, 1.0);
    let at = (vec2<f32>(c.x, -c.y) / c.w * 0.5 + 0.5) * vec2<f32>(size) - 0.5;
    let corner = vec2<i32>(floor(at));
    let part = at - floor(at);
    let depth = dot(world - u.eye.xyz, u.forward.xyz);
    let pixel = depth * length(u.up.xyz) * 2.0 / f32(size.y);
    var sum = vec2<f32>(0.0);
    var total = 0.0;
    for (var i = 0; i < 4; i++) {
        let o = vec2<i32>(i & 1, i >> 1u);
        let q = clamp(corner + o, vec2<i32>(0), size - 1);
        let there = world_at(q, vec2<f32>(size), depth_at(q));
        let m = textureLoad(normals, q, 0).xyz * 2.0 - 1.0;
        let near = mix(1.0 - part, part, vec2<f32>(o));
        let off = dot(there - world, n) / (pixel * 1.5);
        let w = (near.x * near.y + 0.01) / (1.0 + off * off * off * off)
            * (0.02 + max(dot(n, m), 0.0));
        sum += textureLoad(reach, q, 0).xy * w;
        total += w;
    }
    return sum / max(total, 1e-6);
}

fn hash(p: vec3<f32>) -> f32 {
    var q = fract(p * 0.1031);
    q += dot(q, q.zyx + 31.32);
    return fract((q.x + q.y) * q.z);
}

fn noise(p: vec3<f32>) -> f32 {
    let i = floor(p);
    let f = p - i;
    let s = f * f * (3.0 - 2.0 * f);
    let e = vec2<f32>(0.0, 1.0);
    return mix(
        mix(mix(hash(i + e.xxx), hash(i + e.yxx), s.x),
            mix(hash(i + e.xyx), hash(i + e.yyx), s.x), s.y),
        mix(mix(hash(i + e.xxy), hash(i + e.yxy), s.x),
            mix(hash(i + e.xyy), hash(i + e.yyy), s.x), s.y),
        s.z,
    );
}

// Cloudy patches and a fine grain, as in cast concrete. Only the colour varies,
// never the shading, so it can't be mistaken for part of the shape. Each layer
// fades out before it gets finer than a pixel.
fn concrete(p: vec3<f32>, pixel: f32) -> vec3<f32> {
    let cloud = noise(p / 34.0) * 0.6 + noise(p / 13.0 + 7.0) * 0.4 - 0.5;
    let grain = (noise(p / 1.3 + 19.0) - 0.5) * (1.0 - smoothstep(0.3, 1.0, pixel / 1.3));
    let tone = 1.0 + cloud * 0.16 + grain * 0.10;
    return vec3<f32>(0.215, 0.205, 0.189) * tone;
}

// Bright values roll off gently instead of clipping, then sRGB encoding (the
// UI shows the texture's values as they are).
fn finish(light: vec3<f32>, px: vec2<f32>) -> vec4<f32> {
    let c = light;
    let film = clamp((c * (2.51 * c + 0.03)) / (c * (2.43 * c + 0.59) + 0.14),
        vec3<f32>(0.0), vec3<f32>(1.0));
    return encode(film, px);
}

fn encode(c: vec3<f32>, px: vec2<f32>) -> vec4<f32> {
    let s = select(1.055 * pow(max(c, vec3<f32>(1e-5)), vec3<f32>(1.0 / 2.4)) - 0.055,
        c * 12.92, c < vec3<f32>(0.0031308));
    // Less than one step of colour, to keep wide gradients from banding.
    let dither = fract(52.9829189 * fract(dot(px, vec2<f32>(0.06711056, 0.00583715)))) - 0.5;
    return vec4<f32>(s + dither / 255.0, 1.0);
}

// The backdrop: a pool of light behind the shape, darker towards the corners.
fn backdrop(at: vec2<f32>) -> vec3<f32> {
    let d = length((at - vec2<f32>(0.0, 0.05)) * vec2<f32>(0.75, 0.85));
    return mix(vec3<f32>(0.30, 0.305, 0.315), vec3<f32>(0.085, 0.088, 0.095),
        smoothstep(0.0, 1.35, d));
}

@fragment
fn fs_backdrop(in: ScreenOut) -> @location(0) vec4<f32> {
    return encode(backdrop(in.at), in.clip.xy);
}

// The floor is the backdrop with the shape's shadow on it, so it has no edge.
@fragment
fn fs_ground(in: MeshOut) -> @location(0) vec4<f32> {
    let c = u.view_proj * vec4<f32>(in.world, 1.0);
    let light = light_reaching(in.world, vec3<f32>(0.0, 0.0, 1.0));
    let shade = mix(0.42, 1.0, light.x) * mix(0.25, 1.0, light.y);
    let away = length(in.world.xy - u.ball.xy) / ground_reach();
    let colour = backdrop(c.xy / c.w) * mix(shade, 1.0, smoothstep(0.5, 0.95, away));
    return encode(colour, in.clip.xy);
}

@fragment
fn fs_mesh(in: MeshOut) -> @location(0) vec4<f32> {
    let n = normalize(in.normal);
    let v = normalize(u.eye.xyz - in.world);
    let pixel = length(fwidth(in.world));
    let base = concrete(in.world, pixel);
    let light = light_reaching(in.world, n);

    // A warm key light with shadows, a weak cool one opposite that models the
    // shaded side, light from the sky, a little bounced back up off the floor,
    // and a lamp at the camera so that nothing you turn towards is ever black.
    let key = max(dot(n, u.key.xyz), 0.0) * light.x * mix(0.55, 1.0, light.y);
    let sky = mix(vec3<f32>(0.10, 0.092, 0.085), vec3<f32>(0.26, 0.285, 0.33), n.z * 0.5 + 0.5);
    let camera = max(dot(n, v), 0.0) * 0.12;
    let across = normalize(u.right.xyz) * 0.9 + vec3<f32>(0.0, 0.0, 0.25);
    let fill = vec3<f32>(0.26, 0.30, 0.36) * max(dot(n, normalize(across)), 0.0);
    // Light deep in a hollow has bounced off its walls, which warms it.
    let open = pow(vec3<f32>(light.y), vec3<f32>(1.25, 1.33, 1.42));
    var c = base * (vec3<f32>(1.45, 1.36, 1.22) * key + (sky + camera + fill) * open);

    let h = normalize(u.key.xyz + v);
    let fresnel = 0.04 + 0.96 * pow(1.0 - max(dot(v, h), 0.0), 5.0);
    c += vec3<f32>(pow(max(dot(n, h), 0.0), 24.0) * fresnel * 1.2 * key);
    // Skylight glancing off edges lifts the outline from the backdrop.
    c += vec3<f32>(0.75, 0.85, 1.0) * pow(1.0 - max(dot(n, v), 0.0), 4.0) * 0.10 * light.y;
    return finish(c, in.clip.xy);
}

struct LineOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) colour: vec4<f32>,
};

@vertex
fn vs_line(@location(0) pos: vec3<f32>, @location(1) colour: vec4<f32>) -> LineOut {
    var out: LineOut;
    out.clip = u.view_proj * vec4<f32>(pos, 1.0);
    out.colour = colour;
    return out;
}

@fragment
fn fs_line(in: LineOut) -> @location(0) vec4<f32> {
    return in.colour;
}
