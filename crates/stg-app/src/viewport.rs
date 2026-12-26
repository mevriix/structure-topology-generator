//! The 3D viewport: an orbit camera and a small wgpu renderer that draws the
//! mesh plus the printer's build plate into an offscreen texture, which the
//! UI then shows as an image. Keeping it offscreen means it doesn't depend on
//! egui's own render pass settings (depth buffer, MSAA).
//!
//! The steps of a picture (shadows, light in hollows, final shading) are
//! described at the top of `shader.wgsl`.

use eframe::wgpu::{self, util::DeviceExt};
use glam::{Mat4, Vec3, Vec4};
use stg_core::sdf::Aabb;

use crate::drawable::{Drawable, MeshVertex};

/// Holds sRGB values, encoded by the shader: egui shows a texture's values
/// as they are, so an `Srgb` format would come out too dark.
pub const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// Distances in mm, for the shader to read: the bits of an `f32`.
const DISTANCE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Uint;
const NORMAL_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const REACH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const SAMPLES: u32 = 4;
const SHADOW_SIZE: u32 = 2048;
/// Above this many pixels (high-density displays), shadows and hollows are
/// worked out at half size. Edges stay at full size.
const FULL_DETAIL_PIXELS: u32 = 2_500_000;
/// "Nothing there" in a distance texture.
const FAR: f32 = 1e6;
/// Half the vertical field of view.
const HALF_FOV: f32 = 17.5f32.to_radians();

/// Orbit camera around a target point, Z up.
#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
    pub target: Vec3,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            yaw: -0.6,
            pitch: 0.45,
            distance: 450.0,
            target: Vec3::new(0.0, 0.0, 60.0),
        }
    }
}

impl Camera {
    pub fn eye(&self) -> Vec3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        self.target + Vec3::new(cp * sy, -cp * cy, sp) * self.distance
    }

    pub fn view_proj(&self, aspect: f32) -> Mat4 {
        let near = (self.distance * 0.01).max(0.5);
        // wgpu uses DirectX-style clip space: depth 0..1, Y up.
        let proj = glam::camera::rh::proj::directx::perspective(
            2.0 * HALF_FOV,
            aspect.max(1e-3),
            near,
            self.distance * 10.0,
        );
        proj * glam::camera::rh::view::look_at_mat4(self.eye(), self.target, Vec3::Z)
    }

    /// Drag to orbit; `dx`, `dy` in points.
    pub fn orbit(&mut self, dx: f32, dy: f32) {
        self.yaw -= dx * 0.008;
        self.pitch = (self.pitch + dy * 0.008).clamp(-1.5, 1.5);
    }

    /// Drag to pan; `dx`, `dy` in points, `height` is the viewport height in points.
    pub fn pan(&mut self, dx: f32, dy: f32, height: f32) {
        let per_point = 2.0 * self.distance * HALF_FOV.tan() / height.max(1.0);
        let fwd = (self.target - self.eye()).normalize();
        let right = fwd.cross(Vec3::Z).normalize_or(Vec3::X);
        let up = right.cross(fwd);
        self.target += (-right * dx + up * dy) * per_point;
    }

    pub fn zoom(&mut self, factor: f32) {
        self.distance = (self.distance * factor).clamp(20.0, 5000.0);
    }

    /// Frame a bounding box, keeping the current viewing angle.
    pub fn frame(&mut self, b: &Aabb) {
        self.target = b.center();
        let r = (b.size().length() * 0.5).max(10.0);
        self.distance = r / HALF_FOV.sin() * 1.1;
    }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniforms {
    view_proj: [[f32; 4]; 4],
    light: [[f32; 4]; 4],
    eye: [f32; 4],
    forward: [f32; 4],
    right: [f32; 4],
    up: [f32; 4],
    key: [f32; 4],
    ball: [f32; 4],
}

impl Uniforms {
    fn new(camera: &Camera, aspect: f32, (centre, radius): (Vec3, f32)) -> Self {
        let eye = camera.eye();
        let forward = (camera.target - eye).normalize();
        let right = forward.cross(Vec3::Z).normalize();
        let up = right.cross(forward);

        // The key light turns with the camera, always over its left shoulder,
        // so the side you're looking at is lit however you turn the shape.
        let ahead = Vec3::Z.cross(right);
        let key = (-ahead * 0.35 - right * 0.8 + Vec3::Z * 0.9).normalize();
        let (light_x, span) = (Vec3::Z.cross(key).normalize(), radius * 1.02);
        let light_y = key.cross(light_x);
        let row = |axis: Vec3, add: f32| axis.extend(add - axis.dot(centre));
        let light = Mat4::from_cols(
            row(light_x / span, 0.0),
            row(light_y / span, 0.0),
            row(-key, span),
            Vec4::W,
        )
        .transpose();

        let tan = HALF_FOV.tan();
        let pad = |v: Vec3| v.extend(0.0).to_array();
        Self {
            view_proj: camera.view_proj(aspect).to_cols_array_2d(),
            light: light.to_cols_array_2d(),
            eye: eye.extend(1.0).to_array(),
            forward: pad(forward),
            right: pad(right * tan * aspect.max(1e-3)),
            up: pad(up * tan),
            key: key.extend(span).to_array(),
            ball: centre.extend(radius).to_array(),
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct LineVertex {
    pos: [f32; 3],
    colour: [f32; 4],
}

struct GpuMesh {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    count: u32,
}

impl GpuMesh {
    fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        pass.set_vertex_buffer(0, self.vertices.slice(..));
        pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..self.count, 0, 0..1);
    }
}

/// Everything that depends on the size of the viewport.
struct Target {
    size: [u32; 2],
    msaa: wgpu::TextureView,
    msaa_depth: wgpu::TextureView,
    color: wgpu::Texture,
    color_view: wgpu::TextureView,
    // What the camera sees, one sample per pixel.
    surface_depth: wgpu::TextureView,
    distances: wgpu::TextureView,
    normals: wgpu::TextureView,
    /// Light reaching each pixel, before and after smoothing.
    reach: [wgpu::TextureView; 2],
    surfaces: wgpu::BindGroup,
    reach_groups: [wgpu::BindGroup; 2],
}

struct Pipelines {
    light: wgpu::RenderPipeline,
    surface: wgpu::RenderPipeline,
    surface_ground: wgpu::RenderPipeline,
    reach: wgpu::RenderPipeline,
    smooth: wgpu::RenderPipeline,
    backdrop: wgpu::RenderPipeline,
    ground: wgpu::RenderPipeline,
    mesh: wgpu::RenderPipeline,
    line: wgpu::RenderPipeline,
}

pub struct Renderer {
    pipelines: Pipelines,
    uniforms: wgpu::Buffer,
    uniform_group: wgpu::BindGroup,
    surfaces_layout: wgpu::BindGroupLayout,
    reach_layout: wgpu::BindGroupLayout,
    shadow_map: wgpu::TextureView,
    shadow_depth: wgpu::TextureView,
    mesh: Option<GpuMesh>,
    ball: (Vec3, f32),
    lines: Option<(wgpu::Buffer, u32)>,
    target: Option<Target>,
}

/// What sets one pipeline apart from the others.
struct Kind<'a> {
    label: &'a str,
    vs: &'a str,
    fs: &'a str,
    buffers: &'a [Option<wgpu::VertexBufferLayout<'a>>],
    topology: wgpu::PrimitiveTopology,
    cull: Option<wgpu::Face>,
    /// `None`: no depth buffer.
    depth: Option<wgpu::CompareFunction>,
    samples: u32,
    targets: &'a [wgpu::TextureFormat],
    blend: Option<wgpu::BlendState>,
}

impl Pipelines {
    fn new(device: &wgpu::Device, groups: [&wgpu::BindGroupLayout; 3]) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("stg shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shader.wgsl").into()),
        });
        // A pipeline takes the first one, two or three groups, as many as it uses.
        let build = |used: usize, k: Kind| {
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(k.label),
                bind_group_layouts: &groups.map(Some)[..used],
                immediate_size: 0,
            });
            let targets: Vec<_> = k
                .targets
                .iter()
                .map(|&format| {
                    Some(wgpu::ColorTargetState {
                        format,
                        blend: k.blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })
                })
                .collect();
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(k.label),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(k.vs),
                    compilation_options: Default::default(),
                    buffers: k.buffers,
                },
                primitive: wgpu::PrimitiveState {
                    topology: k.topology,
                    front_face: wgpu::FrontFace::Ccw,
                    cull_mode: k.cull,
                    ..Default::default()
                },
                depth_stencil: k.depth.map(|compare| wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(compare != wgpu::CompareFunction::Always),
                    depth_compare: Some(compare),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState {
                    count: k.samples,
                    ..Default::default()
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(k.fs),
                    compilation_options: Default::default(),
                    targets: &targets,
                }),
                multiview_mask: None,
                cache: None,
            })
        };

        let mesh_attrs = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3];
        let line_attrs = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x4];
        let mesh_buffer = [Some(wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<MeshVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &mesh_attrs,
        })];
        let line_buffer = [Some(wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<LineVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &line_attrs,
        })];

        // The mesh in the final picture; the rest are variations on it.
        let mesh = || Kind {
            label: "stg mesh",
            vs: "vs_mesh",
            fs: "fs_mesh",
            buffers: &mesh_buffer,
            topology: wgpu::PrimitiveTopology::TriangleList,
            cull: Some(wgpu::Face::Back),
            depth: Some(wgpu::CompareFunction::Less),
            samples: SAMPLES,
            targets: &[COLOR_FORMAT],
            blend: None,
        };
        let surface = || Kind {
            label: "stg surface",
            fs: "fs_surface",
            samples: 1,
            targets: &[DISTANCE_FORMAT, NORMAL_FORMAT],
            ..mesh()
        };
        // Seen from below, the floor is culled so the underside shows.
        let floor = |k| Kind {
            vs: "vs_ground",
            buffers: &[],
            topology: wgpu::PrimitiveTopology::TriangleStrip,
            ..k
        };
        let reach = || Kind {
            label: "stg reach",
            vs: "vs_screen",
            fs: "fs_reach",
            buffers: &[],
            depth: None,
            samples: 1,
            targets: &[REACH_FORMAT],
            ..mesh()
        };
        Self {
            light: build(
                1,
                Kind {
                    label: "stg light",
                    vs: "vs_light",
                    fs: "fs_light",
                    samples: 1,
                    targets: &[DISTANCE_FORMAT],
                    ..mesh()
                },
            ),
            surface: build(1, surface()),
            surface_ground: build(1, floor(surface())),
            reach: build(2, reach()),
            smooth: build(
                3,
                Kind {
                    label: "stg smooth",
                    fs: "fs_smooth",
                    ..reach()
                },
            ),
            backdrop: build(
                1,
                Kind {
                    label: "stg backdrop",
                    vs: "vs_screen",
                    fs: "fs_backdrop",
                    buffers: &[],
                    depth: Some(wgpu::CompareFunction::Always),
                    ..mesh()
                },
            ),
            ground: build(
                3,
                floor(Kind {
                    label: "stg ground",
                    fs: "fs_ground",
                    ..mesh()
                }),
            ),
            mesh: build(3, mesh()),
            line: build(
                1,
                Kind {
                    label: "stg lines",
                    vs: "vs_line",
                    fs: "fs_line",
                    buffers: &line_buffer,
                    topology: wgpu::PrimitiveTopology::LineList,
                    cull: None,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    ..mesh()
                },
            ),
        }
    }
}

impl Renderer {
    pub fn new(device: &wgpu::Device) -> Self {
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("stg uniforms"),
            size: std::mem::size_of::<Uniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let uniform_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("stg uniforms"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let uniform_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("stg uniforms"),
            layout: &uniform_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniforms.as_entire_binding(),
            }],
        });
        let textures = |label, kinds: &[wgpu::TextureSampleType]| {
            let entries: Vec<_> = (0..)
                .zip(kinds)
                .map(|(binding, &sample_type)| wgpu::BindGroupLayoutEntry {
                    binding,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                })
                .collect();
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries: &entries,
            })
        };
        let colour = wgpu::TextureSampleType::Float { filterable: false };
        let distance = wgpu::TextureSampleType::Uint;
        let surfaces_layout = textures("stg surfaces", &[distance, colour, distance]);
        let reach_layout = textures("stg reach", &[colour]);
        let shadow = |label, format| {
            texture(device, label, [SHADOW_SIZE; 2], format, 1).create_view(&Default::default())
        };
        Self {
            pipelines: Pipelines::new(device, [&uniform_layout, &surfaces_layout, &reach_layout]),
            uniforms,
            uniform_group,
            surfaces_layout,
            reach_layout,
            shadow_map: shadow("stg shadow map", DISTANCE_FORMAT),
            shadow_depth: shadow("stg shadow depth", DEPTH_FORMAT),
            mesh: None,
            ball: (Vec3::ZERO, 100.0),
            lines: None,
            target: None,
        }
    }

    pub fn set_mesh(&mut self, device: &wgpu::Device, mesh: &Drawable) {
        self.ball = mesh.ball;
        if mesh.triangles.is_empty() {
            self.mesh = None; // an empty buffer can't be drawn
            return;
        }
        let vertices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("stg mesh vertices"),
            contents: bytemuck::cast_slice(&mesh.vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let indices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("stg mesh indices"),
            contents: bytemuck::cast_slice(&mesh.triangles),
            usage: wgpu::BufferUsages::INDEX,
        });
        self.mesh = Some(GpuMesh {
            vertices,
            indices,
            count: mesh.triangles.len() as u32 * 3,
        });
    }

    /// Draw the build plate grid and the build volume outline. The outline is
    /// red when the part doesn't fit.
    pub fn set_build_volume(&mut self, device: &wgpu::Device, volume: Vec3, fits: bool) {
        let mut v = Vec::new();
        let (hx, hy, z) = (volume.x * 0.5, volume.y * 0.5, volume.z);
        let grid = [1.0, 1.0, 1.0, 0.07];
        let mut line = |a: [f32; 3], b: [f32; 3], c: [f32; 4]| {
            v.push(LineVertex { pos: a, colour: c });
            v.push(LineVertex { pos: b, colour: c });
        };
        let step = 16.0;
        let n = (volume.x / step).round() as i32;
        for i in 0..=n {
            let x = -hx + i as f32 * step;
            line([x, -hy, 0.0], [x, hy, 0.0], grid);
        }
        let n = (volume.y / step).round() as i32;
        for i in 0..=n {
            let y = -hy + i as f32 * step;
            line([-hx, y, 0.0], [hx, y, 0.0], grid);
        }
        let edge = if fits {
            [0.45, 0.65, 1.0, 0.35]
        } else {
            [0.95, 0.25, 0.2, 0.9]
        };
        let c = [[-hx, -hy], [hx, -hy], [hx, hy], [-hx, hy]];
        for i in 0..4 {
            let (a, b) = (c[i], c[(i + 1) % 4]);
            line([a[0], a[1], 0.0], [b[0], b[1], 0.0], edge);
            line([a[0], a[1], z], [b[0], b[1], z], edge);
            line([a[0], a[1], 0.0], [a[0], a[1], z], edge);
        }
        let buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("stg lines"),
            contents: bytemuck::cast_slice(&v),
            usage: wgpu::BufferUsages::VERTEX,
        });
        self.lines = Some((buf, v.len() as u32));
    }

    /// Render at `size` pixels. Returns true when the colour texture was
    /// (re)created, so the caller must re-register it with egui.
    pub fn render(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        camera: &Camera,
        size: [u32; 2],
    ) -> bool {
        let size = [size[0].max(1), size[1].max(1)];
        let recreated = self.target.as_ref().is_none_or(|t| t.size != size);
        if recreated {
            self.target = Some(self.make_target(device, size));
        }
        let t = self.target.as_ref().expect("target exists");

        let aspect = size[0] as f32 / size[1] as f32;
        let u = Uniforms::new(camera, aspect, self.ball);
        queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&u));

        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("stg viewport"),
        });
        let p = &self.pipelines;
        let far = wgpu::Color {
            r: FAR.to_bits() as f64,
            ..wgpu::Color::BLACK
        };
        {
            let mut pass = begin(
                &mut enc,
                "stg shadows",
                &[(&self.shadow_map, far)],
                Some(&self.shadow_depth),
                None,
            );
            pass.set_bind_group(0, &self.uniform_group, &[]);
            if let Some(m) = &self.mesh {
                pass.set_pipeline(&p.light);
                m.draw(&mut pass);
            }
        }
        {
            let mut pass = begin(
                &mut enc,
                "stg surfaces",
                &[(&t.distances, far), (&t.normals, wgpu::Color::BLACK)],
                Some(&t.surface_depth),
                None,
            );
            pass.set_bind_group(0, &self.uniform_group, &[]);
            if let Some(m) = &self.mesh {
                pass.set_pipeline(&p.surface);
                m.draw(&mut pass);
            }
            pass.set_pipeline(&p.surface_ground);
            pass.draw(0..4, 0..1);
        }
        for (label, pipeline, input, output) in [
            ("stg reach", &p.reach, None, &t.reach[0]),
            (
                "stg smooth",
                &p.smooth,
                Some(&t.reach_groups[0]),
                &t.reach[1],
            ),
        ] {
            let mut pass = begin(&mut enc, label, &[(output, wgpu::Color::WHITE)], None, None);
            pass.set_bind_group(0, &self.uniform_group, &[]);
            pass.set_bind_group(1, &t.surfaces, &[]);
            if let Some(input) = input {
                pass.set_bind_group(2, input, &[]);
            }
            pass.set_pipeline(pipeline);
            pass.draw(0..3, 0..1);
        }
        {
            let mut pass = begin(
                &mut enc,
                "stg picture",
                &[(&t.msaa, wgpu::Color::BLACK)],
                Some(&t.msaa_depth),
                Some(&t.color_view),
            );
            pass.set_bind_group(0, &self.uniform_group, &[]);
            pass.set_bind_group(1, &t.surfaces, &[]);
            pass.set_bind_group(2, &t.reach_groups[1], &[]);
            pass.set_pipeline(&p.backdrop);
            pass.draw(0..3, 0..1);
            if let Some(m) = &self.mesh {
                pass.set_pipeline(&p.mesh);
                m.draw(&mut pass);
            }
            pass.set_pipeline(&p.ground);
            pass.draw(0..4, 0..1);
            if let Some((buf, n)) = &self.lines {
                pass.set_pipeline(&p.line);
                pass.set_vertex_buffer(0, buf.slice(..));
                pass.draw(0..*n, 0..1);
            }
        }
        queue.submit([enc.finish()]);
        recreated
    }

    pub fn color_view(&self) -> Option<&wgpu::TextureView> {
        self.target.as_ref().map(|t| &t.color_view)
    }

    pub fn color_texture(&self) -> Option<&wgpu::Texture> {
        self.target.as_ref().map(|t| &t.color)
    }

    fn make_target(&self, device: &wgpu::Device, size: [u32; 2]) -> Target {
        let view = |label, size, format, samples| {
            texture(device, label, size, format, samples).create_view(&Default::default())
        };
        let color = texture(device, "stg color", size, COLOR_FORMAT, 1);
        let small = if size[0].saturating_mul(size[1]) > FULL_DETAIL_PIXELS {
            size.map(|s| s.div_ceil(2))
        } else {
            size
        };
        let distances = view("stg distances", small, DISTANCE_FORMAT, 1);
        let normals = view("stg normals", small, NORMAL_FORMAT, 1);
        let reach = ["stg reach", "stg smooth reach"].map(|l| view(l, small, REACH_FORMAT, 1));
        let group = |label, layout, views: &[&wgpu::TextureView]| {
            let entries: Vec<_> = views
                .iter()
                .enumerate()
                .map(|(i, v)| wgpu::BindGroupEntry {
                    binding: i as u32,
                    resource: wgpu::BindingResource::TextureView(v),
                })
                .collect();
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(label),
                layout,
                entries: &entries,
            })
        };
        Target {
            size,
            msaa: view("stg msaa", size, COLOR_FORMAT, SAMPLES),
            msaa_depth: view("stg msaa depth", size, DEPTH_FORMAT, SAMPLES),
            color_view: color.create_view(&Default::default()),
            color,
            surface_depth: view("stg surface depth", small, DEPTH_FORMAT, 1),
            surfaces: group(
                "stg surfaces",
                &self.surfaces_layout,
                &[&distances, &normals, &self.shadow_map],
            ),
            reach_groups: [0, 1].map(|i| group("stg reach", &self.reach_layout, &[&reach[i]])),
            distances,
            normals,
            reach,
        }
    }
}

fn texture(
    device: &wgpu::Device,
    label: &str,
    size: [u32; 2],
    format: wgpu::TextureFormat,
    samples: u32,
) -> wgpu::Texture {
    let mut usage = wgpu::TextureUsages::RENDER_ATTACHMENT;
    if samples == 1 && format != DEPTH_FORMAT {
        usage |= wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC;
    }
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: size[0],
            height: size[1],
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: samples,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    })
}

/// Start a pass that clears its targets. With `resolve`, the (multisampled)
/// target itself isn't kept, only its smoothed copy.
fn begin<'a>(
    enc: &'a mut wgpu::CommandEncoder,
    label: &str,
    targets: &[(&wgpu::TextureView, wgpu::Color)],
    depth: Option<&wgpu::TextureView>,
    resolve: Option<&wgpu::TextureView>,
) -> wgpu::RenderPass<'a> {
    let colors: Vec<_> = targets
        .iter()
        .map(|&(view, clear)| {
            Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: resolve,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(clear),
                    store: if resolve.is_some() {
                        wgpu::StoreOp::Discard
                    } else {
                        wgpu::StoreOp::Store
                    },
                },
            })
        })
        .collect();
    enc.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &colors,
        depth_stencil_attachment: depth.map(|view| wgpu::RenderPassDepthStencilAttachment {
            view,
            depth_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Clear(1.0),
                store: wgpu::StoreOp::Discard,
            }),
            stencil_ops: None,
        }),
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    })
}
