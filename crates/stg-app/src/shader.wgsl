struct Uniforms {
    view_proj: mat4x4<f32>,
    eye: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: Uniforms;

struct MeshOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
};

@vertex
fn vs_mesh(@location(0) pos: vec3<f32>, @location(1) normal: vec3<f32>) -> MeshOut {
    var out: MeshOut;
    out.clip = u.view_proj * vec4<f32>(pos, 1.0);
    out.world = pos;
    out.normal = normal;
    return out;
}

@fragment
fn fs_mesh(in: MeshOut) -> @location(0) vec4<f32> {
    let n = normalize(in.normal);
    let v = normalize(u.eye.xyz - in.world);
    // Key light follows the camera (from above and behind it) so the side you're
    // looking at is always lit; the fill stays fixed in the world.
    let key = normalize(v + vec3<f32>(0.0, 0.0, 0.8));
    let fill = normalize(vec3<f32>(0.7, 0.45, 0.25));
    // Concrete grey, lit by a key light, a soft fill and sky/ground ambient.
    let base = vec3<f32>(0.50, 0.48, 0.44);
    let ambient = mix(0.10, 0.28, n.z * 0.5 + 0.5);
    let diffuse = max(dot(n, key), 0.0) * 0.85 + max(dot(n, fill), 0.0) * 0.25 + ambient;
    let h = normalize(key + v);
    let spec = pow(max(dot(n, h), 0.0), 40.0) * 0.08;
    let rim = pow(1.0 - max(dot(n, v), 0.0), 3.0) * 0.12;
    return vec4<f32>(base * diffuse + vec3<f32>(spec + rim), 1.0);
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
